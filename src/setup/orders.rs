//! What can be asked of the program from a command line:
//! `halong.exe --quit` ends the running copy, `--restore` brings Windows'
//! taskbar back when nothing else has. Both come back once it is done, with 0
//! if it worked.

use std::time::Duration;

use super::install;
use super::smooth::{self, State};
use crate::log;
use crate::taskbar::explorer;
use crate::trial;
use crate::window::overlay::CLASS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Quit,
    Restore,
}

/// So often the taskbar is looked for, once a second: Explorer may be starting.
const TRIES: u32 = 10;

/// `args` with the program's own name.
pub fn asked(args: &[String]) -> Option<Order> {
    match args.get(1)?.as_str() {
        "--quit" => Some(Order::Quit),
        "--restore" => Some(Order::Restore),
        _ => None,
    }
}

pub fn run(order: Order) -> i32 {
    let done = match order {
        Order::Quit => quit(),
        Order::Restore => restore(),
    };
    done.map_or_else(
        |e| {
            log::debug(&e);
            1
        },
        |()| 0,
    )
}

/// The copy with the same data: one for trying things ends only its own kind.
fn quit() -> Result<(), String> {
    let class = trial::named(CLASS);
    install::quit(windows::core::PCWSTR(class.as_ptr()))
}

fn restore() -> Result<(), String> {
    if trial::on() {
        return Err("NP_HOME is set: such a copy never hides the taskbar".into());
    }
    let smooths = || smooth::state() == State::HasTaskbar;
    let not_ours = || Err("Smooth is running: the taskbar is its own (smooth.exe --restore)".into());
    if smooths() {
        return not_ours();
    }
    // It would hide it again.
    quit()?;
    if !explorer::note_left() {
        // Nobody knows of it. What the person set for it stays as it is.
        explorer::show_only();
        return Ok(());
    }
    for _ in 0..TRIES {
        if explorer::restore() {
            std::thread::sleep(explorer::CALM);
            explorer::settle();
            return Ok(());
        }
        // It had only just started, and has taken it now.
        if smooths() {
            return not_ours();
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err("Windows' taskbar was not found; it is restored at the next start".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_word_is_an_order() {
        let of = |v: &[&str]| asked(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!((of(&["x.exe", "--quit"]), of(&["x.exe", "--restore"])), (Some(Order::Quit), Some(Order::Restore)));
        for none in [&["x.exe"][..], &["--quit"], &["x.exe", "--startup"], &["x.exe", "--install-to", "--quit"], &["x.exe", "quit"]] {
            assert_eq!(of(none), None, "{none:?}");
        }
    }
}
