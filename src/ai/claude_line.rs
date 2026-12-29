//! Claude Code's status line. Claude Code tells the command behind it how much
//! of the plan is used and when it starts over. Being that command is the
//! documented way to know, and needs no access to anybody's account.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! Its settings belong to another program, so they change only on a click,
//! with a copy beside them, and everything can be put back. A file that can't
//! be read as JSON is left alone. A line that Smooth put there stays as it is
//! until somebody connects here; what it tells Smooth is read too.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use smooth_core::config::{Ai, Count};
use smooth_core::usage::{self, Plan};
use windows::Win32::Storage::FileSystem::GetShortPathNameW;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::HSTRING;

use crate::{kept, log};

/// How Claude Code starts us; Smooth has the same.
const FLAG: &str = "--claude-statusline";
/// More than this Claude Code never says.
const MOST_SAID: u64 = 1 << 20;
/// The same numbers are written down again after this long, to show that they
/// are still true.
const AGAIN: Duration = Duration::from_secs(60);

/// Whether this start is one of those. They come many times an hour, so they
/// must end before anything else is set up.
pub fn asked(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| a == FLAG)
}

/// What Claude Code told last.
pub fn told_file() -> PathBuf {
    told_in(&crate::config::data_dir())
}

fn told_in(data: &Path) -> PathBuf {
    data.join("claude.json")
}

/// Where Smooth keeps its own files.
pub fn smooth_folder() -> Option<PathBuf> {
    let set = |v: &str| std::env::var_os(v).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("SMOOTH_HOME").or_else(|| Some(set("LOCALAPPDATA")?.join("Smooth")))
}

/// How things stand with the status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// This copy of the program can't be connected: it is only for trying, or
    /// can't be started by its path.
    NotHere,
    /// Claude Code isn't on this PC.
    NoClaude,
    /// Its settings can't be read, so they are left alone.
    Unreadable,
    /// There is no line, or one of the user's own.
    Free,
    Connected,
    /// Smooth has it.
    Smooth,
    /// Another copy of this program has it.
    Another,
    /// It was connected to a copy that isn't there any more.
    Lost,
    /// A command of the user's own runs it: they know better.
    Wrapped,
}

/// Why nothing was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NotHere,
    NoClaude,
    Unreadable,
    /// A file couldn't be written, or somebody else just did.
    Unsaved,
    /// Nobody knows any more what stood there before us.
    Forgotten,
}

/// What was there before us, in our own folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Before {
    /// `statusLine` as it stood.
    line: Option<Value>,
    /// The command of the user's own, which goes on running behind ours.
    own: Option<String>,
}

/// The files it is about.
struct Files {
    settings: PathBuf,
    data: PathBuf,
    exe: PathBuf,
    smooth: Option<PathBuf>,
}

/// Claude Code's settings as they were read.
struct Settings {
    bytes: Option<Vec<u8>>,
    map: Map<String, Value>,
}

fn claude_settings() -> PathBuf {
    let set = |v: &str| std::env::var_os(v).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("CLAUDE_CONFIG_DIR").unwrap_or_else(|| set("USERPROFILE").unwrap_or_default().join(".claude")).join("settings.json")
}

/// The command of a status line.
fn command(map: &Map<String, Value>) -> Option<&str> {
    command_of(map.get("statusLine")?)
}

fn command_of(line: &Value) -> Option<&str> {
    line.get("command")?.as_str()
}

/// Which program a line of ours or Smooth's runs. `None` if that is not plain
/// to see: somebody has put a command of their own around it.
fn copy_in(line: &str) -> Option<&Path> {
    let before = line.split_once(FLAG)?.0.trim();
    let p = before.strip_prefix('"').and_then(|p| p.strip_suffix('"')).unwrap_or(before);
    (Path::new(p).is_absolute() && !p.contains('"') && p.matches(':').count() == 1).then_some(Path::new(p))
}

/// The same file, however its path is written.
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => {
            let plain = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
            plain(a) == plain(b)
        }
    }
}

fn is_smooth(copy: &Path) -> bool {
    copy.file_name().is_some_and(|n| n.eq_ignore_ascii_case("smooth.exe"))
}

/// A path that works in every shell Claude Code uses: with forward slashes,
/// and without spaces where Windows knows a short name.
fn for_shells(exe: &Path) -> String {
    let long = exe.to_string_lossy();
    let mut buf = [0u16; 1024];
    let short = if long.contains(' ') { unsafe { GetShortPathNameW(&HSTRING::from(exe.as_os_str()), Some(&mut buf)) as usize } } else { 0 };
    let path = if short == 0 || short >= buf.len() { long.into_owned() } else { String::from_utf16_lossy(&buf[..short]) };
    let path = path.replace('\\', "/");
    if path.contains(' ') { format!("\"{path}\"") } else { path }
}

impl Files {
    fn here() -> Files {
        Files {
            settings: claude_settings(),
            data: crate::config::data_dir(),
            exe: std::env::current_exe().unwrap_or_default(),
            smooth: smooth_folder(),
        }
    }

    fn before_file(&self) -> PathBuf {
        self.data.join("claude-line.json")
    }

    /// Claude Code's settings as they were, beside them. One made when the program
    /// still had its older name is the truer one, and goes with the line it is for.
    fn backup(&self) -> PathBuf {
        let older = self.settings.with_extension("json.before-pixelperch");
        if older.exists() { older } else { self.settings.with_extension("json.before-halong") }
    }

    fn read(&self) -> Result<Settings, Trouble> {
        let bytes = match std::fs::read(&self.settings) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings { bytes: None, map: Map::new() }),
            Err(_) => return Err(Trouble::Unreadable),
        };
        let map = parse(&bytes).ok_or(Trouble::Unreadable)?;
        Ok(Settings { bytes: Some(bytes), map })
    }

    /// Writes them, unless they are others by now. A link to them stays one.
    fn write(&self, was: &Settings, new: &[u8]) -> Result<(), Trouble> {
        if std::fs::read(&self.settings).ok() != was.bytes {
            return Err(Trouble::Unsaved);
        }
        let to = std::fs::canonicalize(&self.settings).unwrap_or_else(|_| self.settings.clone());
        kept::write_plain(&to, new).map_err(|_| Trouble::Unsaved)
    }

    fn standing(&self) -> Standing {
        if !self.settings.parent().is_some_and(Path::is_dir) {
            return Standing::NoClaude;
        }
        let Ok(now) = self.read() else { return Standing::Unreadable };
        let Some(line) = command(&now.map).filter(|l| l.contains(FLAG)) else { return Standing::Free };
        match copy_in(line) {
            None => Standing::Wrapped,
            Some(c) if !c.is_file() => Standing::Lost,
            Some(c) if same_file(c, &self.exe) => Standing::Connected,
            Some(c) if is_smooth(c) => Standing::Smooth,
            Some(_) => Standing::Another,
        }
    }

    /// What there is to put back later, and to run meanwhile.
    fn before(&self, standing: Standing, map: &Map<String, Value>) -> Before {
        let line = map.get("statusLine").cloned();
        match standing {
            Standing::Smooth => {
                let own = self.smooth.as_ref().and_then(|d| std::fs::read_to_string(d.join("claude-line.txt")).ok());
                Before { line, own: own.filter(|o| !o.trim().is_empty() && !o.contains(FLAG)) }
            }
            // The line is one of ours, so what was before it is written down already.
            Standing::Another | Standing::Lost => {
                let of = |data: &Path| kept::try_load::<Before>(&data.join("claude-line.json")).ok().filter(|b| *b != Before::default());
                let theirs = command(map).and_then(copy_in).and_then(Path::parent).map(|d| d.join("data"));
                of(&self.data).or_else(|| of(&theirs?)).or_else(|| self.copied()).unwrap_or_default()
            }
            _ => Before { own: line.as_ref().and_then(command_of).filter(|c| !c.trim().is_empty()).map(String::from), line },
        }
    }

    fn connect(&self) -> Result<(), Trouble> {
        let standing = self.standing();
        match standing {
            Standing::NotHere => return Err(Trouble::NotHere),
            Standing::NoClaude => return Err(Trouble::NoClaude),
            Standing::Unreadable => return Err(Trouble::Unreadable),
            Standing::Connected | Standing::Wrapped => return Ok(()),
            Standing::Free | Standing::Smooth | Standing::Another | Standing::Lost => {}
        }
        let mut now = self.read()?;
        // First everything that is needed to put it back.
        let unsaved = |_| Trouble::Unsaved;
        kept::save(&self.before_file(), &self.before(standing, &now.map)).map_err(unsaved)?;
        // One made by another copy of ours is the older, truer one.
        let keep = matches!(standing, Standing::Another | Standing::Lost) && self.backup().exists();
        match &now.bytes {
            Some(bytes) if !keep => kept::write_plain(&self.backup(), bytes).map_err(unsaved)?,
            Some(_) => {}
            None => drop(std::fs::remove_file(self.backup())),
        }
        // The rest of the line, such as its padding, stays.
        let mut line = now.map.get("statusLine").and_then(Value::as_object).cloned().unwrap_or_default();
        line.insert("type".into(), "command".into());
        line.insert("command".into(), format!("{} {FLAG}", for_shells(&self.exe)).into());
        now.map.insert("statusLine".into(), line.into());
        let text = pretty(&now.map).ok_or(Trouble::Unsaved)?;
        self.write(&now, &text)
    }

    /// What stood there before us. The note can be gone (somebody emptied the
    /// data folder) or damaged: that doesn't mean there was nothing, and the copy
    /// beside the settings still has it. Without a word of either, nobody knows.
    fn noted(&self) -> Result<Before, Trouble> {
        let note = self.before_file();
        if note.exists()
            && let Ok(b) = kept::try_load(&note)
        {
            return Ok(b);
        }
        log::debug("Claude Code's line from before is looked for in the copy of its settings");
        self.copied().ok_or(Trouble::Forgotten)
    }

    /// The same from the copy beside Claude Code's settings.
    fn copied(&self) -> Option<Before> {
        let copy = parse(&std::fs::read(self.backup()).ok()?)?;
        let smooths = command(&copy).and_then(copy_in).is_some_and(is_smooth);
        Some(self.before(if smooths { Standing::Smooth } else { Standing::Free }, &copy))
    }

    /// Puts back what was there before, if the line runs this very program.
    fn disconnect(&self) -> Result<(), Trouble> {
        let now = self.read()?;
        let ours = command(&now.map).and_then(copy_in).is_some_and(|c| same_file(c, &self.exe));
        if ours {
            let before = self.noted()?;
            let map = put_back(now.map.clone(), &before, |copy| copy.is_file());
            let first = std::fs::read(self.backup()).ok();
            match first.filter(|b| parse(b).as_ref() == Some(&map)) {
                // Nothing else has changed since: down to the last space.
                Some(first) => self.write(&now, &first)?,
                None if map.is_empty() && !self.backup().exists() => std::fs::remove_file(&self.settings).map_err(|_| Trouble::Unsaved)?,
                None => self.write(&now, &pretty(&map).ok_or(Trouble::Unsaved)?)?,
            }
            // Both were only there to put it back.
            let _ = std::fs::remove_file(self.backup());
            let _ = std::fs::remove_file(self.before_file());
        }
        let _ = std::fs::remove_file(told_in(&self.data));
        Ok(())
    }
}

/// `None`: not a JSON object. An empty file is one without anything in it.
fn parse(bytes: &[u8]) -> Option<Map<String, Value>> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Some(Map::new());
    }
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    }
}

/// As Claude Code writes them itself.
fn pretty(map: &Map<String, Value>) -> Option<Vec<u8>> {
    let mut out = serde_json::to_vec_pretty(map).ok()?;
    out.push(b'\n');
    Some(out)
}

/// The settings `map` without our line, and with what was there `before`.
/// `there`: whether a copy of the program can still be started.
fn put_back(mut map: Map<String, Value>, before: &Before, there: impl Fn(&Path) -> bool) -> Map<String, Value> {
    let gone = |line: &Value| command_of(line).filter(|c| c.contains(FLAG)).and_then(copy_in).is_some_and(|c| !there(c));
    let line = match &before.line {
        // Smooth was removed meanwhile: what it had put aside in its turn.
        Some(l) if gone(l) => before.own.as_ref().map(|own| serde_json::json!({ "type": "command", "command": own })),
        other => other.clone(),
    };
    let Some(line) = line else {
        map.shift_remove("statusLine");
        return map;
    };
    if let (Some(old), Some(now)) = (line.as_object(), map.get_mut("statusLine").and_then(Value::as_object_mut)) {
        // What was changed around the command meanwhile stays changed.
        for k in ["type", "command"] {
            match old.get(k) {
                Some(v) => now.insert(k.into(), v.clone()),
                None => now.shift_remove(k),
            };
        }
        return map;
    }
    map.insert("statusLine".into(), line);
    map
}

/// Whether this copy may be connected at all.
fn offered() -> bool {
    !crate::trial::on() && !crate::store::STORE
}

pub fn standing() -> Standing {
    if offered() { Files::here().standing() } else { Standing::NotHere }
}

/// Only when somebody asks for it.
pub fn connect() -> Result<(), Trouble> {
    if offered() { Files::here().connect() } else { Err(Trouble::NotHere) }
}

pub fn disconnect() -> Result<(), Trouble> {
    if offered() { Files::here().disconnect() } else { Err(Trouble::NotHere) }
}

/// Takes what we wrote into Claude Code's settings out again, when the program
/// in the folder `dir` is about to be removed. Before its files are deleted.
pub fn undo(dir: &Path) {
    // Not `here`: whoever removes it runs from the folder for temporary files.
    let files = Files { settings: claude_settings(), data: dir.join("data"), exe: dir.join(crate::setup::install::EXE), smooth: None };
    if files.disconnect().is_err() {
        log::debug("Claude Code's status line couldn't be put back");
    }
}

/// The status line itself: writes the limits down, then prints what the user's
/// own line prints, or a short one of ours.
pub fn run() {
    let mut said = String::new();
    let _ = std::io::stdin().take(MOST_SAID).read_to_string(&mut said);
    let files = Files::here();
    let plan = usage::claude(&said, 0);
    if let Some(p) = &plan {
        note(&told_in(&files.data), p);
    }
    let own = kept::try_load::<Before>(&files.before_file()).unwrap_or_default().own;
    if own.is_some_and(|line| run_own(&line, &said)) {
        return;
    }
    let model = serde_json::from_str::<Value>(&said).ok().and_then(|v| Some(v.pointer("/model/display_name")?.as_str()?.to_string()));
    let ai = std::fs::read_to_string(crate::config::config_path()).ok().and_then(|t| crate::config::parse(&t).ok()).map(|c| c.limits).unwrap_or_default();
    // Not println!, which ends in a panic when nobody listens any more.
    let _ = writeln!(std::io::stdout(), "{}", short_line(model.as_deref(), plan.as_ref(), &ai));
}

/// "Opus · 5h 58% left · 7d 72% left"
fn short_line(model: Option<&str>, plan: Option<&Plan>, ai: &Ai) -> String {
    let left = if ai.count == Count::Left { " left" } else { "" };
    let mut out = model.unwrap_or("Claude").to_string();
    for w in plan.iter().flat_map(|p| &p.windows) {
        let share = (ai.shown(w.used / 100.0).clamp(0.0, 1.0) * 100.0).round();
        out += &format!(" · {} {share}%{left}", if w.length < 86_400 { "5h" } else { "7d" });
    }
    out
}

/// Writes down what Claude Code said: percentages and times, and nothing else
/// of it. Several of them can run at once, and one that has been waiting still
/// says what it knew then.
fn note(file: &Path, new: &Plan) {
    let old = std::fs::read_to_string(file).ok().and_then(|t| usage::claude(&t, 0));
    let plan = old.as_ref().map_or_else(|| new.clone(), |old| not_less(old, new));
    let fresh = || std::fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|d| d < AGAIN);
    if old.as_ref() == Some(&plan) && fresh() {
        return;
    }
    let mut limits = Map::new();
    for w in &plan.windows {
        let name = if w.length < 86_400 { "five_hour" } else { "seven_day" };
        limits.insert(name.into(), serde_json::json!({ "used_percentage": w.used, "resets_at": w.resets_at }));
    }
    let text = serde_json::json!({ "rate_limits": limits }).to_string();
    let _ = kept::write_plain(file, text.as_bytes());
}

/// `new`, but until a limit starts over it is never used less than before.
fn not_less(old: &Plan, new: &Plan) -> Plan {
    let mut plan = new.clone();
    for w in &mut plan.windows {
        let same = old.windows.iter().find(|o| o.length == w.length && o.resets_at == w.resets_at);
        w.used = same.map_or(w.used, |o| o.used.max(w.used));
    }
    plan
}

/// Runs the user's own line as Claude Code would have; false if it couldn't be started.
fn run_own(line: &str, said: &str) -> bool {
    let set = |v| std::env::var_os(v).is_some();
    let bash = if set("MSYSTEM") || set("SHELL") { git_bash() } else { None };
    let args = if bash.is_some() { &["-c"][..] } else { &["-NoProfile", "-Command"][..] };
    let mut c = Command::new(bash.unwrap_or_else(|| "powershell.exe".into()));
    c.args(args).arg(line).stdin(Stdio::piped()).creation_flags(CREATE_NO_WINDOW.0);
    let Ok(mut child) = c.spawn() else { return false };
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(said.as_bytes());
    }
    let _ = child.wait();
    true
}

/// Windows would look in its own folder first, and find the `bash` of its
/// Linux there.
fn git_bash() -> Option<PathBuf> {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    let told = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from);
    let path = std::env::var_os("PATH")?;
    let found = std::env::split_paths(&path).filter(|d| {
        let d = d.to_string_lossy().to_lowercase();
        !d.starts_with(&windows) && !d.contains("windowsapps")
    });
    told.into_iter().chain(found.map(|d| d.join("bash.exe"))).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_codes_own_start_counts() {
        let a = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(asked(&a(&["x.exe", FLAG])));
        assert!(!asked(&a(&["x.exe"])) && !asked(&a(&["x.exe", "--settings"])));
        assert!(!asked(&a(&[FLAG])), "the program's own name");
    }

    #[test]
    fn knows_which_copy_a_status_line_runs() {
        assert_eq!(copy_in("C:/Apps/smooth.exe --claude-statusline"), Some(Path::new("C:/Apps/smooth.exe")));
        assert_eq!(copy_in("\"C:/My Apps/halong.exe\" --claude-statusline"), Some(Path::new("C:/My Apps/halong.exe")));
        for own in [
            "bash -c 'C:/Apps/smooth.exe --claude-statusline | head -1'",
            "& \"C:/Apps/smooth.exe\" --claude-statusline",
            "C:/wrap.exe C:/Apps/smooth.exe --claude-statusline",
            "~/smooth.exe --claude-statusline",
            "ccusage statusline",
        ] {
            assert_eq!(copy_in(own), None, "{own}");
        }
    }

    /// Made-up folders of Claude Code, of this program and of Smooth.
    struct Pc(PathBuf);

    impl Pc {
        fn new(name: &str) -> Pc {
            let dir = std::env::temp_dir().join(format!("np-claude-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for d in ["claude", "here\\data", "Smooth", "old\\data"] {
                std::fs::create_dir_all(dir.join(d)).unwrap();
            }
            for exe in ["here\\halong.exe", "Smooth\\smooth.exe", "old\\halong.exe"] {
                std::fs::write(dir.join(exe), "x").unwrap();
            }
            Pc(dir)
        }

        fn files(&self) -> Files {
            Files { settings: self.0.join("claude\\settings.json"), data: self.0.join("here\\data"), exe: self.0.join("here\\halong.exe"), smooth: Some(self.0.join("Smooth")) }
        }

        fn write(&self, text: &str) {
            std::fs::write(self.files().settings, text).unwrap();
        }

        fn text(&self) -> String {
            std::fs::read_to_string(self.files().settings).unwrap()
        }

        fn line(&self, exe: &str) -> String {
            format!("{} {FLAG}", for_shells(&self.0.join(exe)))
        }

        /// What is left in Claude Code's folder and in ours.
        fn left(&self) -> usize {
            ["claude", "here\\data"].iter().map(|d| std::fs::read_dir(self.0.join(d)).unwrap().count()).sum()
        }
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// With an order, spaces and an ending of its own.
    const OWN: &str = "{ \"zeta\": 1,\r\n   \"statusLine\": {\"type\":\"command\",\"padding\":2,\"command\":\"ccusage statusline\"},\r\n\"alpha\": [1.50, \"é\"] }";

    #[test]
    fn connecting_and_going_back_leaves_every_byte_as_it_was() {
        let pc = Pc::new("bytes");
        for text in [OWN, "{}", "{\"model\":\"opus\"}\n", "\u{feff}{\"a\":1}", " \n"] {
            pc.write(text);
            let f = pc.files();
            assert_eq!(f.standing(), Standing::Free);
            f.connect().unwrap();
            assert_eq!(f.standing(), Standing::Connected);
            let now = f.read().unwrap().map;
            assert_eq!(command(&now), Some(pc.line("here\\halong.exe").as_str()));
            assert_eq!(std::fs::read_to_string(f.backup()).unwrap(), text, "the copy beside it");
            assert_eq!(f.connect(), Ok(()), "a second click changes nothing");
            f.disconnect().unwrap();
            assert_eq!((pc.text().as_str(), pc.left()), (text, 1), "{text:?}");
        }
    }

    #[test]
    fn the_users_own_line_goes_on_and_the_rest_of_the_file_keeps_its_order() {
        let pc = Pc::new("own");
        pc.write(OWN);
        let f = pc.files();
        f.connect().unwrap();
        let now = f.read().unwrap().map;
        assert_eq!(now.keys().collect::<Vec<_>>(), ["zeta", "statusLine", "alpha"]);
        assert_eq!(now["statusLine"]["padding"], 2);
        let before: Before = kept::load(&f.before_file());
        assert_eq!(before.own.as_deref(), Some("ccusage statusline"));
        // Claude Code writes something into it meanwhile.
        let mut later = now;
        later.insert("model".into(), "opus".into());
        std::fs::write(&f.settings, pretty(&later).unwrap()).unwrap();
        f.disconnect().unwrap();
        let back = f.read().unwrap().map;
        assert_eq!((command(&back), &back["model"]), (Some("ccusage statusline"), &Value::from("opus")));
        assert_eq!(back["statusLine"], serde_json::json!({"type": "command", "padding": 2, "command": "ccusage statusline"}));
    }

    #[test]
    fn without_our_note_the_line_comes_from_the_copy() {
        let pc = Pc::new("note");
        let f = pc.files();
        for damaged in [false, true] {
            pc.write(OWN);
            f.connect().unwrap();
            if damaged { std::fs::write(f.before_file(), "{\"line\":").unwrap() } else { std::fs::remove_file(f.before_file()).unwrap() }
            // Something else has changed too, so the copy isn't simply put back.
            let mut later = f.read().unwrap().map;
            later.insert("model".into(), "opus".into());
            std::fs::write(&f.settings, pretty(&later).unwrap()).unwrap();
            f.disconnect().unwrap();
            let back = f.read().unwrap().map;
            assert_eq!((command(&back), &back["model"]), (Some("ccusage statusline"), &Value::from("opus")));
            assert_eq!(pc.left(), 1, "both notes were for this, and go");
        }
        // The program was moved as well, and is connected again before that.
        pc.write(OWN);
        f.connect().unwrap();
        std::fs::remove_file(f.before_file()).unwrap();
        pc.write(&pc.text().replace("here", "gone"));
        assert_eq!(f.standing(), Standing::Lost);
        f.connect().unwrap();
        f.disconnect().unwrap();
        assert_eq!(pc.text(), OWN);
        // Neither is there: nothing is changed, and it is said.
        pc.write(OWN);
        f.connect().unwrap();
        std::fs::remove_file(f.before_file()).unwrap();
        std::fs::write(f.backup(), "{ \"a\"").unwrap();
        let text = pc.text();
        assert_eq!(f.disconnect(), Err(Trouble::Forgotten));
        assert_eq!((pc.text(), f.backup().exists()), (text, true));
    }

    #[test]
    fn without_a_settings_file_there_is_none_afterwards() {
        let pc = Pc::new("none");
        let f = pc.files();
        f.connect().unwrap();
        assert_eq!(f.standing(), Standing::Connected);
        f.disconnect().unwrap();
        assert_eq!(pc.left(), 0);
    }

    #[test]
    fn a_file_that_isnt_understood_is_never_touched() {
        let pc = Pc::new("broken");
        for text in ["{ \"a\": 1, // a comment\n }", "[1]", "{\"a\":", "\"x\""] {
            pc.write(text);
            let f = pc.files();
            assert_eq!((f.standing(), f.connect(), f.disconnect()), (Standing::Unreadable, Err(Trouble::Unreadable), Err(Trouble::Unreadable)));
            assert_eq!((pc.text().as_str(), pc.left()), (text, 1));
        }
        let nobody = Files { settings: pc.0.join("not\\there.json"), ..pc.files() };
        assert_eq!((nobody.standing(), nobody.connect()), (Standing::NoClaude, Err(Trouble::NoClaude)));
    }

    fn settings_with(line: &str) -> String {
        serde_json::json!({ "statusLine": { "type": "command", "command": line } }).to_string()
    }

    #[test]
    fn a_line_of_smooth_is_known_and_given_back() {
        let pc = Pc::new("smooth");
        let theirs = settings_with(&pc.line("Smooth\\smooth.exe"));
        pc.write(&theirs);
        std::fs::write(pc.0.join("Smooth\\claude-line.txt"), "ccusage statusline").unwrap();
        let f = pc.files();
        assert_eq!(f.standing(), Standing::Smooth);
        f.disconnect().unwrap();
        assert_eq!(pc.text(), theirs, "it isn't ours to take away");
        f.connect().unwrap();
        assert_eq!(f.standing(), Standing::Connected);
        let before: Before = kept::load(&f.before_file());
        assert_eq!(before.own.as_deref(), Some("ccusage statusline"), "what Smooth ran behind its own");
        f.disconnect().unwrap();
        assert_eq!(pc.text(), theirs);
    }

    #[test]
    fn smooth_gone_meanwhile_the_users_own_line_comes_back() {
        let pc = Pc::new("gone");
        pc.write(&settings_with(&pc.line("Smooth\\smooth.exe")));
        std::fs::write(pc.0.join("Smooth\\claude-line.txt"), "ccusage statusline").unwrap();
        let f = pc.files();
        f.connect().unwrap();
        std::fs::remove_dir_all(pc.0.join("Smooth")).unwrap();
        f.disconnect().unwrap();
        assert_eq!(command(&f.read().unwrap().map), Some("ccusage statusline"));
        // The same without one: nothing is left of either.
        std::fs::create_dir_all(pc.0.join("Smooth")).unwrap();
        std::fs::write(pc.0.join("Smooth\\smooth.exe"), "x").unwrap();
        pc.write(&settings_with(&pc.line("Smooth\\smooth.exe")));
        f.connect().unwrap();
        std::fs::remove_dir_all(pc.0.join("Smooth")).unwrap();
        f.disconnect().unwrap();
        assert!(f.read().unwrap().map.is_empty());
    }

    #[test]
    fn another_copy_hands_over_what_was_there_before_it() {
        let pc = Pc::new("moved");
        pc.write(OWN);
        let old = Files { data: pc.0.join("old\\data"), exe: pc.0.join("old\\halong.exe"), ..pc.files() };
        old.connect().unwrap();
        let f = pc.files();
        assert_eq!(f.standing(), Standing::Another);
        f.disconnect().unwrap();
        assert_eq!(old.standing(), Standing::Connected, "only the copy it runs takes it away");
        std::fs::remove_file(&old.exe).unwrap();
        assert_eq!(f.standing(), Standing::Lost);
        f.connect().unwrap();
        f.disconnect().unwrap();
        assert_eq!(pc.text(), OWN);
    }

    /// The program was called pixelperch.exe once, and that copy may be gone, with
    /// all it had written down but this.
    #[test]
    fn a_line_from_before_the_new_name_is_taken_over_and_put_back() {
        let pc = Pc::new("renamed");
        let f = pc.files();
        let older = f.settings.with_extension("json.before-pixelperch");
        std::fs::write(&older, OWN).unwrap();
        pc.write(&settings_with(&pc.line("gone\\pixelperch.exe")));
        assert_eq!(f.standing(), Standing::Lost);
        f.connect().unwrap();
        assert_eq!((command(&f.read().unwrap().map), std::fs::read_to_string(&older).unwrap().as_str()), (Some(pc.line("here\\halong.exe").as_str()), OWN));
        f.disconnect().unwrap();
        assert_eq!((command(&f.read().unwrap().map), pc.left()), (Some("ccusage statusline"), 1), "nothing of either name is left");
    }

    #[test]
    fn a_line_somebody_built_around_ours_stays() {
        let pc = Pc::new("wrapped");
        let text = settings_with(&format!("bash -c '{} | head -1'", pc.line("here\\halong.exe")));
        pc.write(&text);
        let f = pc.files();
        assert_eq!((f.standing(), f.connect(), f.disconnect()), (Standing::Wrapped, Ok(()), Ok(())));
        assert_eq!((pc.text(), pc.left()), (text, 1));
    }

    #[test]
    fn settings_written_by_somebody_else_just_now_win() {
        let pc = Pc::new("race");
        pc.write("{\"a\":1}");
        let f = pc.files();
        let read = f.read().unwrap();
        pc.write("{\"a\":2}");
        assert_eq!(f.write(&read, b"{}"), Err(Trouble::Unsaved));
        assert_eq!(pc.text(), "{\"a\":2}");
    }

    #[test]
    fn a_path_with_spaces_works_in_every_shell() {
        let pc = Pc::new("a b");
        let line = for_shells(&pc.0.join("here\\halong.exe"));
        assert!(!line.contains('\\') && (!line.contains(' ') || line.starts_with('"')), "{}", line.len());
        assert!(same_file(copy_in(&format!("{line} {FLAG}")).unwrap(), &pc.files().exe));
    }

    /// Made up, in the shape Claude Code uses.
    const SAID: &str = r#"{"session_id":"SECRET","cwd":"C:\\SECRET","model":{"display_name":"Opus"},"rate_limits":{"five_hour":{"used_percentage":42.4,"resets_at":2000},"seven_day":{"used_percentage":28,"resets_at":9000}}}"#;

    #[test]
    fn only_percentages_and_times_are_written_down() {
        let pc = Pc::new("note");
        let file = told_in(&pc.files().data);
        note(&file, &usage::claude(SAID, 0).unwrap());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("SECRET") && !text.contains("Opus"), "{text}");
        assert_eq!(usage::claude(&text, 7).unwrap().windows, usage::claude(SAID, 7).unwrap().windows);
    }

    #[test]
    fn a_session_that_knows_less_doesnt_turn_the_numbers_back() {
        let at = |used: f32, resets: i64| usage::claude(&format!(r#"{{"rate_limits":{{"five_hour":{{"used_percentage":{used},"resets_at":{resets}}}}}}}"#), 0).unwrap();
        assert_eq!(not_less(&at(50.0, 2000), &at(40.0, 2000)).windows[0].used, 50.0);
        assert_eq!(not_less(&at(50.0, 2000), &at(60.0, 2000)).windows[0].used, 60.0);
        assert_eq!(not_less(&at(50.0, 2000), &at(3.0, 20_000)).windows[0].used, 3.0, "it has started over");
    }

    #[test]
    fn the_line_of_our_own_is_short() {
        let plan = usage::claude(SAID, 0);
        assert_eq!(short_line(Some("Opus"), plan.as_ref(), &Ai::default()), "Opus · 5h 58% left · 7d 72% left");
        assert_eq!(short_line(None, plan.as_ref(), &Ai { count: Count::Used, ..Ai::default() }), "Claude · 5h 42% · 7d 28%");
        assert_eq!(short_line(None, None, &Ai::default()), "Claude");
    }
}
