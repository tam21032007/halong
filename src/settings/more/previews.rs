//! The apps hidden from the dock.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use super::{Answer, Block, Press};
use crate::config::Config;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::settings::apps::{BOTTOM, LINE_H, TOP, chip_at, grid_h, note};
use crate::settings::edit::toml_array;
use crate::settings::widgets;
use crate::ui::painter::Painter;

/// The apps taken off the dock, each to be had back.
pub struct Hidden;

/// What apps are called, by the key of their button: read on a thread, as a file
/// may be on a drive that takes its time.
static NAMES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
static NAMING: AtomicBool = AtomicBool::new(false);

/// The name in Start, or that of the program; the last part of the key as long as
/// neither is known.
fn plain_name(key: &str) -> String {
    crate::music::panel::app_name(key)
}

fn name_of(key: &str) -> Option<String> {
    if key.contains('\\') { crate::taskmgr::sys::file_description(key) } else { crate::taskbar::icons::shell_name(&format!(r"shell:AppsFolder\{key}")) }
}

fn names() -> std::sync::MutexGuard<'static, BTreeMap<String, String>> {
    NAMES.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_names(keys: &[String]) {
    let unknown: Vec<String> = keys.iter().filter(|k| !names().contains_key(*k)).cloned().collect();
    if unknown.is_empty() || NAMING.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new().name("hidden-apps".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for key in unknown {
            let name = name_of(&key).unwrap_or_else(|| plain_name(&key));
            names().insert(key, name);
        }
        NAMING.store(false, Ordering::SeqCst);
        crate::settings::window::refresh();
    });
    if let Err(e) = spawned {
        log::debug(&format!("names of hidden apps: {e}"));
        NAMING.store(false, Ordering::SeqCst);
    }
}

impl Block for Hidden {
    fn height(&self, cfg: &Config, w: f32) -> f32 {
        let n = cfg.taskbar.hidden_apps.len();
        TOP + if n == 0 { LINE_H } else { grid_h(n, w) } + BOTTOM
    }

    fn draw(&self, p: &mut Painter, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, Press)>) {
        let (all, top) = (&cfg.taskbar.hidden_apps, r.y + TOP);
        if all.is_empty() {
            return note(p, r, top, tr("No app is hidden."));
        }
        read_names(all);
        for (i, key) in all.iter().enumerate() {
            let chip = chip_at(r, top, i);
            let name = names().get(key).cloned().unwrap_or_else(|| plain_name(key));
            widgets::chip(p, chip, &name, Some(tr("Click to show it")), false);
            hits.push((chip, Press::new("show", key.clone())));
        }
    }

    fn press(&self, what: &Press, cfg: &Config, _: HWND) -> Answer {
        let left: Vec<String> = cfg.taskbar.hidden_apps.iter().filter(|k| **k != what.which).cloned().collect();
        Answer::Write { table: "taskbar", keys: vec![("hidden_apps", toml_array(&left))] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    fn cfg() -> Config {
        let mut c = Config::default();
        c.taskbar.hidden_apps = vec!["made.up.browser".into(), r"c:\tools\made up\player.exe".into(), "made.up_1!chat".into()];
        names().extend([("made.up.browser".into(), "Browser".into()), (r"c:\tools\made up\player.exe".into(), "A player with quite a long name".into()), ("made.up_1!chat".into(), "Chat".into())]);
        c
    }

    fn drawn(name: &str, cfg: &Config, w: f32) -> Vec<(RectF, Press)> {
        let h = Hidden.height(cfg, w);
        let mut hits = Vec::new();
        shot::take(name, w as u32, h as u32, |p| {
            let r = RectF { x: 0.0, y: 0.0, w, h };
            widgets::card(p, r);
            Hidden.draw(p, r, cfg, &mut hits);
        });
        for (r, press) in &hits {
            assert!(r.x >= 0.0 && r.x + r.w <= w && r.y >= 40.0 && r.y + r.h <= h, "{press:?} at {r:?} in {w} x {h}");
        }
        hits
    }

    #[test]
    fn a_hidden_app_comes_back_with_a_click_and_the_others_stay() {
        let c = cfg();
        for w in [500.0, 640.0] {
            assert_eq!(drawn("settings-hidden", &c, w).len(), 3);
        }
        let Answer::Write { table, keys } = Hidden.press(&Press::new("show", r"c:\tools\made up\player.exe"), &c, HWND::default()) else { panic!("it writes") };
        assert_eq!((table, keys), ("taskbar", vec![("hidden_apps", r#"["made.up.browser", "made.up_1!chat"]"#.to_string())]));
        assert!(drawn("settings-hidden-none", &Config::default(), 640.0).is_empty());
    }

    #[test]
    fn an_app_is_named_by_the_end_of_its_key_until_its_name_is_read() {
        assert_eq!(plain_name(r"c:\tools\player.exe"), "Player");
        assert_eq!(plain_name("made.up_1!chat"), "Chat");
    }
}
