//! The AI plans' limits and the agents, as far as the island itself has to do
//! with them: starting and stopping what reads them (`ai::limits`), and the
//! popups for their news.

use super::*;

use crate::ai::agents;
use crate::ai::limits::{self, LimitsAction};
use crate::settings::edit::{save_keys, toml_array};


/// Ends what reads, before the app does.
pub(super) fn stop() {
    limits::stop();
    agents::stop();
}

/// A limit nearly used up, or free again.
pub(super) struct LimitNews {
    pub name: String,
    pub window: String,
    pub back: bool,
    /// Per cent.
    pub left: f32,
}

/// An agent in T3 Code that is done, or can't go on alone.
pub(super) struct AgentNews {
    pub title: String,
    pub detail: String,
    pub thread: String,
    pub waits: bool,
}

/// The popup for an agent. `link`: where a click goes; without one it takes none.
fn popup_for_agent(n: AgentNews, link: String) -> PopupKind {
    PopupKind::Agent { title: n.title, detail: n.detail, link, waits: n.waits }
}

/// What the popup says: whose limit, and how it is with it. `resets`: in how
/// many seconds it starts over, if that is known.
fn popup_for(n: &LimitNews, resets: Option<i64>) -> PopupKind {
    if n.back {
        return PopupKind::Limit { title: format!("{}: {}", n.name, tr("limit is back")), detail: n.window.clone(), back: true };
    }
    let left = trf("{}% left", &[&(n.left.max(0.0).round() as u32)]);
    let mut detail = format!("{}: {left}", n.window);
    if let Some(secs) = resets {
        detail += &format!(", {}", trf("resets in {}", &[&limits::span(secs)]));
    }
    PopupKind::Limit { title: format!("{}: {}", n.name, tr("limit nearly used up")), detail, back: false }
}

impl App {
    /// The settings changed: reads what is wanted now.
    pub(super) fn sync_limits(&mut self) {
        let cfg = &self.cfg.current;
        // An address may hold a secret, which config.toml can't keep.
        if let Some((sources, accounts)) = crate::ai::own::take_over(&cfg.limits) {
            let keys = [("sources", toml_array(&sources)), ("accounts", crate::ai::own::accounts_toml(&accounts))];
            match save_keys("limits", &keys.each_ref().map(|(k, v)| (*k, v.as_str()))) {
                Ok(_) => {
                    crate::settings::window::reread();
                    self.tx.send(AppEvent::ConfigChanged);
                }
                Err(e) => log::debug(&format!("the addresses of limits stay in config.toml: {e}")),
            }
        }
        if !self.panels.iter().any(|p| p.id() == PanelId::Ai) {
            // Switched off while it was open, the tab didn't close first.
            limits::looking(false);
        }
        limits::sync(&cfg.limits, cfg.taskbar.limits && taskbar::shows(&cfg.taskbar), &self.tx);
        agents::sync(cfg.popups.agents, &self.tx);
    }

    /// The dock's limits were clicked: the AI tab on top, which says why if
    /// there are none. Without that tab, Settings.
    pub(super) fn open_limits(&mut self) {
        if !self.panels.iter().any(|p| p.id() == PanelId::Ai) {
            return self.open_settings_on("AI");
        }
        if self.open_tab(PanelId::Ai) && self.reads_limits() {
            self.panel_action(&Action::Limits(LimitsAction::Open));
        }
    }

    /// They are others: an open Settings window lists them too.
    pub(super) fn on_limits(&mut self) {
        crate::settings::window::refresh();
        self.route_to_panels(&AppEvent::LimitsChanged);
    }

    /// The AI tab is open, so whoever looks sees them.
    fn reads_limits(&self) -> bool {
        self.size == SizeClass::Expanded && self.panels[self.active].id() == PanelId::Ai
    }

    /// Only comes when it is wanted (`[limits] warn`).
    pub(super) fn on_limit_news(&mut self, n: LimitNews) {
        if self.reads_limits() {
            return;
        }
        let now = limits::now();
        let plans = limits::plans();
        let of = plans.iter().filter(|p| p.name == n.name).flat_map(|p| &p.windows).find(|w| limits::window_name(w) == n.window);
        let resets = of.map(|w| w.resets_at - now).filter(|s| *s > 0);
        self.push_popup(popup_for(&n, resets));
    }

    /// Only comes when it is wanted (`[popups] agents`), and not while T3 Code
    /// is in front.
    pub(super) fn on_agent_news(&mut self, n: AgentNews) {
        // It stands there, on top.
        if self.reads_limits() && n.waits {
            return;
        }
        let link = agents::link(&n.thread);
        self.push_popup(popup_for_agent(n, link));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_an_agents_popup_goes_to_its_thread_and_one_that_waits_is_not_lost() {
        let news = |waits| AgentNews { title: "Payment".into(), detail: "Finished".into(), thread: "a".into(), waits };
        let k = popup_for_agent(news(true), "t3code://threads/e/a".into());
        assert_eq!(k.click(), Some(crate::popups::Click::Open("t3code://threads/e/a".into())));
        assert!(k.can_wait() && k.asks() && k.keeps_quiet());
        assert!(!popup_for_agent(news(false), String::new()).can_wait());
    }

    #[test]
    fn a_warning_says_how_much_is_left_and_when_it_starts_over() {
        let news = |back, left| LimitNews { name: "Claude".into(), window: "Session".into(), back, left };
        let said = |k: PopupKind| match k {
            PopupKind::Limit { title, detail, back } => (title, detail, back),
            other => panic!("{other:?}"),
        };
        assert_eq!(said(popup_for(&news(false, 8.4), Some(3900))), ("Claude: limit nearly used up".into(), "Session: 8% left, resets in 1 h 5 min".into(), false));
        assert_eq!(said(popup_for(&news(false, -1.0), None)).1, "Session: 0% left");
        assert_eq!(said(popup_for(&news(true, 100.0), None)), ("Claude: limit is back".into(), "Session".into(), true));
    }
}
