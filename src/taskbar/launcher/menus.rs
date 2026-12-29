//! What can be done with an app or a file besides opening it: in the menu of a
//! right click, on the card beside the results, and the question before an app is
//! taken off this PC.

use std::time::Instant;

use smooth_core::removal::Remove;
use windows::Win32::Foundation::HWND;

use super::{Launcher, Next, Reply, StartAction, Todo, entry_of, let_come_forward, may_answer, moved, next_for, uninstall};
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::search::panel::{SearchAction, icon_of};
use crate::search::{Found, Target, split_path};
use crate::taskbar::pins::{self, PinTarget};
use crate::ui::hit::Action;
use crate::ui::menu::{Line, Lines, Of};

/// Something that can be done with an app or a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppCmd {
    Open,
    /// Another window of an app that is open.
    NewWindow,
    AsAdmin,
    /// Shows its program in Explorer.
    Location,
    /// Its page in Windows' settings (apps from the Store).
    Settings,
    /// Shows a file in its folder.
    ShowIn,
    CopyPath,
    Pin,
    Unpin,
    ToFront,
    ToDock,
    OffDock,
    /// Not in "Recent" any more; or nothing is.
    Forget,
    ForgetAll,
    Uninstall,
}

impl AppCmd {
    pub fn name(self) -> &'static str {
        match self {
            AppCmd::Open => k!("Open"),
            AppCmd::NewWindow => k!("New window"),
            AppCmd::AsAdmin => k!("Run as administrator"),
            AppCmd::Location => k!("Open file location"),
            AppCmd::Settings => k!("App settings"),
            AppCmd::ShowIn => k!("Show in folder"),
            AppCmd::CopyPath => k!("Copy the path"),
            AppCmd::Pin => k!("Pin to Start"),
            AppCmd::Unpin => k!("Unpin from Start"),
            AppCmd::ToFront => k!("Move to front"),
            AppCmd::ToDock => k!("Pin to taskbar"),
            AppCmd::OffDock => k!("Unpin from taskbar"),
            AppCmd::Forget => k!("Take off this list"),
            AppCmd::ForgetAll => k!("Clear this list"),
            AppCmd::Uninstall => k!("Uninstall"),
        }
    }

    pub fn glyph(self) -> char {
        match self {
            AppCmd::Open => '\u{E8A7}',
            AppCmd::NewWindow => '\u{E710}',
            AppCmd::AsAdmin => '\u{EA18}',
            AppCmd::Location | AppCmd::ShowIn => '\u{E838}',
            AppCmd::Settings => '\u{E713}',
            AppCmd::CopyPath => '\u{E8C8}',
            AppCmd::Pin | AppCmd::ToDock => '\u{E718}',
            AppCmd::Unpin | AppCmd::OffDock => '\u{E77A}',
            AppCmd::ToFront => '\u{E898}',
            AppCmd::Forget => '\u{E711}',
            AppCmd::ForgetAll => '\u{E894}',
            AppCmd::Uninstall => '\u{E74D}',
        }
    }

    /// It takes something away for good.
    pub fn is_bad(self) -> bool {
        self == AppCmd::Uninstall
    }

    /// Lines of one group stand together in a menu.
    fn group(self) -> u8 {
        match self {
            AppCmd::Open | AppCmd::NewWindow | AppCmd::AsAdmin | AppCmd::Location | AppCmd::ShowIn | AppCmd::CopyPath | AppCmd::Settings => 0,
            AppCmd::Pin | AppCmd::Unpin | AppCmd::ToFront | AppCmd::ToDock | AppCmd::OffDock => 1,
            AppCmd::Forget | AppCmd::ForgetAll => 2,
            AppCmd::Uninstall => 3,
        }
    }
}

/// What a menu is about, until it is answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    /// An app or a file, by its entry; `own`: its place in what was opened here.
    Thing { entry: String, name: String, cmds: Vec<AppCmd>, own: Option<usize> },
    /// Whether an app is to go.
    Remove { entry: String, name: String, how: Remove, since: Instant },
}

const YES: u32 = 1;
const NO: u32 = 2;
/// Lines that are only read.
const SAID: u32 = 99;

/// The menu of an app: `pinned` is its place among Start's pins, `placed`
/// whether it is known where it is.
pub fn commands(entry: &str, pinned: Option<usize>, on_dock: bool, placed: bool) -> Vec<AppCmd> {
    let mut out = vec![AppCmd::Open];
    if pins::can_run_as_admin(entry) {
        out.push(AppCmd::AsAdmin);
    }
    if placed {
        out.push(AppCmd::Location);
    }
    if matches!(pins::pin_target(entry), PinTarget::Path(_)) {
        out.push(AppCmd::CopyPath);
    }
    if family_of(entry).is_some() {
        out.push(AppCmd::Settings);
    }
    out.push(if pinned.is_some() { AppCmd::Unpin } else { AppCmd::Pin });
    if pinned.is_some_and(|i| i > 0) {
        out.push(AppCmd::ToFront);
    }
    out.push(if on_dock { AppCmd::OffDock } else { AppCmd::ToDock });
    out.push(AppCmd::Uninstall);
    out
}

/// The menu of a file or folder; Windows' own folders have a name in place of a
/// path. One that is pinned can be taken off, as apps can.
pub fn file_commands(path: &str, pinned: Option<usize>, on_dock: bool) -> Vec<AppCmd> {
    let mut out = vec![AppCmd::Open];
    if path.contains(":\\") {
        out.extend([AppCmd::ShowIn, AppCmd::CopyPath]);
    }
    if pinned.is_some() {
        out.push(AppCmd::Unpin);
    }
    if pinned.is_some_and(|i| i > 0) {
        out.push(AppCmd::ToFront);
    }
    if on_dock {
        out.push(AppCmd::OffDock);
    }
    out
}

/// How many lines the card of such a result has at most: known at once, so that
/// the glass doesn't change its height while one goes through them.
pub fn most_lines(t: &Target) -> usize {
    match t {
        Target::App(id) => {
            let entry = pins::entry_of(id);
            commands(&entry, None, false, true).len()
        }
        Target::File(path) => file_commands(path, None, false).len() - 1,
        Target::Page(_) | Target::Web(_) | Target::Answer(_) | Target::Window(_) | Target::Site { .. } | Target::Do(_) => 0,
    }
}

/// The family of the package an app from the Store is in.
fn family_of(entry: &str) -> Option<String> {
    let PinTarget::App(id) = pins::pin_target(entry) else { return None };
    id.split_once('!').map(|(family, _)| family.to_string())
}

/// `cmds` as the lines of a menu, thin lines between the groups. Its answer is
/// the place in `cmds`, from 1 on.
fn lines(cmds: &[AppCmd]) -> Lines {
    let mut out = Lines::new();
    for (i, c) in cmds.iter().enumerate() {
        if i > 0 && cmds[i - 1].group() != c.group() {
            out.push(None);
        }
        let line = Line::new(i as u32 + 1, c.glyph(), tr(c.name()));
        out.push(Some(if c.is_bad() { line.bad() } else { line }));
    }
    out
}

/// The question whether `title` is to go, which needs an answer.
fn question(title: &str, how: &Remove) -> Lines {
    // Windows asks nothing more; an uninstaller mostly does.
    let then = if matches!(how, Remove::Package(_)) { tr("It goes at once, with everything it has kept") } else { tr("Its own uninstaller opens") };
    vec![
        Some(Line::new(SAID, None, trf("Uninstall {}?", &[&title])).only_if(false)),
        Some(Line::new(SAID, None, then).only_if(false)),
        None,
        Some(Line::new(YES, AppCmd::Uninstall.glyph(), tr("Uninstall")).bad()),
        Some(Line::new(NO, '\u{E711}', tr("Cancel"))),
    ]
}

impl Launcher {
    /// What `a` opens, as an entry of the pins: an app, or a file by its path.
    pub(super) fn entry_behind(&self, a: &Action) -> Option<String> {
        match a {
            Action::Start(StartAction::Pin(e) | StartAction::File(e)) => Some(e.clone()),
            Action::Start(StartAction::App(i)) => self.search.apps().get(*i).map(entry_of),
            Action::Search(SearchAction::Open(i)) => self.search.found().get(*i).and_then(|f| icon_of(&f.target)),
            _ => None,
        }
    }

    /// What can be done with `entry`.
    fn commands_for(&mut self, entry: &str) -> Vec<AppCmd> {
        if !pins::is_program(entry) {
            let place = |list: &[String]| list.iter().position(|p| p.eq_ignore_ascii_case(entry));
            return file_commands(entry, place(&self.pins), place(&self.dock).is_some());
        }
        let pinned = self.pins.iter().position(|p| self.known.same_app(p, entry));
        let on_dock = self.dock.iter().any(|p| self.known.same_app(p, entry));
        let placed = *self.placed.entry(entry.to_string()).or_insert_with(|| pins::place_of(entry).is_some());
        commands(entry, pinned, on_dock, placed)
    }

    /// The lines on the card of the result `f`; what its button does isn't said
    /// twice.
    pub(super) fn lines_for(&mut self, f: &Found) -> Vec<AppCmd> {
        let Some(entry) = icon_of(&f.target) else { return Vec::new() };
        let mut out = self.commands_for(&entry);
        out.retain(|c| !matches!(c, AppCmd::Open | AppCmd::ToFront));
        if self.search.is_open(&f.target) {
            out.insert(0, AppCmd::NewWindow);
        }
        out
    }

    /// Opens the menu of the app or the file `a` stands for, if it is one, with
    /// its corner at `at`.
    pub(super) fn menu_of(&mut self, a: &Action, at: (f32, f32)) -> Reply {
        // What was opened here can be taken off the list, whatever it is.
        let own = if let Action::Search(SearchAction::Open(i)) = a { Some(*i).filter(|_| !self.typed) } else { None };
        let entry = self.entry_behind(a);
        let (entry, mut cmds, name) = match entry {
            Some(entry) => {
                let cmds = self.commands_for(&entry);
                let name = if !pins::is_program(&entry) && entry.contains(":\\") { split_path(&entry).0.to_string() } else { self.name_of(&entry) };
                (entry, cmds, name)
            }
            None if own.is_some() => (String::new(), Vec::new(), String::new()),
            None => return Reply::done(false),
        };
        if own.is_some() {
            cmds.extend([AppCmd::Forget, AppCmd::ForgetAll]);
            // It stands at the end, as everywhere.
            if let Some(i) = cmds.iter().position(|c| *c == AppCmd::Uninstall) {
                cmds.remove(i);
                cmds.push(AppCmd::Uninstall);
            }
        }
        let all = lines(&cmds);
        self.menu = Some((Menu::Thing { entry, name, cmds, own }, at));
        Reply::asks(Todo::Menu(Of::Start, all, at))
    }

    /// Line `id` of the menu was chosen.
    pub fn picked(&mut self, id: u32, hwnd: HWND) -> Reply {
        let Some((menu, at)) = self.menu.take() else { return Reply::done(false) };
        match menu {
            Menu::Thing { entry, name, cmds, own } => {
                let Some(c) = (id as usize).checked_sub(1).and_then(|i| cmds.get(i).copied()) else { return Reply::done(false) };
                self.menu = Some((Menu::Thing { entry: entry.clone(), name: name.clone(), cmds, own }, at));
                self.command(c, entry, name, own, hwnd)
            }
            Menu::Remove { entry, name, how, since } if id == YES => {
                if may_answer(since) {
                    self.remove(entry, name, how)
                } else {
                    // The question stays until it is really answered.
                    let all = question(&uninstall::title(&name, &how), &how);
                    self.menu = Some((Menu::Remove { entry, name, how, since }, at));
                    Reply::asks(Todo::Menu(Of::Start, all, at))
                }
            }
            Menu::Remove { .. } => Reply::done(false),
        }
    }

    pub(super) fn command(&mut self, c: AppCmd, entry: String, name: String, own: Option<usize>, hwnd: HWND) -> Reply {
        let at = self.pins.iter().position(|p| self.known.same_app(p, &entry));
        match c {
            AppCmd::Open | AppCmd::NewWindow => return self.open(&entry, &name),
            AppCmd::AsAdmin => return self.as_admin(entry),
            AppCmd::Location => {
                let_come_forward();
                crate::search::running::launch_in_background(move || match pins::place_of(&entry) {
                    Some(place) => place.show(),
                    None => crate::log::debug("start: where an app is isn't known any more"),
                });
                return Reply::asks(Todo::Opened(None));
            }
            AppCmd::ShowIn => {
                let_come_forward();
                crate::search::running::launch_in_background(move || crate::search::shell::show_in_folder(&entry));
                return Reply::asks(Todo::Opened(None));
            }
            AppCmd::Settings => {
                return match family_of(&entry) {
                    Some(family) => self.page(&format!("{}-app?{family}", uninstall::PAGE)),
                    None => Reply::done(false),
                };
            }
            AppCmd::CopyPath => {
                use crate::clipboard::watch::{Payload, write};
                if let Err(e) = write(hwnd, Payload::Text(&entry), false) {
                    crate::log::debug(&format!("start: copying a path failed: {e}"));
                }
                return Reply::done(true);
            }
            AppCmd::Forget | AppCmd::ForgetAll => {
                match own {
                    Some(i) if c == AppCmd::Forget => self.search.forget_recent(i),
                    _ => self.search.forget_all(),
                }
                self.stale();
                self.lay();
                return Reply::done(true);
            }
            // Nothing goes before it was asked for once more.
            AppCmd::Uninstall => {
                self.wanted_gone = Some(entry.clone());
                uninstall::ask(entry, name, self.tx.clone());
                return Reply::done(true);
            }
            AppCmd::ToDock => {
                self.dock = pins::pinned_with(&self.dock, &entry);
                self.repinned();
                return Reply::asks(Todo::Dock(entry, true));
            }
            AppCmd::OffDock => {
                self.dock.retain(|p| !self.known.same_app(p, &entry));
                self.repinned();
                return Reply::asks(Todo::Dock(entry, false));
            }
            AppCmd::Pin => self.pins = pins::pinned_with(&self.pins, &entry),
            AppCmd::Unpin => self.pins = at.map_or(self.pins.clone(), |i| pins::pinned_without(&self.pins, i)),
            AppCmd::ToFront => self.pins = at.map_or(self.pins.clone(), |i| moved(&self.pins, i, 0)),
        }
        self.ask_names();
        self.repinned();
        Reply::asks(Todo::SavePins(self.pins.clone()))
    }

    /// The pins are others, and what can be done with the chosen one.
    fn repinned(&mut self) {
        self.stale();
        self.lay();
    }

    /// It is known how an app is taken off: the question stands where its menu was.
    pub(super) fn on_removal(&mut self, entry: String, name: String, how: Remove) -> bool {
        // Something else was done meanwhile.
        if self.wanted_gone.take_if(|e| *e == entry).is_none() {
            return false;
        }
        match next_for(&how) {
            Next::Ask => {
                let at = self.menu.take().map_or((self.size.0 / 3.0, self.size.1 / 3.0), |(_, at)| at);
                self.menu = Some((Menu::Remove { entry, name, how, since: Instant::now() }, at));
                return true;
            }
            Next::Begin => uninstall::start(entry, name, how, self.tx.clone()),
            Next::Page => {
                let_come_forward();
                crate::controls::system::open(uninstall::PAGE);
            }
        }
        self.tx.send(AppEvent::CloseDockSearch);
        false
    }

    /// The question that is still to be put, if there is one: its lines, and where.
    pub fn asks(&self) -> Option<Todo> {
        match &self.menu {
            Some((Menu::Remove { name, how, .. }, at)) => Some(Todo::Menu(Of::Start, question(&uninstall::title(name, how), how), *at)),
            _ => None,
        }
    }

    /// The question was answered with yes.
    fn remove(&mut self, entry: String, name: String, how: Remove) -> Reply {
        let_come_forward();
        // Windows does it by itself; an uninstaller has a window of its own.
        let quietly = matches!(how, Remove::Package(_));
        if quietly {
            self.going.push(entry.clone());
            self.rows_old = true;
        }
        uninstall::start(entry, name, how, self.tx.clone());
        if quietly { Reply::done(true) } else { Reply::asks(Todo::Opened(None)) }
    }

    /// What stands under an app: its name, or that it is on its way out.
    pub(super) fn tile_name(&self, entry: &str) -> String {
        if self.going.iter().any(|g| g == entry) { tr("Uninstalling…").to_string() } else { self.name_of(entry) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::removal::Entry;

    #[test]
    fn a_menu_has_only_what_the_app_or_file_can_do() {
        use AppCmd::*;
        assert_eq!(commands("shell:AppsFolder\\Microsoft.Paint_8wekyb3d8bbwe!App", None, false, true), [Open, Location, Settings, Pin, ToDock, Uninstall], "none as administrator");
        assert_eq!(commands("shell:AppsFolder\\Chrome", Some(2), true, true), [Open, AsAdmin, Location, Unpin, ToFront, OffDock, Uninstall]);
        assert_eq!(commands("C:\\Tools\\a.exe", Some(0), false, false), [Open, AsAdmin, CopyPath, Unpin, ToDock, Uninstall], "the first is in front already");
        assert_eq!(commands("steam://rungameid/400", None, false, true), [Open, Location, Pin, ToDock, Uninstall], "Steam starts it");
        assert_eq!(file_commands("D:\\report.docx", None, false), [Open, ShowIn, CopyPath]);
        assert_eq!(file_commands("D:\\report.docx", Some(2), true), [Open, ShowIn, CopyPath, Unpin, ToFront, OffDock], "a pinned one can be taken off");
        assert_eq!(file_commands("shell:Downloads", None, false), [Open], "Windows' own folders have no path here");
    }

    #[test]
    fn the_card_never_has_more_lines_than_it_was_made_for() {
        // One more than without a new window, which only an open app has.
        for id in ["Chrome", "Maker.Notes_1!App", "steam://rungameid/400"] {
            let all = commands(&pins::entry_of(id), Some(3), true, true);
            let on_card = all.iter().filter(|c| !matches!(c, AppCmd::Open | AppCmd::ToFront)).count() + 1;
            assert_eq!(on_card, most_lines(&Target::App(id.into())), "{id}");
        }
        assert_eq!((most_lines(&Target::File("D:\\a.txt".into())), most_lines(&Target::Web("a".into()))), (2, 0));
    }

    #[test]
    fn groups_are_parted_and_what_destroys_is_marked() {
        let all = lines(&commands("shell:AppsFolder\\Chrome", None, false, true));
        let ids: Vec<u32> = all.iter().map(|l| l.as_ref().map_or(0, |l| l.id)).collect();
        assert_eq!(ids, [1, 2, 3, 0, 4, 5, 0, 6]);
        assert!(all.iter().flatten().all(|l| l.bad == (l.id == 6) && l.can && l.glyph.is_some()));
        let asked = question("Made-up Calculator", &Remove::Entry(Entry::default()));
        assert!(asked[0].as_ref().is_some_and(|l| !l.can && l.label.contains("Made-up Calculator")));
        assert_eq!(asked.iter().flatten().filter(|l| l.can).map(|l| (l.id, l.bad)).collect::<Vec<_>>(), [(YES, true), (NO, false)]);
    }

    #[test]
    fn only_what_doesnt_ask_by_itself_gets_a_question() {
        assert_eq!(next_for(&Remove::Package("p".into())), Next::Ask);
        assert_eq!(next_for(&Remove::Entry(Entry::default())), Next::Ask);
        assert_eq!(next_for(&Remove::Steam("400".into())), Next::Begin, "Steam asks");
        assert_eq!((next_for(&Remove::List), next_for(&Remove::No)), (Next::Page, Next::Page));
    }
}
