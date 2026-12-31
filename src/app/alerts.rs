//! Popups as the island handles them: which may show, which tab they stand
//! for, and what a click on one does.

use super::*;
use crate::controls::in_use::{self, InUse};
use crate::notifications::panel::NotifAction;
use crate::notifications::store::Key;
use crate::popups::Click;

/// What it remembers.
#[derive(Default)]
pub(super) struct State {
    /// The apps that use the microphone or the camera now.
    pub in_use: InUse,
    /// That was told since the watching began: who was at it then is no news.
    known: bool,
    /// The popup that showed when the button went down, if one did.
    pressed: Option<Option<PopupKind>>,
}

const GLYPH_CAMERA: char = '\u{E722}';
const GLYPH_MIC: char = '\u{E720}';

/// The tab the island opens on: the one the popup that shows is about.
pub(super) fn tab_on_open(popup: Option<&PopupKind>, ids: &[PanelId], active: usize) -> usize {
    popup.and_then(PopupKind::tab).and_then(|t| ids.iter().position(|i| *i == t)).unwrap_or(active)
}

/// Whether `popup` may show: a message of others not while Windows wants
/// quiet. `quiet` asks Windows, so only when it matters.
pub(super) fn popup_allowed(popup: &PopupKind, quiet: impl FnOnce() -> bool) -> bool {
    !popup.keeps_quiet() || !quiet()
}

/// Whether Windows' banner is to be seen and says the same for certain: it needn't
/// be said twice. A code in it is still in the tab and on the closed island, to
/// be copied; that it was copied is only said here.
pub(super) fn windows_says(popup: &PopupKind) -> bool {
    !matches!(popup, PopupKind::Code { copied: true, .. }) && popup.message().is_some_and(banner::says)
}

/// Whether a click on `popup` does something: there is a cross on all but the
/// volume and the like, which let it through.
pub(super) fn takes_click(popup: Option<&PopupKind>) -> bool {
    popup.is_some_and(PopupKind::asks)
}

/// Whether a click on `popup` began on it. `pressed`: what showed when the button
/// went down, `None` where nobody saw that. One popup takes the place of another
/// at any time, and nobody clicks what he hasn't seen yet.
fn began_here(pressed: Option<&Option<PopupKind>>, popup: &PopupKind) -> bool {
    pressed.is_none_or(|p| p.as_ref().is_some_and(|p| popup.answers_for(p)))
}

/// Who has begun to use the camera or the microphone since `before`: the sign,
/// the app and what it does, in words for `tr`. An app that uses both (a call)
/// is said once, for the camera.
fn began(before: &InUse, now: &InUse) -> Vec<(char, String, &'static str)> {
    let new = |before: &[String], now: &[String]| now.iter().filter(|a| !before.contains(a)).cloned().collect::<Vec<_>>();
    let camera = new(&before.camera, &now.camera);
    let mic = new(&before.microphone, &now.microphone).into_iter().filter(|a| !now.camera.contains(a));
    let mic: Vec<_> = mic.map(|a| (GLYPH_MIC, a, k!("Microphone in use"))).collect();
    camera.into_iter().map(|a| (GLYPH_CAMERA, a, k!("Camera in use"))).chain(mic).collect()
}

/// Ends what it watches, before the app does.
pub(super) fn stop() {
    in_use::stop();
}

impl App {
    /// Whether something shows who uses the microphone and the camera.
    fn wants_in_use(&self) -> bool {
        let c = &self.cfg.current;
        c.island.in_use || c.popups.in_use || (c.taskbar.camera && taskbar::shows(&c.taskbar))
    }

    /// The settings changed: watches what is wanted now.
    pub(super) fn sync_alerts(&mut self) {
        let want = self.wants_in_use();
        self.alerts.known &= want;
        in_use::watch(want, &self.tx);
    }

    /// Other apps use the microphone or the camera now, or none does.
    pub(super) fn on_in_use(&mut self, now: InUse) {
        let before = std::mem::replace(&mut self.alerts.in_use, now.clone());
        let want = self.wants_in_use();
        let known = std::mem::replace(&mut self.alerts.known, want);
        self.route_to_panels(&AppEvent::InUse(now.clone()));
        if self.cfg.current.island.in_use && self.size != SizeClass::Expanded && !self.size.is_popup() {
            self.redraw();
        }
        if self.cfg.current.popups.in_use && known {
            for (glyph, app, what) in began(&before, &now) {
                self.note(glyph, &app, tr(what));
            }
        }
    }

    /// Gives an action to a tab, open or not. False: it had no use for it, or
    /// there is no such tab.
    pub(super) fn tell_tab(&mut self, id: PanelId, a: &Action) -> bool {
        let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd: self.tx.hwnd(), dev: &self.dev };
        self.panels.iter_mut().find(|p| p.id() == id).is_some_and(|p| p.on_action(a, &mut ctx))
    }

    /// The code goes to the clipboard, marked as private, so that no history
    /// keeps it, and its popup says so for a moment.
    fn copy_code(&mut self, key: Key, code: String, from: String) {
        use crate::clipboard::watch::{Payload, write};
        if let Err(e) = write(self.hwnd(), Payload::Text(&code), true) {
            // Never the code itself.
            log::debug(&format!("copying a login code failed: {e}"));
            return;
        }
        self.tell_tab(PanelId::Notifications, &Action::Notif(NotifAction::CodeTaken));
        // The pointer is here to click, not to open the island.
        self.dwell.block_until_leave();
        self.push_popup(PopupKind::Code { key, code, from, copied: true });
    }

    /// The list of notifications is another one. A popup whose message was
    /// changed says so where it is, for the time it had, and is not read out
    /// again; one whose number belongs to another message now goes.
    pub(super) fn revise_popups(&mut self) {
        let Some(tab) = self.panels.iter().find(|p| p.id() == PanelId::Notifications) else { return };
        let changed = self.popups.revise(Self::now_ms(), |k| tab.fate(k));
        if !self.size.is_popup() {
            return;
        }
        if changed {
            self.show_current_popup();
        } else if let Some(key) = self.popups.showing().and_then(PopupKind::message) {
            // Sent once more in the same words, it is there to be read already.
            banner::shown(key);
        }
    }

    /// The button went down, on a popup or not.
    pub(super) fn note_press(&mut self) {
        self.alerts.pressed = Some(self.popups.showing().filter(|_| self.size.is_popup()).cloned());
    }

    /// An app was taken off this PC, or it couldn't be.
    pub(super) fn on_app_gone(&mut self, name: &str, error: Option<&str>) {
        self.note('\u{E74D}', name, error.unwrap_or(tr("Uninstalled")));
    }

    /// The button was let go over the popup that shows.
    pub(super) fn click_popup(&mut self, lparam: LPARAM) {
        if self.press.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        let pressed = self.alerts.pressed.take();
        let Some(popup) = self.current_popup(Self::now_ms()).cloned() else { return };
        if !began_here(pressed.as_ref(), &popup) {
            return;
        }
        let (x, y) = self.dip_from_lparam(lparam);
        if hit_test(&self.hits, x, y).is_some_and(|h| h.action == Action::Popup(false)) {
            self.popup_done();
            self.dwell.block_until_leave();
            return self.close_popup();
        }
        let Some(click) = popup.click() else {
            // It leads nowhere: a click on the island opens it. A code that was
            // just copied only says so.
            if popup.size() == SizeClass::Popup && !matches!(popup, PopupKind::Code { .. }) {
                self.open_from_closed();
            }
            return;
        };
        match click {
            Click::Notification(key) => {
                // The tab knows where it leads, and takes it off its list. It says
                // yes to one that is another message's by now, and does nothing.
                let opened = self.tell_tab(PanelId::Notifications, &Action::Notif(NotifAction::Open(key)));
                if !opened && let PopupKind::Notification { aumid, app, .. } = &popup {
                    // Checked and opened as a shell item, never as a command line.
                    crate::search::running::go_to(aumid, app);
                }
            }
            Click::CopyCode => {
                if let PopupKind::Code { key, code, from, .. } = popup {
                    self.copy_code(key, code, from);
                }
                return;
            }
            Click::Tab(id) => {
                self.popup_done();
                // The limits it is about are on top there.
                if id == PanelId::Ai { self.open_limits() } else { self.open_tab_or_windows(id) }
                // Without that tab the island stays closed.
                if self.size.is_popup() {
                    self.close_popup();
                }
                return;
            }
            Click::Open(what) => crate::controls::system::open(&what),
            // It has buttons of its own.
            Click::Shot => {
                if let Some(Action::Shot(a)) = hit_test(&self.hits, x, y).map(|h| h.action.clone()) {
                    self.shot_action(a);
                }
                return;
            }
        }
        self.popup_done();
        // Something else is coming: the island doesn't open under the pointer.
        self.dwell.block_until_leave();
        self.close_popup();
    }

    /// The popup was dealt with; those that must be seen come later.
    pub(super) fn popup_done(&mut self) {
        let behind = self.popups.clear();
        self.let_wait(behind);
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_POPUP);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(aumid: &str) -> PopupKind {
        PopupKind::Notification { key: Key::nth(1), app: "App".into(), title: "Hi".into(), body: String::new(), aumid: aumid.into(), face: None }
    }

    #[test]
    fn a_notification_showing_opens_the_island_on_its_tab() {
        let ids = [PanelId::Music, PanelId::Notifications];
        assert_eq!(tab_on_open(Some(&notice("a.b")), &ids, 0), 1);
        assert_eq!(tab_on_open(Some(&PopupKind::Error("x".into())), &ids, 0), 0, "other popups keep the tab");
        assert_eq!(tab_on_open(None, &ids, 0), 0);
        assert_eq!(tab_on_open(Some(&notice("a.b")), &[PanelId::Music], 0), 0, "no tab to show it in");
    }

    #[test]
    fn an_app_is_said_when_it_begins_and_a_call_only_once() {
        let of = |mic: &[&str], cam: &[&str]| InUse { microphone: mic.iter().map(|s| s.to_string()).collect(), camera: cam.iter().map(|s| s.to_string()).collect() };
        let said = |a: &InUse, b: &InUse| began(a, b).into_iter().map(|(_, app, what)| format!("{app}: {what}")).collect::<Vec<_>>();
        let none = InUse::default();
        assert_eq!(said(&none, &of(&["Recorder"], &[])), ["Recorder: Microphone in use"]);
        assert_eq!(said(&none, &of(&["Call"], &["Call"])), ["Call: Camera in use"]);
        assert_eq!(said(&of(&["Call"], &[]), &of(&["Call", "Recorder"], &[])), ["Recorder: Microphone in use"]);
        assert!(said(&of(&["Call"], &["Call"]), &of(&["Call"], &[])).is_empty(), "the camera went off, the microphone was on already");
        assert!(said(&of(&["Call"], &[]), &none).is_empty());
    }

    #[test]
    fn a_code_takes_a_click_until_it_was_copied() {
        let code = |copied| PopupKind::Code { key: Key::default(), code: "482913".into(), from: "Bank".into(), copied };
        assert!(takes_click(Some(&code(false))) && code(false).click().is_some() && code(true).click().is_none());
        assert!(popup_allowed(&code(false), || true), "somebody waits for it");
        assert_eq!(tab_on_open(Some(&code(false)), &[PanelId::Music, PanelId::Notifications], 0), 1);
    }

    #[test]
    fn a_click_on_a_popup_that_came_under_the_pointer_does_nothing() {
        let other = PopupKind::Notification { key: Key::nth(2), app: "App".into(), title: "Hi".into(), body: String::new(), aumid: "a.b".into(), face: None };
        assert!(began_here(Some(&Some(notice("a.b"))), &notice("a.b")));
        assert!(!began_here(Some(&Some(other)), &notice("a.b")), "another one was pressed");
        assert!(!began_here(Some(&None), &notice("a.b")), "the closed island was");
        assert!(began_here(None, &notice("a.b")), "a click without a press is taken as before");
    }

    #[test]
    fn a_message_can_be_put_away_and_the_volume_lets_clicks_through() {
        assert!(takes_click(Some(&notice("a.b"))) && notice("a.b").click().is_some());
        assert!(takes_click(Some(&notice(""))) && notice("").click().is_none());
        assert!(!takes_click(Some(&PopupKind::Caps(true))));
        assert!(!takes_click(None));
    }

    #[test]
    fn only_a_notification_is_held_back_and_only_then_is_windows_asked() {
        let asked = std::cell::Cell::new(0);
        let check = |p: &PopupKind, quiet: bool| {
            popup_allowed(p, || {
                asked.set(asked.get() + 1);
                quiet
            })
        };
        assert!(check(&PopupKind::Reminder { what: "Dentist".into(), when: "10:00".into() }, true));
        assert!(check(&PopupKind::Volume { level: 0.5, muted: false }, true));
        assert_eq!(asked.get(), 0, "non-notification popups stay unaffected and never query DND");
        assert!(!check(&notice("a.b"), true));
        assert!(check(&notice("a.b"), false));
        assert_eq!(asked.get(), 2);
    }
}
