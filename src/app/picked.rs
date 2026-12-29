//! Answers of our own windows: what was chosen in a menu (`ui::menu`), and the
//! settings as they would be while a slider is dragged.

use super::*;
use crate::ui::menu::Of;

impl App {
    /// `id` was chosen in the menu `of`.
    pub(super) fn on_picked(&mut self, of: Of, id: u32) {
        use crate::window::{clip_menu, text_menu};
        match of {
            Of::Island => {
                if let Some(cmd) = TrayCommand::of(id) {
                    self.run_tray(cmd);
                }
            }
            Of::Text => self.text_picked(text_menu::typed(id)),
            Of::Clip => self.desk_picks(clip_menu::answer(id).map(Action::Clip), None),
            // The dock knows what its lines meant.
            Of::Dock | Of::App => self.dock_picked(id),
            Of::Power => match crate::ui::menu::power_of(id) {
                Some(p) => {
                    taskbar::close_launcher();
                    self.close_desk();
                    taskbar::launcher::power::run(p, self.hwnd());
                }
                None => self.dock_picked(id),
            },
            Of::Start => taskbar::on_launcher_picked(id),
            Of::Settings => crate::settings::window::picked(id),
        }
    }

    /// Cut, copy or paste, as its keys would do it: Start and Settings have boxes of
    /// their own, in windows of their own.
    fn text_picked(&mut self, c: Option<char>) {
        let (Some(c), at) = (c, crate::ui::menu::chosen_for()) else { return };
        if at == self.hwnd().0 as isize || self.desk_shows().is_some_and(|(h, _)| h.0 as isize == at) {
            return self.desk_picks(None, Some(c));
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(at as *mut _)), WM_CHAR, WPARAM(c as usize), LPARAM(0));
        }
    }

    fn dock_picked(&mut self, id: u32) {
        if let Some(page) = taskbar::picked(id) {
            self.open_settings_on(page);
        }
    }

    /// Shows what `cfg` would look like. It isn't kept: what is written in the
    /// end comes as a change of the file, and so does the way back.
    pub(super) fn on_try_config(&mut self, cfg: Config) {
        let (seen, moved) = (looks_other(&self.cfg.current, &cfg), shape(&self.cfg.current) != shape(&cfg));
        self.cfg.current = cfg;
        if !seen {
            return;
        }
        self.set_island_theme();
        taskbar::sync(&self.cfg.current, &self.dev, &self.tx);
        if moved { self.turn_to(self.size, false, false) } else { self.redraw() }
    }
}

/// Whether anything that is seen at once would change. Many come in a second.
fn looks_other(now: &Config, then: &Config) -> bool {
    now.island != then.island || now.taskbar != then.taskbar || now.active_theme() != then.active_theme()
}

/// The island's sizes, corners and place: new ones take new surfaces.
fn shape(c: &Config) -> (config::Shape, [f32; 8]) {
    let i = &c.island;
    (i.shape, [i.collapsed_w, i.collapsed_h, i.expanded_w, i.expanded_h, i.radius_collapsed, i.radius_expanded, i.top_offset, i.clock_size])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_seen_is_shown_while_it_is_dragged() {
        let now = config::parse("").unwrap();
        let with = |text: &str| looks_other(&now, &config::parse(text).unwrap());
        assert!(with("[island]\nopacity = 40") && with("[taskbar]\nicons = 120") && with("[island]\ncollapsed_w = 240"));
        assert!(!with("") && !with("[popups]\nduration_ms = 3000"));
        let moves = |text: &str| shape(&now) != shape(&config::parse(text).unwrap());
        assert!(moves("[island]\ntop_offset = 3") && !moves("[island]\nopacity = 40") && !moves("[taskbar]\nicons = 120"));
    }
}
