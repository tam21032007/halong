//! The very end of the program.
//!
//! Ended the usual way, Windows first stops every other thread and then lets
//! each DLL and each `thread_local!` say goodbye. What still holds the graphics
//! device lets go of it only there, and the driver may wait for a thread of its
//! own that is gone by then: the window has closed, but the process stays and
//! keeps a processor core busy for ever (seen with PixelPerch 1.4.2 and an Intel
//! driver). By then everything that has to be put back or written has been, so
//! nobody is asked any more.

use std::io::Write;

use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

/// Ends the program here, with `code`.
pub fn now(code: i32) -> ! {
    // What was said to the program that started this one still has to arrive.
    let _ = std::io::stdout().flush();
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code as u32);
    }
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    const PLAY: &str = "NP_TEST_PLAYS_THE_END";

    /// Lets go as the driver does: never.
    struct Stuck;

    impl Drop for Stuck {
        fn drop(&mut self) {
            loop {
                std::hint::spin_loop();
            }
        }
    }

    thread_local! {
        static HELD: Stuck = const { Stuck };
    }

    /// Not a test of its own: started again by the next one, it is the program
    /// that ends while something still holds the graphics device.
    #[test]
    fn plays_the_end() {
        if std::env::var_os(PLAY).is_some() {
            HELD.with(|_| {});
            super::now(7);
        }
    }

    #[test]
    fn the_program_ends_even_if_something_never_lets_go() {
        let mut it = Command::new(std::env::current_exe().unwrap());
        it.args(["--exact", "leave::tests::plays_the_end"]).env(PLAY, "1").creation_flags(CREATE_NO_WINDOW.0);
        let mut it = it.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let from = Instant::now();
        let mut end = None;
        while end.is_none() && from.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
            end = it.try_wait().unwrap();
        }
        let _ = (it.kill(), it.wait());
        assert_eq!(end.map(|e| e.code()), Some(Some(7)), "it hangs");
    }
}
