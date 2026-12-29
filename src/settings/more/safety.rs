//! Rows about Smooth, where it is still on this PC: asking it to end, so that
//! the dock can start, and taking its settings over.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

use super::{Answer, Block, Press};
use crate::config::{self, Config};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::settings::edit::{self, SaveError};
use crate::settings::model::{Control, Row, row};
use crate::settings::widgets::{self, INSET};
use crate::setup::{older, smooth, takeover};
use crate::taskbar::pins;
use crate::ui::painter::Painter;

/// Asking Smooth to end, while it runs. A copy for trying things ends nobody's.
pub fn quit_smooth() -> Option<Row> {
    (smooth::runs() && !crate::trial::on()).then(|| row(k!("Smooth is still running"), k!("Only one program can take the taskbar's place, so the dock waits"), Control::Block(&Quit)))
}

/// Taking its settings over, where it has any.
pub fn take_over_smooth() -> Option<Row> {
    smooth::has_settings().then(|| row(k!("Settings from Smooth"), k!("Its pinned apps, bar, weather and AI limits; its own files stay as they are"), Control::Block(&TakeOver)))
}

/// From the row's top to its button, and to the line under that.
pub(super) const BUTTON: f32 = 58.0;
const WORDS: f32 = 98.0;
pub(super) const HEIGHT: f32 = 128.0;

fn draw_button(p: &mut Painter, r: RectF, label: &str, what: &'static str, hits: &mut Vec<(RectF, Press)>) {
    hits.push((widgets::button(p, r.x + INSET, r.y + BUTTON, label), Press::new(what, "")));
}

pub(super) fn draw_words(p: &mut Painter, r: RectF, words: &str) {
    p.text(words, RectF { x: r.x + INSET, y: r.y + WORDS, w: r.w - 2.0 * INSET, h: 18.0 }, &widgets::said(p));
}

pub(super) fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- ending Smooth ----

struct Quit;

/// When it was asked to end.
static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
/// It has this long.
const ENDING: Duration = Duration::from_secs(12);

/// Where things stand.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ending {
    Runs,
    Waiting,
    /// It was asked, and is still there.
    Refused,
    Gone,
}

fn ending(runs: bool, asked: Option<Duration>) -> Ending {
    match asked {
        _ if !runs => Ending::Gone,
        None => Ending::Runs,
        Some(since) if since < ENDING => Ending::Waiting,
        Some(_) => Ending::Refused,
    }
}

fn now() -> Ending {
    ending(smooth::runs(), locked(&ASKED).map(|a| a.elapsed()))
}

impl Block for Quit {
    fn height(&self, _: &Config, _: f32) -> f32 {
        HEIGHT
    }

    fn draw(&self, p: &mut Painter, r: RectF, _: &Config, hits: &mut Vec<(RectF, Press)>) {
        let now = now();
        if matches!(now, Ending::Runs | Ending::Refused) {
            draw_button(p, r, tr("Quit Smooth"), "quit", hits);
        }
        draw_words(
            p,
            r,
            match now {
                Ending::Runs => tr("It starts again when you next sign in, unless you turn that off in its settings"),
                Ending::Waiting => tr("Waiting for Smooth to end…"),
                Ending::Refused => tr("Smooth didn't end. Quit it from its own menu."),
                Ending::Gone => tr("Smooth has ended"),
            },
        );
    }

    fn press(&self, _: &Press, _: &Config, _: HWND) -> Answer {
        if !smooth::ask_to_quit() {
            log::debug("Smooth couldn't be asked to end");
        }
        *locked(&ASKED) = Some(Instant::now());
        Answer::Watch
    }

    fn busy(&self) -> bool {
        now() == Ending::Waiting
    }
}

// ---- its settings ----

struct TakeOver;

/// What came of it, until the next start.
static SAID: Mutex<Option<String>> = Mutex::new(None);

impl Block for TakeOver {
    fn height(&self, _: &Config, _: f32) -> f32 {
        if locked(&SAID).is_some() { HEIGHT } else { HEIGHT - 26.0 }
    }

    fn draw(&self, p: &mut Painter, r: RectF, _: &Config, hits: &mut Vec<(RectF, Press)>) {
        draw_button(p, r, tr("Take over"), "take", hits);
        if let Some(words) = &*locked(&SAID) {
            draw_words(p, r, words);
        }
    }

    fn press(&self, _: &Press, _: &Config, _: HWND) -> Answer {
        *locked(&SAID) = Some(take_over());
        // This window shows the settings too.
        crate::settings::window::reread();
        Answer::Nothing
    }
}

/// Does it, and says how it went.
pub fn take_over() -> String {
    let taken = takeover::from_smooth(&smooth::settings().unwrap_or_default(), pins::known_folder);
    if taken.keys.is_empty() {
        return tr("Nothing could be read from Smooth's settings").into();
    }
    let dir = config::data_dir();
    if let Err(e) = older::copy(&dir, older::BEFORE_SMOOTH) {
        log::debug(&format!("the settings weren't copied, so nothing is taken over: {e}"));
        return trf("Not saved. This program can't write to its folder: {}", &[&dir.display()]);
    }
    match edit::save_accepted(&taken.keys) {
        Ok(n) => {
            takeover::follow(taken.calendars);
            trf("{} settings taken over; the ones before are in the folder before-smooth", &[&n])
        }
        Err(SaveError::Disk(e)) => {
            log::debug(&e);
            trf("Not saved. This program can't write to its folder: {}", &[&dir.display()])
        }
        Err(SaveError::Refused(_)) => tr("Not saved. There is a mistake in config.toml.").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_has_a_moment_to_end_and_then_it_is_said() {
        let s = Duration::from_secs;
        assert_eq!(ending(true, None), Ending::Runs);
        assert_eq!((ending(true, Some(s(3))), ending(true, Some(s(12)))), (Ending::Waiting, Ending::Refused));
        assert_eq!((ending(false, None), ending(false, Some(s(3)))), (Ending::Gone, Ending::Gone));
    }

    /// The two cards. Run: NP_SHOTS=<folder> cargo test picture_smooth -- --ignored
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_smooth_rows() {
        crate::ui::painter::shot::take("settings-smooth", 612, 2 * HEIGHT as u32, |p| {
            let mut hits = Vec::new();
            for (i, b) in [&Quit as &dyn Block, &TakeOver].into_iter().enumerate() {
                let at = RectF { x: 0.0, y: i as f32 * HEIGHT, w: 612.0, h: HEIGHT };
                b.draw(p, at, &Config::default(), &mut hits);
            }
        });
    }
}
