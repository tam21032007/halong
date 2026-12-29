//! Home, as far as the App has to do with it: it lends Home the tabs that own its
//! parts, tells them when they show, and brings what is clicked, typed or
//! scrolled there to the one it is for.

use super::*;
use crate::home::{self, HomeAction};
use crate::panels::{AtHome, HomePart};
use crate::ui::tabs;

/// How often the clock on Home is looked at: with the minute.
fn sooner(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    a.into_iter().chain(b).min()
}

impl App {
    /// The parts of Home there are: switched on, and the tab each belongs to is
    /// there too. `music`: not for the dock's, as the island has it.
    pub(super) fn home_parts(&self, music: bool) -> Vec<HomePart> {
        let has = |id| self.panels.iter().any(|p| p.id() == id);
        home::shown(&self.cfg.current.home).into_iter().filter(|p| has(p.owner()) && (music || *p != HomePart::Music)).collect()
    }

    /// Whether the island is open on Home.
    fn at_home(&self) -> bool {
        self.size == SizeClass::Expanded && self.on_home_tab(self.active)
    }

    fn on_home_tab(&self, i: usize) -> bool {
        self.panels.get(i).is_some_and(|p| p.id() == PanelId::Home)
    }

    fn place_of(&self, id: PanelId) -> Option<usize> {
        self.panels.iter().position(|p| p.id() == id)
    }

    /// Home opens (`open`) or closes: whoever shows something there begins to read
    /// what that needs, or ends it.
    pub(super) fn tell_home(&mut self, parts: &[HomePart], open: bool) {
        let list = home::list(parts);
        for part in parts {
            let how = match part {
                _ if !open => AtHome::Gone,
                HomePart::Stash | HomePart::Todo | HomePart::Notifications if Some(*part) != list => AtHome::Counted,
                _ => AtHome::Seen,
            };
            self.tell_owner(*part, how);
        }
    }

    fn tell_owner(&mut self, part: HomePart, how: AtHome) {
        // The files on the shelf lie above what was copied.
        let shelf = (part == HomePart::Stash).then_some(PanelId::Shelf);
        for id in [Some(part.owner()), shelf].into_iter().flatten() {
            if let Some(i) = self.place_of(id) {
                self.with_panel(i, |p, ctx| p.on_home(how, ctx));
            }
        }
    }

    /// The open tab begins or ends, whichever it is.
    pub(super) fn tell_open(&mut self, open: bool) {
        if self.on_home_tab(self.active) {
            let parts = self.home_parts(true);
            self.tell_home(&parts, open);
        } else {
            self.with_active(|p, ctx| if open { p.on_open(ctx) } else { p.on_close(ctx) });
        }
        self.point(None);
    }

    /// Runs `f` on a tab with a context. Its window is the dock's while its page
    /// is open there (`app/desk.rs`).
    pub(super) fn with_panel<R>(&mut self, i: usize, f: impl FnOnce(&mut dyn Panel, &mut Ctx) -> R) -> R {
        let id = self.panels[i].id();
        let hwnd = self.desk_shows().filter(|(_, all)| all.contains(&id)).map_or(self.tx.hwnd(), |(h, _)| h);
        let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
        f(self.panels[i].as_mut(), &mut ctx)
    }

    /// The tab that scrolls and is pressed: on Home the one its list belongs to.
    pub(super) fn handles(&self) -> usize {
        if !self.at_home() {
            return self.active;
        }
        home::list(&self.home_parts(true)).and_then(|p| self.place_of(p.owner())).unwrap_or(self.active)
    }

    /// The tab whose box is typed into: on Home it may be any of them.
    pub(super) fn typist(&mut self) -> usize {
        if !self.at_home() {
            return self.active;
        }
        let owners: Vec<usize> = self.home_parts(true).into_iter().filter_map(|p| self.place_of(p.owner())).collect();
        let writes = owners.into_iter().find(|i| self.panels[*i].field().is_some_and(|f| f.active()));
        writes.unwrap_or_else(|| self.handles())
    }

    /// The tab an action is for.
    pub(super) fn meant_for(&self, a: &Action) -> usize {
        if self.at_home() { home::owner(a).and_then(|id| self.place_of(id)).unwrap_or(self.active) } else { self.active }
    }

    /// Does what was clicked, dragged or typed; whether that has to be drawn.
    pub(super) fn act(&mut self, a: &Action) -> bool {
        if let Action::Home(h) = a {
            return self.home_action(*h);
        }
        let i = self.meant_for(a);
        if is_typing_box(a) {
            // One box takes the keyboard over from another.
            for (_, p) in self.panels.iter_mut().enumerate().filter(|(k, _)| *k != i) {
                if let Some(f) = p.field().filter(|f| f.active()) {
                    f.let_go();
                }
            }
        }
        self.with_panel(i, |p, ctx| p.on_action(a, ctx))
    }

    pub(super) fn home_action(&mut self, a: HomeAction) -> bool {
        match a {
            HomeAction::Settings => {
                self.open_settings();
                if self.size == SizeClass::Expanded {
                    self.collapse();
                }
                false
            }
            HomeAction::List(part) => {
                if !self.show_list(part, true) {
                    return false;
                }
                self.glide = Default::default();
                self.stop_glide();
                true
            }
        }
    }

    /// Another of the lists that share a place on Home. `music`: on the island's
    /// Home, not the dock's. False: it is that one already.
    pub(super) fn show_list(&mut self, part: HomePart, music: bool) -> bool {
        let was = home::list(&self.home_parts(music));
        if was == Some(part) {
            return false;
        }
        if let Some(was) = was {
            self.tell_owner(was, AtHome::Gone);
        }
        home::choose(part);
        self.tell_owner(part, AtHome::Seen);
        true
    }

    /// How large Home wants to be, below the row of tabs (DIP).
    pub(super) fn home_wants(&self) -> (f32, f32) {
        let island = &self.cfg.current.island;
        let w = island.expanded_w.max(crate::layout::OPEN_WIDTH_MIN) - 2.0 * crate::layout::shoulder_dip(island, SizeClass::Expanded);
        // What `draw_tabs` leaves of it.
        let full = RectF { x: 0.0, y: 0.0, w, h: self.open_room().1 };
        let area = tabs::area(full);
        let parts = self.home_parts(true);
        let (_, h) = home::size(&parts, &self.panels, (area.w, area.h));
        (w, full.h - area.h + h - tabs::TAB_ROW_HEIGHT)
    }

    /// How often the open tab is drawn again by itself.
    pub(super) fn open_tick(&self) -> Option<u32> {
        if !self.at_home() {
            return self.panels[self.active].tick_ms();
        }
        self.home_tick(&self.home_parts(true))
    }

    /// The same for Home with these parts, wherever it is open.
    pub(super) fn home_tick(&self, parts: &[HomePart]) -> Option<u32> {
        let of = |p: &HomePart| self.place_of(p.owner()).and_then(|i| self.panels[i].home_tick());
        parts.iter().map(of).fold(Some(clock::delay_now()), sooner)
    }

    /// The pointer is here on the island (DIP), or nowhere on it.
    pub(super) fn point(&mut self, at: Option<(f32, f32)>) {
        let mut changed = false;
        if self.at_home() {
            for i in self.home_parts(true).into_iter().filter_map(|p| self.place_of(p.owner())).collect::<Vec<_>>() {
                changed |= self.panels[i].pointed(at);
            }
        } else if self.size == SizeClass::Expanded {
            changed = self.panels[self.active].pointed(at);
        }
        if changed {
            self.redraw();
        }
    }

    /// Win+N, while the dock is away: Home with what others have written. A second
    /// time it closes.
    pub(super) fn ask_messages(&mut self) -> bool {
        let there = self.home_parts(true).contains(&HomePart::Notifications) && self.place_of(PanelId::Home).is_some();
        if !there {
            return self.only_seen(PanelId::Notifications) || self.ask_tab(PanelId::Notifications);
        }
        if self.at_home() && home::list(&self.home_parts(true)) != Some(HomePart::Notifications) {
            if self.home_action(HomeAction::List(HomePart::Notifications)) {
                self.redraw();
            }
            return true;
        }
        if !self.at_home() {
            // Home is told as it opens.
            home::choose(HomePart::Notifications);
        }
        self.only_seen(PanelId::Home) || self.ask_tab(PanelId::Home)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_is_drawn_again_with_whatever_changes_first() {
        assert_eq!((sooner(Some(900), Some(40)), sooner(Some(900), None), sooner(None, None)), (Some(40), Some(900), None));
    }
}
