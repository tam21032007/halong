//! Web pages fetched by a process of its own (`halong.exe --fetch`), which ends
//! as soon as nothing more is asked. What Windows loads for the first secure page
//! (thirty libraries, their threads and certificates) never goes again: one look
//! for an update left 5 MB in a program that otherwise asks nobody. This way it
//! goes with the process, as with `taskbar::icon_helper`.
//!
//! It is asked through its input and answers through its output:
//!
//! ```text
//! asked:  the most bytes to read, length, the address as UTF-8
//! answer: 0 = failed, 1 = no page (or a longer one), 2 = the page;
//!         the server's number, or that of the error; length; the page
//! ```
//!
//! All numbers are 32 bits, the low byte first. The address may have a key in it,
//! so it is never on the command line, where every program can read it.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::{Error, HRESULT, Result};

use super::{Answer, Here, MAX_BYTES};

const ARG: &str = "--fetch";
/// No address is as long.
const MOST_TEXT: u32 = 64 * 1024;
const FAILED: u32 = 0;
const NOTHING: u32 = 1;
const PAGE: u32 = 2;

pub struct Helper {
    ask: ChildStdin,
    said: ChildStdout,
    /// It ends by itself once `ask` is gone.
    _child: Child,
}

impl Helper {
    pub fn start() -> std::io::Result<Helper> {
        let mut child = Command::new(program()?).arg(ARG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0).spawn()?;
        let gone = || std::io::Error::from(std::io::ErrorKind::BrokenPipe);
        Ok(Helper { ask: child.stdin.take().ok_or_else(gone)?, said: child.stdout.take().ok_or_else(gone)?, _child: child })
    }

    /// What `Here::answer` says, by the helper. The outer error: it is gone.
    pub fn answer(&mut self, url: &str, most: u32) -> std::io::Result<Result<Answer>> {
        self.ask.write_all(&question(url, most))?;
        self.ask.flush()?;
        read_answer(&mut self.said)
    }
}

/// This program. A test isn't it: NP_HELPER says where it is.
fn program() -> std::io::Result<std::path::PathBuf> {
    #[cfg(test)]
    return std::env::var_os("NP_HELPER").map(Into::into).ok_or(std::io::ErrorKind::NotFound.into());
    #[cfg(not(test))]
    std::env::current_exe()
}

fn question(url: &str, most: u32) -> Vec<u8> {
    let mut q = most.to_le_bytes().to_vec();
    q.extend((url.len() as u32).to_le_bytes());
    q.extend(url.as_bytes());
    q
}

fn number(from: &mut impl Read) -> std::io::Result<u32> {
    let mut b = [0; 4];
    from.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

/// `None` at the end, when nothing more is asked.
fn read_question(from: &mut impl Read) -> Option<(String, u32)> {
    let (most, len) = (number(from).ok()?, number(from).ok()?);
    if len > MOST_TEXT {
        return None;
    }
    let mut text = vec![0; len as usize];
    from.read_exact(&mut text).ok()?;
    Some((String::from_utf8(text).ok()?, most))
}

fn write_answer(to: &mut impl Write, answer: Result<Answer>) -> std::io::Result<()> {
    let (kind, number, page) = match answer {
        Ok((number, Some(page))) => (PAGE, number, page),
        Ok((number, None)) => (NOTHING, number, Vec::new()),
        Err(e) => (FAILED, e.code().0, Vec::new()),
    };
    to.write_all(&[kind.to_le_bytes(), number.to_le_bytes(), (page.len() as u32).to_le_bytes()].concat())?;
    to.write_all(&page)?;
    to.flush()
}

fn read_answer(from: &mut impl Read) -> std::io::Result<Result<Answer>> {
    let (kind, code, len) = (number(from)?, number(from)? as i32, number(from)?);
    // Nobody asks for more than that, so it can't be one of ours.
    if len > MAX_BYTES {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut page = vec![0; len as usize];
    from.read_exact(&mut page)?;
    Ok(match kind {
        PAGE => Ok((code, Some(page))),
        NOTHING => Ok((code, None)),
        FAILED => Err(Error::from_hresult(HRESULT(code))),
        _ => return Err(std::io::ErrorKind::InvalidData.into()),
    })
}

/// Whether this process is the helper.
pub fn is_helper(args: &[String]) -> bool {
    args.get(1).is_some_and(|a| a == ARG)
}

/// The helper's whole life.
pub fn run() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let (mut from, mut to) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut here = None;
    while let Some((url, most)) = read_question(&mut from) {
        let answer = Here::kept(&mut here).and_then(|h| h.answer(&url, most.min(MAX_BYTES)));
        if write_answer(&mut to, answer).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::E_ACCESSDENIED;

    #[test]
    fn questions_arrive_as_they_were_asked_until_there_are_no_more() {
        let mut all = question("https://example.org/?q=ü", 77).repeat(2);
        all.extend([1, 2]);
        let mut from = all.as_slice();
        for _ in 0..2 {
            assert_eq!(read_question(&mut from), Some(("https://example.org/?q=ü".to_string(), 77)));
        }
        assert_eq!(read_question(&mut from), None, "cut short: the end");
        assert_eq!(read_question(&mut [9u32.to_le_bytes(), u32::MAX.to_le_bytes()].concat().as_slice()), None, "nonsense");
    }

    #[test]
    fn a_page_a_refusal_and_an_error_arrive_as_what_they_are() {
        let through = |a: Result<Answer>| {
            let mut wire = Vec::new();
            write_answer(&mut wire, a).unwrap();
            read_answer(&mut wire.as_slice())
        };
        assert_eq!(through(Ok((200, Some(b"page".to_vec())))).unwrap().unwrap(), (200, Some(b"page".to_vec())));
        assert_eq!(through(Ok((200, Some(Vec::new())))).unwrap().unwrap(), (200, Some(Vec::new())), "an empty page is a page");
        assert_eq!(through(Ok((404, None))).unwrap().unwrap(), (404, None));
        assert_eq!(through(Err(E_ACCESSDENIED.into())).unwrap().unwrap_err().code(), E_ACCESSDENIED);
    }

    #[test]
    fn a_helper_that_ends_in_the_middle_or_talks_nonsense_is_not_believed() {
        let mut wire = Vec::new();
        write_answer(&mut wire, Ok((200, Some(vec![7; 9])))).unwrap();
        assert!(read_answer(&mut &wire[..wire.len() - 1]).is_err() && read_answer(&mut &wire[..5]).is_err());
        let words = |w: [u32; 3]| w.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>();
        assert!(read_answer(&mut words([PAGE, 200, u32::MAX]).as_slice()).is_err());
        assert!(read_answer(&mut words([9, 200, 0]).as_slice()).is_err());
    }

    #[test]
    fn only_its_own_word_makes_a_helper() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_helper(&args(&["halong.exe", "--fetch"])));
        assert!(!is_helper(&args(&["halong.exe"])) && !is_helper(&args(&["halong.exe", "--icons"])));
    }
}
