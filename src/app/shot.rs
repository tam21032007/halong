//! Screenshots and the clipboard as the island sees them: taking one, the one
//! that waits on it, the colour picker, and pasting into the window one came
//! from.

use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_NONE};

use super::*;
use crate::clipboard::dragout::{self, DragPayload};
use crate::clipboard::panel::ClipAction;
use crate::clipboard::paste::{self, Next, Pasting};
use crate::clipboard::watch::{self, Payload};
use crate::render::flight::{self, Course, Flight};
use crate::taskbar::winwatch;
use crate::tools::capture::Saved;
use crate::tools::picker::For;
use crate::tools::waiting::{self, By, ShotAction};
use crate::tools::{board, seen, shade_hex};

/// Looks whether the window is back that is to be pasted into.
pub(super) const TIMER_PASTE: usize = 21;

/// How wide a new screenshot pops up at the pointer (DIP).
const NEW_W: f32 = 230.0;

const GLYPH_COPIED: char = '\u{E77F}';

/// What is taken of the screen once the island is out of the way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Take {
    /// An area or a window, to be picked.
    #[default]
    Part,
    Whole,
    Colour,
}

/// What it remembers.
#[derive(Default)]
pub(super) struct State {
    /// What waits for the island to close.
    next: Take,
    pasting: Option<Pasting>,
    /// The picture on its way into the island.
    flight: Option<Flight>,
}

/// Ends what it watches, and closes its windows, before the app goes.
pub(super) fn stop() {
    seen::stop();
    board::close_all();
}

/// How long the waiting screenshot stays from now on (in seconds), when that
/// has to be said anew: it grows under the pointer and stays there, and stays a
/// moment longer once the pointer has left. `left`: ms it has.
fn stays(near: bool, inside: bool, left: u64) -> Option<u32> {
    let linger = waiting::LINGER_MS.div_ceil(1000);
    match (near, inside) {
        (false, true) => Some(linger.max(left.div_ceil(1000)) as u32),
        (true, true) if left < 1000 => Some(linger as u32),
        (true, false) => Some(linger as u32),
        _ => None,
    }
}

impl App {
    /// The settings changed: watches for screenshots of other tools, or not.
    pub(super) fn sync_shots(&mut self) {
        seen::watch(self.cfg.current.screenshots.wait, &self.tx);
    }

    /// Asked for on the island: it closes first, so that it isn't in the picture.
    pub(super) fn shoot_soon(&mut self, whole: bool) {
        self.take_soon(if whole { Take::Whole } else { Take::Part });
    }

    /// Picks a colour from the screen, once the island is out of the way.
    pub(super) fn pick_colour(&mut self) {
        self.take_soon(Take::Colour);
    }

    fn take_soon(&mut self, what: Take) {
        self.collapse();
        self.shot.next = what;
        unsafe {
            SetTimer(Some(self.hwnd()), TIMER_SHOT, SHOT_WAIT_MS, None);
        }
    }

    /// The island is out of the way.
    pub(super) fn on_shot_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_SHOT);
        }
        self.take(self.shot.next);
    }

    /// The screenshot key.
    pub(super) fn take_shot(&mut self) {
        self.take(Take::Part);
    }

    fn take(&mut self, what: Take) {
        // Pressed again: never mind.
        if self.picker.take().is_some() {
            return;
        }
        let at = if what == Take::Whole { self.monitor.rect } else { capture::whole() };
        let grabbed = capture::grab(at).and_then(|shot| {
            if what == Take::Whole {
                capture::save(shot, self.cfg.current.screenshots.wait, self.tx.clone());
            } else {
                let of = if what == Take::Colour { For::Colour } else { For::Part };
                self.picker = Some(Picker::open(shot, of, self.hwnd(), &self.dev, &self.text, self.cfg.current.active_theme())?);
            }
            Ok(())
        });
        if let Err(e) = grabbed {
            log::debug(&format!("screenshot failed: {e}"));
            self.note(tools::panel::GLYPH_TROUBLE, tr("No screenshot"), tr("Windows didn't allow it just now"));
        }
    }

    pub(super) fn on_picker(&mut self, s: picker::Signal, lparam: LPARAM) {
        let Some(p) = &mut self.picker else { return };
        let Some(end) = p.on_signal(s, lparam, &self.dev, &self.text, self.cfg.current.active_theme()) else { return };
        self.picker = None;
        match end {
            Picked::Part(shot) => capture::save(shot, self.cfg.current.screenshots.wait, self.tx.clone()),
            Picked::Colour(c) => self.on_colour(c),
            Picked::Nothing => {}
        }
    }

    /// The colour goes to the clipboard, and into its list, which leaves out
    /// what we write ourselves.
    fn on_colour(&mut self, c: config::Rgba) {
        let hex = shade_hex(c);
        if let Err(e) = watch::write(self.hwnd(), Payload::Text(&hex), false) {
            log::debug(&format!("copying a colour failed: {e}"));
            return;
        }
        self.tx.send(AppEvent::ClipAdd { text: hex.clone(), code_from: None });
        self.note(popup::GLYPH_COLOUR, tr("Copied"), &hex);
    }

    /// One of ours is saved: it goes to the clipboard, and waits on the island.
    pub(super) fn on_shot(&mut self, s: &Saved) {
        let cfg = &self.cfg.current.screenshots;
        let (copy, waits) = (cfg.copy, cfg.wait);
        let copied = copy
            && watch::write(self.hwnd(), Payload::Image { png: &s.png, dib: &s.dib }, false).inspect_err(|e| log::debug(&format!("screenshot copy failed: {e}"))).is_ok();
        if let Some(look) = s.look.as_ref().filter(|_| waits) {
            if waiting::offer(&self.dev, s.file.clone(), look, By::Own, None, Self::now_ms()) {
                self.show_shot(&s.file);
            }
            return;
        }
        let detail = if copied { tr("Copied, and kept in the Tools tab") } else { tr("Kept in the Tools tab") };
        self.note(tools::panel::GLYPH_SHOT, tr("Screenshot taken"), detail);
    }

    fn show_shot(&mut self, file: &Path) {
        crate::access::announce(self.hwnd(), || tr("Screenshot taken").into());
        self.push_popup(waiting::popup(file, self.cfg.current.screenshots.wait_ms()));
    }

    /// Other news about pictures.
    pub(super) fn on_shot_news(&mut self, n: &News) {
        match n {
            News::Seen(f) => {
                if self.cfg.current.screenshots.wait && waiting::offer(&self.dev, f.file.clone(), &f.look, By::Folder, None, Self::now_ms()) {
                    self.show_shot(&f.file);
                }
            }
            News::Board(Ok(l)) => board::show(l, &self.dev, self.cfg.current.active_theme(), &self.tx),
            News::Board(Err(e)) => {
                log::debug(&format!("a picture couldn't be read: {e}"));
                self.note(tools::panel::GLYPH_TROUBLE, tr("The picture can't be opened"), tr("The file was moved or deleted"));
            }
            News::BoardGone => self.rest_later(),
            News::Drawn { board, saved, copied } => {
                // As any other program copies: it goes into the list too.
                let put = |s: &Saved| watch::write_anew(self.hwnd(), Payload::Image { png: &s.png, dib: &s.dib }).map_err(|e| e.to_string());
                match saved {
                    Ok(s) if *copied && let Err(e) = put(s) => board::answer(*board, &Err(e), true),
                    _ => board::answer(*board, saved, *copied),
                }
            }
            _ => {}
        }
    }

    /// A popup is about to be shown: what that means for a screenshot that waits
    /// and for the clipboard's list. False: it has nothing new to say.
    pub(super) fn before_popup(&mut self, k: &PopupKind) -> bool {
        match k {
            PopupKind::Shot { .. } => self.popups.drop_those(waiting::from_snipping, Self::now_ms()),
            // Never written down there, unless somebody pins it.
            PopupKind::Code { code, from, copied: false, .. } => self.tx.send(AppEvent::ClipAdd { text: code.clone(), code_from: Some(from.clone()) }),
            _ => {}
        }
        let told = waiting::told(k);
        if told && let Some(key) = k.message() {
            // The picture says it, so Windows' banner needn't come back either.
            banner::shown(key);
        }
        !told
    }

    /// A click on, or a drag from, the screenshot that waits on the island.
    pub(super) fn shot_action(&mut self, a: ShotAction) {
        let Some((file, clip, saved, pinned)) = waiting::with(|w| (w.file.clone(), w.clip, w.saved.clone(), w.pinned)) else { return };
        match a {
            ShotAction::Drag => {
                let path = [file.to_string_lossy().into_owned()];
                let scale = monitors::cursor_monitor().map_or(self.monitor.scale, |m| m.scale);
                let held = waiting::picture().and_then(|b| flight::carry_picture(&self.dev, self.cfg.current.active_theme(), &b, scale));
                let (done, held) = dragout::drag_with(DragPayload::Files(&path), DROPEFFECT_COPY, held);
                self.press = None;
                // The button came up over another window.
                self.give_way(false);
                let taken = matches!(&done, Ok(Some(e)) if *e != DROPEFFECT_NONE);
                let back = match held {
                    Some(h) if taken => {
                        h.leave();
                        None
                    }
                    other => other.inspect(|h| waiting::comes_back(h.place())),
                };
                if !taken {
                    if let Err(e) = done {
                        log::debug(&format!("dragging a screenshot failed: {e}"));
                    }
                    // Nobody took it: it waits again. Timers are lost during a drag.
                    self.push_popup(PopupKind::Shot { file: path[0].clone(), secs: (waiting::AGAIN_MS / 1000) as u32, near: false });
                    // The one that flies back is in its place by now.
                    drop(back);
                    return;
                }
            }
            ShotAction::Edit => board::open(file, self.tx.clone()),
            ShotAction::Reveal => crate::search::shell::show_in_folder(&saved.unwrap_or(file).to_string_lossy()),
            ShotAction::Pin => {
                if let Some(id) = clip {
                    self.tell_tab(PanelId::Clipboard, &Action::Clip(ClipAction::Pin(id, !pinned)));
                    waiting::with(|w| w.pinned = !pinned);
                    self.redraw();
                }
                return;
            }
            ShotAction::Delete => {
                let known = clip.is_some_and(|id| self.tell_tab(PanelId::Clipboard, &Action::Clip(ClipAction::Delete(id))));
                // Files in the Screenshots folder go where they can be brought back from.
                let files = saved.into_iter().chain((!known).then_some(file)).map(|f| f.to_string_lossy().into_owned()).collect();
                taskbar::bin::recycle(files);
            }
        }
        self.popup_done();
        // The pointer is here for the screenshot, not to open the island.
        self.dwell.block_until_leave();
        self.close_popup();
    }

    /// The pointer moves over the closed island or beside it: the screenshot
    /// that waits grows under it, and stays meanwhile.
    pub(super) fn shot_follows(&mut self, inside: bool, now: u64) {
        let is_shot = |k: &PopupKind| matches!(k, PopupKind::Shot { .. });
        let Some(PopupKind::Shot { file, near, .. }) = self.popups.showing() else {
            // Over: its picture's memory goes. One interrupted comes back.
            if waiting::is_there() && !self.popups.any(is_shot) {
                waiting::forget();
            }
            return;
        };
        // Held down, it is about to be dragged.
        let inside = inside || self.press.is_some();
        let left = self.popups.deadline().unwrap_or_default().saturating_sub(now);
        if let Some(secs) = stays(*near, inside, left) {
            // Under the pointer it is large: there is no place to fly to any more.
            if inside {
                self.shot.flight = None;
                waiting::lands();
            }
            let k = PopupKind::Shot { file: file.clone(), secs, near: inside };
            self.push_popup(k);
        }
    }

    /// A popup was just shown: a new screenshot flies into its place on it, and
    /// one nobody took flies back.
    pub(super) fn shot_takes_off(&mut self) {
        let Some((from, picture)) = waiting::sets_out() else { return };
        self.shot.flight = None;
        let small = self.size.is_popup() && matches!(self.popups.showing(), Some(PopupKind::Shot { near: false, .. }));
        let (scale, r) = (self.monitor.scale, self.target_rect);
        let side = crate::layout::shoulder_dip(&self.cfg.current.island, self.size);
        let place = waiting::place((r.width() as f32 / scale - 2.0 * side, r.height() as f32 / scale)).filter(|_| small);
        if let Some(to) = place {
            let to = RectF { x: r.left as f32 + (to.x + side) * scale, y: r.top as f32 + to.y * scale, w: to.w * scale, h: to.h * scale };
            let fresh = from == waiting::From::Pointer;
            let from = match from {
                waiting::From::There(from) => RectF { h: from.w * to.h / to.w, ..from },
                waiting::From::Pointer => {
                    let screen = monitors::cursor_monitor().unwrap_or_else(|| self.monitor.clone());
                    flight::sets_out(flight::pointer(), NEW_W * screen.scale, to.h / to.w, screen.rect, screen.scale)
                }
            };
            let course = Course { from, to, radius: waiting::ROUND * scale, fresh, scale };
            self.shot.flight = Flight::start(&self.dev, self.cfg.current.active_theme(), &picture, &course, &self.tx)
                .inspect_err(|e| log::debug(&format!("a screenshot can't fly: {e}")))
                .ok()
                .flatten();
        }
        if self.shot.flight.is_none() && waiting::lands() {
            self.redraw();
        }
    }

    /// The picture has flown into its place on the island, which gives way for a
    /// moment.
    pub(super) fn shot_landed(&mut self) {
        // One that was called off has no window any more, but its message may be on
        // the way.
        if self.shot.flight.is_none() || !waiting::lands() {
            return;
        }
        self.redraw();
        self.shot.flight = None;
        if let Err(e) = self.visual.nudge() {
            log::debug(&format!("giving way failed: {e}"));
        }
    }

    /// Pastes into the window `to` as soon as it is in front again; 0: nowhere,
    /// so it only says that something was copied.
    pub(super) fn paste_into(&mut self, to: isize) {
        if to == 0 {
            return self.say_copied();
        }
        self.shot.pasting = Some(Pasting::new(to, Self::now_ms()));
        if winwatch::foreground() != Some(to) {
            // Not from here: a slow program would hold up the island.
            let _ = winwatch::activate_aside(to);
        }
        unsafe {
            SetTimer(Some(self.hwnd()), TIMER_PASTE, paste::STEP_MS, None);
        }
    }

    pub(super) fn on_paste_timer(&mut self) {
        let next = self.shot.pasting.as_mut().map(|p| p.step(Self::now_ms(), winwatch::foreground().unwrap_or_default(), winwatch::is_open(p.to), paste::busy()));
        if next == Some(Next::Wait) {
            return;
        }
        self.shot.pasting = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_PASTE);
        }
        match next {
            Some(Next::Press) => watch::send_paste(),
            Some(Next::GiveUp) => self.say_copied(),
            _ => {}
        }
    }

    fn say_copied(&mut self) {
        self.note(GLYPH_COPIED, tr("Copied"), tr("Ctrl+V puts it where you want it"));
    }

    /// The Clipboard tab was opened with a key, or by Search: the list goes on
    /// with the keyboard.
    pub(super) fn clips_by_key(&mut self) {
        if self.size == SizeClass::Expanded && self.panels[self.active].id() == PanelId::Clipboard {
            self.panel_action(&Action::Clip(ClipAction::FromKey));
        }
    }

    /// The menu of the item under a right click; false when there is none.
    pub(super) fn show_clip_menu(&mut self, lparam: LPARAM) -> bool {
        if self.size != SizeClass::Expanded {
            return false;
        }
        let (x, y) = self.dip_from_lparam(lparam);
        let Some(Action::Clip(ClipAction::Copy(id))) = hit_test(&self.hits, x, y).map(|h| h.action.clone()) else { return false };
        self.panel_action(&Action::Clip(ClipAction::Menu(id)));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_screenshot_grows_under_the_pointer_and_stays_there() {
        assert_eq!(stays(false, true, 5200), Some(6), "no shorter than it had");
        assert_eq!(stays(false, true, 100), Some(3));
        assert_eq!((stays(true, true, 2000), stays(true, true, 900)), (None, Some(3)), "for as long as the pointer is there");
        assert_eq!(stays(true, false, 9000), Some(3), "somebody has seen it");
        assert_eq!(stays(false, false, 100), None, "nobody has: its time goes on");
    }
}
