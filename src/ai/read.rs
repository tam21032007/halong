//! Reads how much of the AI plans is used up from what their tools leave on
//! this PC: Codex in its sessions, the Claude app in its history, Claude Code
//! through its status line, T3 Code in what it keeps of each provider, and
//! JSON files of the user's own.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! The files are only read, and whoever writes them can go on meanwhile. Of
//! what is in them, only names, percentages and times are kept, and nothing is
//! logged. One that is as it was isn't opened again.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use smooth_core::config::Ai;
use smooth_core::usage::{self, Plan};

/// Codex repeats the limits all the time, so the end of a session is enough.
const TAIL: u64 = 512 << 10;
/// The other files are small; one larger than this is something else.
const WHOLE: u64 = 8 << 20;
/// The sessions looked at, newest first, and those whose time is asked for.
const SESSIONS: usize = 5;
const LISTED: usize = 200;
const DAY: i64 = 86_400;

/// Where the tools leave their files.
#[derive(Clone, Debug, Default)]
pub struct Places {
    codex: Option<PathBuf>,
    /// A folder with one for each edition of the Claude app.
    claude_editions: Option<PathBuf>,
    claude_app: Option<PathBuf>,
    /// What Claude Code told its status line, here and in Smooth.
    claude_lines: Vec<PathBuf>,
    t3: Option<PathBuf>,
}

/// The folder in the variable `name`, when it is set.
fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

impl Places {
    pub fn of_this_pc() -> Places {
        let home = |own: &str, usual: &str| var(own).or_else(|| Some(var("USERPROFILE")?.join(usual)));
        Places {
            codex: home("CODEX_HOME", ".codex"),
            claude_editions: var("LOCALAPPDATA").map(|d| d.join("Claude-Data")),
            claude_app: var("APPDATA").map(|d| d.join("Claude")),
            // A line that Smooth connected goes on telling Smooth.
            claude_lines: [Some(super::claude_line::told_file()), super::claude_line::smooth_folder().map(|d| d.join("claude.json"))].into_iter().flatten().collect(),
            t3: home("T3CODE_HOME", ".t3"),
        }
    }
}

/// What the search came upon, for Settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// A change to Codex' sign-in can mean another account.
    pub codex_since: Option<i64>,
    /// Accounts T3 Code knows; `None` when it is not on this PC.
    pub t3: Option<usize>,
    /// Accounts in each file of the user's own.
    pub own: BTreeMap<String, usize>,
}

/// When a file was written and how long it is.
type Stamp = (SystemTime, u64);

/// Asked of the file itself: what its folder says lags behind while somebody
/// has it open for writing.
fn stamp(file: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(file).ok().filter(|m| m.is_file())?;
    Some((m.modified().ok()?, m.len()))
}

fn secs(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// How much of a file is read.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Its last `TAIL` bytes.
    End,
    /// All of it, or nothing if it is longer than `WHOLE`.
    All,
}

/// Rust opens files so that others may read, write and delete them meanwhile.
fn text_of(file: &Path, part: Part, len: u64) -> Option<String> {
    if part == Part::All && len > WHOLE {
        return None;
    }
    let mut f = std::fs::File::open(file).ok()?;
    if part == Part::End {
        f.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    }
    let mut bytes = Vec::new();
    // It may have grown since; never without end.
    f.take(if part == Part::End { 2 * TAIL } else { WHOLE }).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

struct Kept {
    stamp: Stamp,
    plans: Vec<Plan>,
    /// The last round it was asked for in.
    round: u64,
}

pub struct Reader {
    places: Places,
    kept: HashMap<PathBuf, Kept>,
    codex_since: Option<i64>,
    round: u64,
    /// How often a file was opened.
    #[cfg(test)]
    opened: usize,
}

impl Reader {
    pub fn new(places: Places) -> Reader {
        Reader {
            places,
            kept: HashMap::new(),
            codex_since: None,
            round: 0,
            #[cfg(test)]
            opened: 0,
        }
    }

    /// What `parse` makes of `file`, given its text and when it was written.
    /// It is asked again only once the file is another.
    fn plans_of(&mut self, file: &Path, part: Part, parse: impl FnOnce(&str, i64) -> Vec<Plan>) -> Vec<Plan> {
        let Some(now) = stamp(file) else { return Vec::new() };
        let round = self.round;
        if let Some(k) = self.kept.get_mut(file).filter(|k| k.stamp == now) {
            k.round = round;
            return k.plans.clone();
        }
        #[cfg(test)]
        {
            self.opened += 1;
        }
        let Some(text) = text_of(file, part, now.1) else {
            // Held by somebody just now: what was known still counts.
            return self.kept.get_mut(file).map_or_else(Vec::new, |k| {
                k.round = round;
                k.plans.clone()
            });
        };
        let plans = parse(text.trim_start_matches('\u{feff}'), secs(now.0));
        self.kept.insert(file.into(), Kept { stamp: now, plans: plans.clone(), round });
        plans
    }

    /// The plans found on this PC, one after the other as they were read, and
    /// what else is worth knowing.
    pub fn read(&mut self, cfg: &Ai, now: i64) -> (Vec<Plan>, Found) {
        self.round += 1;
        let mut found = Found::default();
        let mut all = Vec::new();
        if cfg.claude {
            for f in self.places.claude_lines.clone() {
                all.extend(self.plans_of(&f, Part::All, |t, at| usage::claude(t, at).into_iter().collect()));
            }
            if let Some(f) = self.claude_app_file() {
                // At time 0 nothing is over yet: what is, changes without the file.
                let plans = self.plans_of(&f, Part::All, |t, _| usage::claude_app(t, 0).into_iter().collect());
                all.extend(plans.into_iter().map(|p| over_by(p, now)));
            }
        }
        if let Some(home) = self.places.codex.clone().filter(|_| cfg.codex) {
            found.codex_since = stamp(&home.join("auth.json")).map(|s| secs(s.0));
            all.extend(self.codex(&home.join("sessions"), found.codex_since));
        }
        if let Some(files) = self.places.t3.as_ref().and_then(|d| json_in(&d.join("caches"))) {
            let mut t3 = Vec::new();
            if cfg.t3 {
                for f in files {
                    t3.extend(self.plans_of(&f, Part::All, |t, _| usage::t3(t).into_iter().collect()));
                }
            }
            // It reads all accounts together, so one that stayed behind was removed there.
            let newest = t3.iter().map(|p| p.seen).max().unwrap_or(0);
            t3.retain(|p| p.seen > newest - DAY);
            found.t3 = Some(t3.len());
            all.extend(t3);
        }
        // Addresses are `ai::own`'s: never fetched as they stand in config.toml.
        for s in cfg.sources.iter().filter(|s| !super::own::is_address(s)) {
            let own = self.plans_of(Path::new(s), Part::All, |t, at| usage::own(t, s, at));
            found.own.insert(s.clone(), own.len());
            all.extend(own);
        }
        let round = self.round;
        self.kept.retain(|_, k| k.round == round);
        (all, found)
    }

    /// In the folder of the Claude app; there is one for each edition of it.
    fn claude_app_file(&self) -> Option<PathBuf> {
        let editions = self.places.claude_editions.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).map(|e| e.path());
        let files = editions.chain(self.places.claude_app.clone()).map(|d| d.join("plan-usage-history.json"));
        files.filter_map(|f| Some((stamp(&f)?.0, f))).max_by_key(|(at, _)| *at).map(|(_, f)| f)
    }

    fn codex(&mut self, sessions: &Path, since: Option<i64>) -> Option<Plan> {
        if self.codex_since != since {
            // A reading without a time of its own is dated by the sign-in.
            self.codex_since = since;
            self.kept.retain(|f, _| !f.starts_with(sessions));
        }
        // Year, month, day: the newest folders are the last ones by name.
        let days = newest_in(sessions).into_iter().take(2).flat_map(|y| newest_in(&y).into_iter().take(2)).flat_map(|m| newest_in(&m).into_iter().take(4));
        let files = days.take(6).flat_map(|d| newest_in(&d)).take(LISTED);
        let mut files: Vec<(i64, PathBuf)> = files.filter_map(|f| Some((secs(stamp(&f)?.0), f))).collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        files.truncate(SESSIONS);
        usage::newest_codex(&files, since, |f, seen| self.plans_of(f, Part::End, |t, _| usage::codex(t, seen).into_iter().collect()).pop())
    }
}

/// What is in `dir`, the last by name first.
fn newest_in(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all.reverse();
    all
}

fn json_in(dir: &Path) -> Option<Vec<PathBuf>> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    all.sort();
    Some(all)
}

/// The Claude app doesn't say when a limit starts over, so it counts as over
/// once all of its time has gone by since.
fn over_by(mut p: Plan, now: i64) -> Plan {
    for w in p.windows.iter_mut().filter(|w| now - p.seen >= w.length) {
        w.used = 0.0;
    }
    p
}

/// The accounts as they are shown: each once, with the newest numbers; Claude
/// and Codex first, those of one service together.
pub fn in_order(all: Vec<Plan>) -> Vec<Plan> {
    let mut all = usage::merge(all);
    let makers: Vec<String> = all.iter().map(|p| p.maker.clone()).collect();
    all.sort_by_key(|p| match p.id.as_str() {
        "claude" => 0,
        "codex" => 1,
        _ => 2 + makers.iter().position(|m| *m == p.maker).unwrap_or(0),
    });
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A made-up home folder, gone again afterwards.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Home {
            let dir = std::env::temp_dir().join(format!("np-limits-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Home(dir)
        }

        /// Writes a file dated `at` Unix seconds.
        fn put(&self, file: &str, text: &str, at: u64) -> PathBuf {
            let path = self.0.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            f.set_modified(UNIX_EPOCH + Duration::from_secs(at)).unwrap();
            path
        }

        fn reader(&self) -> Reader {
            Reader::new(Places {
                codex: Some(self.0.join("codex")),
                claude_editions: Some(self.0.join("Claude-Data")),
                claude_app: Some(self.0.join("Claude")),
                claude_lines: vec![self.0.join("claude.json"), self.0.join("smooth.json")],
                t3: Some(self.0.join("t3")),
            })
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const NOW: i64 = 1_800_000_000;

    fn codex_line(used: u32, at: i64) -> String {
        format!("{{\"timestamp\":{at},\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"rate_limits\":{{\"primary\":{{\"used_percent\":{used},\"window_minutes\":300,\"resets_at\":{}}}}}}}}}\n", at + 9000)
    }

    fn app_history(fh: u32, at: i64) -> String {
        format!(r#"{{"version":2,"samples":[{{"t":{},"org":"made-up","u":{{"fh":{fh},"sd":28}}}}]}}"#, at * 1000)
    }

    #[test]
    fn a_pc_without_any_of_them_gives_nothing() {
        let home = Home::new("none");
        let (plans, found) = home.reader().read(&Ai::default(), NOW);
        assert!(plans.is_empty());
        assert_eq!(found, Found::default());
        assert!(Reader::new(Places::default()).read(&Ai::default(), NOW).0.is_empty());
    }

    #[test]
    fn each_source_is_read_and_can_be_switched_off() {
        let home = Home::new("all");
        home.put(r"codex\sessions\2027\01\15\rollout-a.jsonl", &codex_line(46, NOW - 60), NOW as u64 - 50);
        home.put(r"Claude-Data\one\plan-usage-history.json", &app_history(12, NOW - 100), NOW as u64 - 90);
        home.put(r"t3\caches\cursor.json", r#"{"driver":"cursor","instanceId":"c","usageLimits":{"checkedAt":1800000000,"windows":[{"usedPercent":3}]}}"#, NOW as u64);
        let own = home.put("budget.json", r#"{"name":"Budget","windows":[{"used":5,"of":20}]}"#, NOW as u64);
        let mut cfg = Ai { sources: vec![own.display().to_string(), "https://example.com/x.json".into()], ..Ai::default() };
        let ids = |cfg: &Ai| {
            let (plans, found) = home.reader().read(cfg, NOW);
            (in_order(plans).iter().map(|p| p.name.clone()).collect::<Vec<_>>(), found)
        };
        let (names, found) = ids(&cfg);
        assert_eq!(names, ["Claude", "Codex", "Cursor", "Budget"]);
        assert_eq!((found.t3, found.own.len(), found.own[&cfg.sources[0]]), (Some(1), 1, 1), "an address in the settings is left alone");
        (cfg.claude, cfg.codex, cfg.t3) = (false, false, false);
        cfg.sources.clear();
        assert!(ids(&cfg).0.is_empty());
    }

    #[test]
    fn a_file_is_opened_again_only_when_it_is_another() {
        let home = Home::new("kept");
        let session = r"codex\sessions\2027\01\15\rollout-a.jsonl";
        home.put(session, &codex_line(46, NOW - 60), NOW as u64 - 50);
        home.put(r"Claude\plan-usage-history.json", &app_history(12, NOW - 100), NOW as u64 - 90);
        let mut r = home.reader();
        let used = |r: &mut Reader| r.read(&Ai::default(), NOW).0.iter().map(|p| p.windows[0].used).collect::<Vec<_>>();
        assert_eq!((used(&mut r), r.opened), (vec![12.0, 46.0], 2));
        assert_eq!((used(&mut r), r.opened), (vec![12.0, 46.0], 2), "nothing was written since");
        home.put(session, &(codex_line(46, NOW - 60) + &codex_line(47, NOW - 5)), NOW as u64 - 5);
        assert_eq!((used(&mut r), r.opened), (vec![12.0, 47.0], 3), "only the one that grew");
        std::fs::remove_file(home.0.join(session)).unwrap();
        assert_eq!((used(&mut r), r.kept.len()), (vec![12.0], 1), "and one that is gone is forgotten");
    }

    #[test]
    fn a_file_somebody_is_writing_can_be_read_and_isnt_held() {
        let home = Home::new("shared");
        let path = home.put(r"codex\sessions\2027\01\15\rollout-a.jsonl", &codex_line(46, NOW - 60), NOW as u64);
        let mut writer = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        let mut r = home.reader();
        assert_eq!(r.read(&Ai::default(), NOW).0.len(), 1);
        std::io::Write::write_all(&mut writer, b"more\n").unwrap();
        std::fs::rename(&path, path.with_extension("old")).unwrap();
    }

    #[test]
    fn after_signing_in_to_codex_again_the_old_numbers_dont_count() {
        let home = Home::new("signin");
        home.put(r"codex\sessions\2027\01\15\rollout-a.jsonl", &codex_line(99, NOW - 600), NOW as u64 - 10);
        let mut r = home.reader();
        assert_eq!(r.read(&Ai::default(), NOW).0[0].windows[0].used, 99.0);
        home.put(r"codex\auth.json", "{}", NOW as u64 - 300);
        let (plans, found) = r.read(&Ai::default(), NOW);
        assert!(plans.is_empty());
        assert_eq!(found.codex_since, Some(NOW - 300));
    }

    #[test]
    fn the_claude_apps_limits_run_out_by_themselves() {
        let home = Home::new("over");
        home.put(r"Claude\plan-usage-history.json", &app_history(80, NOW), NOW as u64);
        let mut r = home.reader();
        let mut used = |now: i64| r.read(&Ai::default(), now).0[0].windows.iter().map(|w| w.used).collect::<Vec<_>>();
        assert_eq!((used(NOW + 60), used(NOW + 5 * 3600), used(NOW + 7 * DAY)), (vec![80.0, 28.0], vec![0.0, 28.0], vec![0.0, 0.0]));
        assert_eq!(r.opened, 1);
    }

    #[test]
    fn a_status_line_says_when_the_apps_numbers_start_over() {
        let home = Home::new("line");
        home.put("smooth.json", &format!(r#"{{"rate_limits":{{"five_hour":{{"used_percentage":5,"resets_at":{}}}}}}}"#, NOW + 4000), NOW as u64 - 900);
        home.put(r"Claude\plan-usage-history.json", &app_history(12, NOW - 100), NOW as u64 - 90);
        let plans = in_order(home.reader().read(&Ai::default(), NOW).0);
        assert_eq!((plans.len(), plans[0].windows[0].used, plans[0].windows[0].resets_at), (1, 12.0, NOW + 4000));
    }

    #[test]
    fn something_else_under_the_same_name_is_left_alone() {
        let home = Home::new("other");
        std::fs::create_dir_all(home.0.join("claude.json")).unwrap();
        home.put("smooth.json", "not json", NOW as u64);
        let big = home.put(r"Claude\plan-usage-history.json", "", NOW as u64);
        std::fs::OpenOptions::new().write(true).open(big).unwrap().set_len(WHOLE + 1).unwrap();
        assert!(home.reader().read(&Ai::default(), NOW).0.is_empty());
    }
}
