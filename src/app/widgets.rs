//! What the timer and the weather need of the island whether their tab is open,
//! closed or switched off: they start and end here, and the closed island
//! follows them.

use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::*;
use crate::widgets::panel::{GLYPH_FOCUS, GLYPH_TIMER};
use crate::widgets::timer::Asked;
use crate::widgets::{timer, weather};

/// The program ends.
pub(super) fn stop() {
    timer::leave();
}

impl App {
    /// The settings changed, or there are some for the first time.
    pub(super) fn sync_widgets(&mut self) {
        let w = &self.cfg.current.widgets;
        timer::set_quiet(w.focus_quiet);
        // The one of before a restart.
        timer::load(&self.tx);
        weather::follow(&w.place, w.units, &self.tx);
        // The tab says it to the closed island (`Panel::glance`).
        weather::want(weather::Who::Island, w.on_island && self.panels.iter().any(|p| p.id() == PanelId::Widgets));
    }

    /// The timer is to begin or to stop, or it has run out.
    pub(super) fn on_timer(&mut self, e: &AppEvent) {
        let was = timer::current();
        let ran = was.left(timer::now_ms()).is_some();
        let mut given_up = None;
        match *e {
            AppEvent::StartTimer { ms, focus } => match timer::asked(was, focus, timer::now_ms()) {
                Asked::GoesOn => timer::pause_or_go_on(&self.tx),
                Asked::Anew { instead_of } => {
                    timer::start(ms, focus, &self.tx);
                    given_up = instead_of;
                }
            },
            AppEvent::StopTimer => timer::stop(),
            AppEvent::TimerEnded(run) => {
                // Not one that was stopped or paused meanwhile.
                let Some(t) = timer::ended(run) else { return };
                unsafe {
                    let _ = MessageBeep(MB_ICONINFORMATION);
                }
                self.push_popup(PopupKind::Timer { ms: t.total_ms, focus: t.focus });
            }
            _ => return,
        }
        self.route_to_panels(e);
        // Whether messages are said, or wait.
        self.update_volume_keys();
        // Without its tab nobody has said that the island looks different now.
        if self.size != SizeClass::Expanded {
            self.show_new_timer();
        }
        self.redraw();
        self.refresh_rest();
        if ran || !matches!(e, AppEvent::StopTimer) {
            self.tell_timer(given_up);
        }
    }

    /// Search and Quick Controls start and stop a timer that isn't seen there. One
    /// that begins shows for a moment where there is only the thin line
    /// (`show_new_timer`); that has no room to say that one was stopped, and one
    /// that was `given_up` for another (what it had left) has to be told anywhere.
    fn tell_timer(&mut self, given_up: Option<u64>) {
        let t = timer::current();
        let left = t.left(timer::now_ms()).map(timer::left_text);
        let thin = self.size != SizeClass::Expanded && self.rest_size() == SizeClass::Slim;
        let detail = match (given_up, left) {
            (Some(ms), Some(_)) => trf("Instead of the one with {} left", &[&timer::left_text(ms)]),
            (_, None) if thin && t.state == timer::State::Idle => tr("Stopped").to_string(),
            _ => return,
        };
        let (glyph, title) = if t.focus { (GLYPH_FOCUS, tr("Focus")) } else { (GLYPH_TIMER, tr("Timer")) };
        let k = PopupKind::Note { glyph, title: title.into(), detail };
        // The open island shows none: this one comes once it has closed.
        if self.size == SizeClass::Expanded { self.let_wait(vec![k]) } else { self.push_popup(k) }
    }
}
