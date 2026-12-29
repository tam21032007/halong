//! Home as a tab of the island. It has a place among the tabs and nothing else:
//! what stands on it belongs to others, so the App draws it (`app/home.rs`).

use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::Painter;

#[derive(Default)]
pub struct HomePanel;

impl Panel for HomePanel {
    fn id(&self) -> PanelId {
        PanelId::Home
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {}

    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, _p: &mut Painter, _area: RectF, _hits: &mut Vec<HitRegion>) {}

    fn on_action(&mut self, _a: &Action, _ctx: &mut Ctx) -> bool {
        false
    }

    fn on_event(&mut self, _e: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }
}

/// The tabs it shows, with something made up in each, for pictures.
#[cfg(test)]
pub(crate) fn sample(music: bool) -> Vec<Box<dyn Panel>> {
    let vi = crate::i18n::current() == crate::i18n::Lang::Vi;
    super::hello::named(if vi { "Trần Minh Tâm".into() } else { "Ada King".into() });
    let mut all: Vec<Box<dyn Panel>> = vec![
        Box::new(crate::widgets::panel::WidgetsPanel::for_picture()),
        Box::new(crate::clipboard::panel::ClipPanel::for_picture(vi)),
        Box::new(crate::todo::panel::TodoPanel::for_picture(vi)),
        Box::new(crate::notifications::panel::NotifPanel::for_picture(vi)),
        Box::new(crate::calendar::panel::CalendarPanel::for_picture(vi)),
    ];
    if music {
        all.push(Box::new(crate::music::panel::MusicPanel::for_picture()));
    }
    all
}

/// Gives them the pictures that need something to draw on.
#[cfg(test)]
pub(crate) fn dress(p: &mut Painter, _panels: &mut [Box<dyn Panel>]) {
    use crate::config::Rgba;
    use crate::ui::{app_icons, painter::shot};
    app_icons::pretend("Chat", false, shot::app_icon(p, 64, '\u{E8BD}', Rgba(0x2E, 0xAD, 0x5B, 0xFF)));
    app_icons::pretend("Mail", false, shot::app_icon(p, 64, '\u{E715}', Rgba(0x3B, 0x82, 0xF6, 0xFF)));
    app_icons::pretend("anna", true, shot::landscape(p, 64, 64, 3));
}
