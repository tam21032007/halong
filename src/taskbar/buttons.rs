//! The app buttons: what a click does, the glass menus (right click on an
//! app or the dock, and "more"), the windows flyout, and where a minimised
//! window animates to.

use std::cell::Cell;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::GetCurrentThreadStackLimits;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_HOVER, TME_LEAVE, VK_F10};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, KillTimer, SHELLHOOKINFO, SetTimer, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_TIMER,
};

use super::bar::{BarHit, TaskCell};
use super::clicks::{Button, Ends, Press, Target};
use super::drag::{TIMER_DRAG, What};
use super::flyout::{self, Flyout, FlyoutKind, JumpKind, RowHit};
use super::geometry;
use super::icon_cache::{Sizes, Two};
use super::jumplist::{self, JumpAction};
use super::pins::{self, PinTarget};
use super::tasks::{self, Group, MiddleClick, PinKeys, TaskClick, TaskWindow, click_action, matches_pin};
use super::tray::host::Icon;
use super::tray::{choice_key, order_key, sign_page};
use super::{Host, LANG_MS, TIMER_FADE, TIMER_LANG, TIMER_TRAY_MENU, WM_MOUSEHOVER, WM_MOUSELEAVE, badges, bin, icons, lang, point, relaunch, track_leave, winwatch};
use crate::config::{BarApps, BarHide, Several};
use crate::events::AppEvent;
use crate::layout::{RectF, RectI};
use crate::log;
use crate::panels::{self, Open};
use crate::settings::edit::{save_key, toml_array};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::menu::{self, At, Line, Lines, Of};
use crate::window::tray::TrayCommand;
use crate::i18n::{tr, trf};

/// The least size of the icon drawn grown under the pointer (px).
const LARGE_PX: i32 = 48;
/// The windows flyout lists at most this many.
const MAX_ROWS: usize = 12;
/// Segoe Fluent Icons' close glyph.
const GLYPH_CLOSE: char = '\u{E8BB}';
/// "End task": a stop sign.
const GLYPH_END: char = '\u{E71A}';
const CLOSE_SIZE: f32 = 10.0;
const ROW_TEXT: f32 = 13.0;
const ROW_INDENT: f32 = 12.0;
/// A menu line's leading icon or glyph (DIP), and the gap after it.
const MENU_ICON: f32 = 16.0;
/// Segoe Fluent Icons for the menus.
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_UNPIN: char = '\u{E77A}';
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_OPEN: char = '\u{E8A7}';
const GLYPH_BIN: char = '\u{E74D}';
const GLYPH_TASKBAR: char = '\u{E75B}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_ADMIN: char = '\u{E7EF}';
const GLYPH_FOLDER: char = '\u{E838}';
const GLYPH_PICTURE: char = '\u{E91B}';
const GLYPH_ORIGINAL: char = '\u{E7A7}';
const GLYPH_HIDE: char = '\u{ED1A}';
const GLYPH_MORE: char = '\u{E70E}';
const GLYPH_UPDATE: char = '\u{E896}';
const GLYPH_APPS: char = '\u{E71D}';
const GLYPH_TOOLS: char = '\u{EC7A}';
/// The pulse the island's own Task Manager tab wears too.
const GLYPH_TASK_MANAGER: char = '\u{E9D9}';
const TASK_MANAGER_EXE: &str = "taskmgr.exe";
/// How long a dock click steers a window's minimise or restore animation (ms).
const MIN_BAR_MS: u64 = 1500;

/// A line of an app's right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskLine {
    Admin,
    /// Its program, in its folder.
    Reveal,
    Pin,
    Unpin,
    ChangeIcon,
    /// Back to the icon it had.
    OwnIcon,
    /// Off the dock, wherever it runs.
    Hide,
    CloseOne,
    CloseAll,
    /// Ends the app's programs, as Windows' taskbar can.
    EndTask,
}

impl TaskLine {
    fn label(self) -> &'static str {
        match self {
            TaskLine::Admin => k!("Run as administrator"),
            TaskLine::Reveal => k!("Open file location"),
            TaskLine::Pin => k!("Pin to taskbar"),
            TaskLine::Unpin => k!("Unpin from taskbar"),
            TaskLine::ChangeIcon => k!("Change icon\u{2026}"),
            TaskLine::OwnIcon => k!("Original icon"),
            TaskLine::Hide => k!("Hide from the dock"),
            TaskLine::CloseOne => k!("Close window"),
            TaskLine::CloseAll => k!("Close all windows"),
            TaskLine::EndTask => k!("End task"),
        }
    }

    fn glyph(self) -> char {
        match self {
            TaskLine::Admin => GLYPH_ADMIN,
            TaskLine::Reveal => GLYPH_FOLDER,
            TaskLine::Pin => GLYPH_PIN,
            TaskLine::Unpin => GLYPH_UNPIN,
            TaskLine::ChangeIcon => GLYPH_PICTURE,
            TaskLine::OwnIcon => GLYPH_ORIGINAL,
            TaskLine::Hide => GLYPH_HIDE,
            TaskLine::CloseOne | TaskLine::CloseAll => GLYPH_CLOSE,
            TaskLine::EndTask => GLYPH_END,
        }
    }

    /// What it is about is gone after it.
    fn is_bad(self) -> bool {
        self == TaskLine::EndTask
    }

    fn cmd(self, key: String) -> MenuCmd {
        match self {
            TaskLine::Admin => MenuCmd::Admin(key),
            TaskLine::Reveal => MenuCmd::Reveal(key),
            TaskLine::Pin | TaskLine::Unpin => MenuCmd::TogglePin(key),
            TaskLine::ChangeIcon => MenuCmd::ChangeIcon(key),
            TaskLine::OwnIcon => MenuCmd::OwnIcon(key),
            TaskLine::Hide => MenuCmd::Hide(key),
            TaskLine::CloseOne | TaskLine::CloseAll => MenuCmd::CloseAll(key),
            TaskLine::EndTask => MenuCmd::EndTask(key),
        }
    }
}

/// What an app's menu depends on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Facts {
    /// It can be run as administrator, and it is known where its program is.
    admin: bool,
    place: bool,
    pinned: bool,
    /// It is known by a name that lasts: something can be kept about it.
    named: bool,
    /// Its icon was chosen here.
    own_icon: bool,
    /// Its windows that can be closed.
    windows: usize,
    /// Windows' own switch for ending apps.
    end_task: bool,
}

/// An app's menu below the line that opens it, `None` for a thin line: how to
/// open it, what the dock makes of it, and its end.
fn task_lines(f: Facts) -> Vec<Option<TaskLine>> {
    let some = |on: bool, line: TaskLine| on.then_some(line);
    let parts = [
        vec![some(f.admin, TaskLine::Admin), some(f.place, TaskLine::Reveal)],
        vec![
            Some(if f.pinned { TaskLine::Unpin } else { TaskLine::Pin }),
            some(f.named, if f.own_icon { TaskLine::OwnIcon } else { TaskLine::ChangeIcon }),
            some(f.named, TaskLine::Hide),
        ],
        vec![some(f.windows > 0, if f.windows > 1 { TaskLine::CloseAll } else { TaskLine::CloseOne }), some(f.windows > 0 && f.end_task, TaskLine::EndTask)],
    ];
    let mut v = Vec::new();
    for part in parts {
        let mut lines = part.into_iter().flatten().peekable();
        if !v.is_empty() && lines.peek().is_some() {
            v.push(None);
        }
        v.extend(lines.map(Some));
    }
    v
}

/// Whether the button `key` can be found again after a restart: not one that is
/// only known by its window or its place.
fn is_named(key: &str) -> bool {
    !key.is_empty() && !key.starts_with("hwnd:") && !key.starts_with("pin:")
}

/// Under a tray icon: where it is to stand, and its program's end if that can be
/// had. `shown`: it stands on the dock.
fn tray_lines(shown: bool, pid: Option<u32>, key: &str) -> Vec<(&'static str, char, MenuCmd)> {
    let (label, glyph) = if shown { (k!("Put under ^"), GLYPH_MORE) } else { (k!("Keep on the dock"), GLYPH_PIN) };
    let mut v = vec![(label, glyph, MenuCmd::PlaceTray(key.into(), !shown))];
    v.extend(pid.map(|p| (k!("End task"), GLYPH_END, MenuCmd::EndPid(p))));
    v
}

/// A line of the dock's own right-click menu: Halong's commands (also on
/// the tray icon's menu, which can be hidden), with the dock's own between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DockLine {
    /// Install the update that is ready.
    Update,
    Settings,
    /// The page of Settings with everything that can stand here.
    OnTheDock,
    /// Windows' Task Manager, as on Windows' own taskbar menu.
    TaskManager,
    RestartExplorer,
    /// Pause the notch, or show it again while paused.
    Pause(bool),
    /// Turn the dock's auto-hide on or off.
    Autohide(bool),
    WindowsTaskbar,
    Restart,
    Quit,
}

impl DockLine {
    fn label(self) -> &'static str {
        match self {
            DockLine::Update => k!("Install update"),
            DockLine::Settings => k!("Settings"),
            DockLine::OnTheDock => k!("What is on the dock"),
            DockLine::TaskManager => k!("Task Manager"),
            DockLine::RestartExplorer => k!("Restart Explorer"),
            DockLine::Pause(paused) => if paused { k!("Show notch") } else { k!("Pause notch") },
            DockLine::Autohide(on) => if on { k!("Turn auto-hide on") } else { k!("Turn auto-hide off") },
            DockLine::WindowsTaskbar => k!("Show Windows' taskbar"),
            DockLine::Restart => k!("Restart this program"),
            DockLine::Quit => k!("Quit"),
        }
    }

    fn glyph(self) -> char {
        match self {
            DockLine::Update => GLYPH_UPDATE,
            DockLine::Settings => GLYPH_SETTINGS,
            DockLine::OnTheDock => GLYPH_APPS,
            DockLine::TaskManager => GLYPH_TASK_MANAGER,
            DockLine::Restart | DockLine::RestartExplorer => GLYPH_REFRESH,
            DockLine::Pause(paused) => if paused { GLYPH_PLAY } else { GLYPH_PAUSE },
            DockLine::Autohide(on) => if on { GLYPH_UNPIN } else { GLYPH_PIN },
            DockLine::WindowsTaskbar => GLYPH_TASKBAR,
            DockLine::Quit => GLYPH_CLOSE,
        }
    }

    fn cmd(self) -> MenuCmd {
        match self {
            DockLine::Update => MenuCmd::Run(TrayCommand::Update),
            DockLine::Settings => MenuCmd::Run(TrayCommand::OpenSettings),
            DockLine::OnTheDock => MenuCmd::Page("Taskbar"),
            DockLine::TaskManager => MenuCmd::Start(TASK_MANAGER_EXE.into()),
            DockLine::RestartExplorer => MenuCmd::AskExplorer,
            DockLine::Pause(_) => MenuCmd::Run(TrayCommand::TogglePause),
            DockLine::Autohide(on) => MenuCmd::SetAutohide(on),
            DockLine::WindowsTaskbar => MenuCmd::Run(TrayCommand::ShowWindowsTaskbar),
            DockLine::Restart => MenuCmd::Run(TrayCommand::Restart),
            DockLine::Quit => MenuCmd::Run(TrayCommand::Quit),
        }
    }
}

/// The dock menu's lines, in groups: a ready update first, then Settings, what is
/// Windows' own, how the dock and the island are to be, and Restart and Quit last.
fn dock_lines(paused: bool, hides: bool, windows_taskbar: bool, update: bool) -> Vec<Option<DockLine>> {
    use DockLine::*;
    let groups = [
        update.then_some(Update).into_iter().collect(),
        vec![Settings, OnTheDock],
        vec![TaskManager, RestartExplorer],
        [Autohide(!hides), Pause(paused)].into_iter().chain(windows_taskbar.then_some(WindowsTaskbar)).collect::<Vec<_>>(),
        vec![Restart, Quit],
    ];
    let mut v = Vec::new();
    for g in groups.into_iter().filter(|g| !g.is_empty()) {
        if !v.is_empty() {
            v.push(None);
        }
        v.extend(g.into_iter().map(Some));
    }
    v
}

/// Whether "End task" is on in Windows (Settings, System, Advanced or For
/// developers). Newer Windows keeps it a key deeper than older.
fn windows_offers_end_task() -> bool {
    use crate::controls::registry::read_number;
    use windows::core::w;
    let name = w!("TaskbarEndTask");
    let now = read_number(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings"), name);
    now.or_else(|| read_number(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"), name)) == Some(1)
}

/// The programs to end, each once, from the app's windows' (process id,
/// program path). Never Halong (`own`), and never Explorer: that would
/// take the desktop and taskbar down; its windows are closed instead.
fn to_end(running: &[(u32, &str)], own: u32) -> Vec<u32> {
    let mut v: Vec<u32> = Vec::new();
    for &(pid, exe) in running {
        let explorer = exe.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"));
        if pid != 0 && pid != own && !explorer && !v.contains(&pid) {
            v.push(pid);
        }
    }
    v
}

/// Ends a program the person asked to end. Fails quietly for ones running
/// as administrator.
pub(super) fn end_program(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    unsafe {
        match OpenProcess(PROCESS_TERMINATE, false, pid) {
            Ok(h) => {
                if let Err(e) = TerminateProcess(h, 1) {
                    log::debug(&format!("taskbar: end task failed: {e}"));
                }
                let _ = CloseHandle(h);
            }
            Err(e) => log::debug(&format!("taskbar: end task not allowed: {e}")),
        }
    }
}

/// Where to look for an app's icon, best first: its pin, its app id, its
/// program. For our own windows the program comes first: its embedded icon
/// is always current, unlike the package's logo.
fn icon_order(pin: Option<String>, entry: Option<String>, exe: &str, own_exe: &str, window: Option<String>, custom: Option<String>) -> Vec<String> {
    let ours = !exe.is_empty() && exe.eq_ignore_ascii_case(own_exe);
    let mut v: Vec<String> = Vec::with_capacity(5);
    if ours {
        v.push(exe.to_string());
    }
    // A program with no icon inside: its window's own comes first (#49).
    v.extend(window.filter(|_| !ours));
    v.extend(pin);
    // An icon the app set on its window: after the pin, as Windows' taskbar
    // keeps a pinned app's icon (#63).
    v.extend(custom.filter(|_| !ours));
    v.extend(entry);
    if !ours {
        v.push(exe.to_string());
    }
    v
}

/// Whether an app's button shows its window's own icon: when its program
/// has none inside (#49), or when the app set another one on its window
/// (picked in its settings, or a web app's, #63). An app that names itself
/// with an app id (a packaged app, a browser) keeps the icon Windows shows
/// for that id, as Windows' taskbar does.
fn uses_window_icon(program_has_icon: bool, named: bool, custom: bool) -> bool {
    !program_has_icon || (custom && !named)
}

/// What opens a running window's app: a packaged app or a browser's web app
/// (#54) by its id, else its program.
fn window_launch(w: &TaskWindow) -> Option<String> {
    match w.aumid.as_deref() {
        Some(id) if id.contains('!') || tasks::is_web_app(id) => Some(pins::entry_for_window(w)),
        _ if !w.exe.is_empty() => Some(w.exe.clone()),
        _ => Some(pins::entry_for_window(w)).filter(|e| !e.is_empty()),
    }
}

/// What a menu line does. Apps are named by group key: the list may change
/// while the menu is up.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuCmd {
    Admin(String),
    Reveal(String),
    ChangeIcon(String),
    OwnIcon(String),
    Hide(String),
    /// This tray icon (`choice_key`) on the dock, or under "^".
    PlaceTray(String, bool),
    EndPid(u32),
    TogglePin(String),
    CloseAll(String),
    EndTask(String),
    Launch(String),
    Jump(JumpAction),
    Run(TrayCommand),
    SetAutohide(bool),
    /// Start this program (one already running then shows itself).
    Start(String),
    /// Settings, on the page with this (English) title.
    Page(&'static str),
    /// Windows' own menu of Win+X.
    WindowsTools,
    /// Restart Explorer: asked for, and meant.
    AskExplorer,
    RestartExplorer,
    /// Only the menu goes.
    Nothing,
    /// Type with this keyboard layout.
    Language(isize),
    OpenBin,
    EmptyBin,
}

/// One of the dock's menus: its lines, and what each of them does, by its number.
#[derive(Default)]
pub(super) struct DockMenu {
    lines: Lines,
    cmds: Vec<MenuCmd>,
}

impl DockMenu {
    fn put(&mut self, line: Line, cmd: MenuCmd) {
        self.cmds.push(cmd);
        self.lines.push(Some(Line { id: self.cmds.len() as u32, ..line }));
    }

    fn item(&mut self, glyph: impl Into<Option<char>>, label: impl Into<String>, cmd: MenuCmd) {
        self.put(Line::new(0, glyph, label), cmd);
    }

    /// Something that ends or destroys what it is about.
    fn bad(&mut self, glyph: impl Into<Option<char>>, label: impl Into<String>, cmd: MenuCmd) {
        self.put(Line::new(0, glyph, label).bad(), cmd);
    }

    fn rule(&mut self) {
        self.lines.push(None);
    }

    fn says(&mut self, line: Line) {
        self.lines.push(Some(line));
    }
}

/// The menu that is open: on which dock, where, and what its lines do.
pub(super) struct Asked {
    pub bar: usize,
    at: At,
    cmds: Vec<MenuCmd>,
}

/// From an app or a part of the dock to its menu (DIP): it stands clear of icons
/// that have grown.
const MENU_GAP: f32 = 12.0;

/// The Recycle Bin's menu: nothing to empty, nothing offered.
fn bin_lines(full: bool) -> &'static [(&'static str, char, MenuCmd)] {
    const LINES: [(&str, char, MenuCmd); 2] = [(k!("Open"), GLYPH_OPEN, MenuCmd::OpenBin), (k!("Empty Recycle Bin"), GLYPH_BIN, MenuCmd::EmptyBin)];
    if full { &LINES } else { &LINES[..1] }
}

fn section_title(raw: &str) -> String {
    match raw {
        "Tasks" => tr("Tasks").to_string(),
        "Pinned" => tr("Pinned").to_string(),
        "Recent" => tr("Recent").to_string(),
        "Frequent" => tr("Frequent").to_string(),
        other => other.to_string(),
    }
}

pub(super) fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// What a flyout is to those who ask what is open.
fn counts_as(kind: &FlyoutKind) -> Open {
    match kind {
        FlyoutKind::Start => Open::Start,
        FlyoutKind::Windows(_) | FlyoutKind::More | FlyoutKind::TrayOverflow => Open::Menu,
    }
}

/// An open flyout and what it shows.
pub(super) struct OpenFlyout {
    pub flyout: Flyout,
    /// The bar it hangs from, and its anchor (screen px).
    pub bar: usize,
    pub anchor: RectI,
    /// A windows flyout's windows, one per row.
    pub rows: Vec<isize>,
    /// The apps that found no room on the dock, by their keys (`FlyoutKind::More`).
    pub apps: Vec<String>,
    pub hover: Option<RowHit>,
    /// Leave tracking is on.
    pub tracking: bool,
    /// The "^" flyout's icons, one per cell.
    pub tray: Vec<Icon>,
    /// They are all there are, also those on the dock (Win+B).
    pub all: bool,
    /// How the keyboard is used in it, once it is.
    pub keys: Option<super::traybar::ByKeys>,
}

impl OpenFlyout {
    fn new(flyout: Flyout, bar: usize, anchor: RectI) -> OpenFlyout {
        OpenFlyout { flyout, bar, anchor, rows: Vec::new(), apps: Vec::new(), hover: None, tracking: false, tray: Vec::new(), all: false, keys: None }
    }

    /// The "^" flyout with `tray`'s icons.
    pub fn tray(flyout: Flyout, bar: usize, anchor: RectI, tray: Vec<Icon>) -> OpenFlyout {
        OpenFlyout { tray, ..OpenFlyout::new(flyout, bar, anchor) }
    }

    /// Start, whose content is `Host::launcher`.
    pub fn launcher(flyout: Flyout, bar: usize, anchor: RectI) -> OpenFlyout {
        OpenFlyout::new(flyout, bar, anchor)
    }

    pub(super) fn is_launcher(&self) -> bool {
        self.flyout.kind == FlyoutKind::Start
    }

    /// The apps that found no room.
    pub(super) fn is_more(&self) -> bool {
        self.flyout.kind == FlyoutKind::More
    }

    pub(super) fn is_overflow(&self) -> bool {
        self.flyout.kind == FlyoutKind::TrayOverflow
    }

    /// What is under a point (DIP), and the part a hover lights up.
    fn hit(&self, x: f32, y: f32) -> Option<(RowHit, RectF)> {
        if self.is_overflow() {
            let cells = flyout::overflow_cells(self.tray.len());
            let i = flyout::menu_hit(&cells, x, y)?;
            return Some((RowHit::Open(i), cells[i]));
        }
        if self.is_more() {
            let cells = flyout::more_cells(self.apps.len());
            let i = flyout::menu_hit(&cells, x, y)?;
            return Some((RowHit::Open(i), cells[i].inset(2.0)));
        }
        let rows = flyout::row_rects(self.rows.len(), flyout::LIST_W);
        let h = flyout::row_hit(&rows, x, y)?;
        Some((h, flyout::hit_rect(&rows, h)?))
    }
}

impl Host {
    /// The size (px) bar `i` draws app icons at, and the one for its zoom.
    fn icon_px(&self, i: usize) -> (i32, i32) {
        let scale = self.bars[i].monitor.scale;
        let dip = self.bars[i].icon_dip();
        (icons::native_icon_px(dip, scale), LARGE_PX.max(icons::native_icon_px(dip * 2.0, scale)))
    }

    /// The Recycle Bin's button, as full as it was last seen.
    pub(super) fn bin_cell(&mut self, i: usize) -> TaskCell {
        const KEY: &str = "recycle bin";
        let key = super::spring::BIN.to_string();
        let (px, large_px) = self.icon_px(i);
        let sources = bin::icon_sources(self.bin_full);
        let icon = self.icons.get(&self.dev, KEY, &sources, px);
        let large = if self.cfg.zoom || self.bars[i].is_islands() { self.icons.get_zoom(&self.dev, KEY, &sources, px, large_px) } else { None };
        TaskCell { key, icon, large, ..TaskCell::default() }
    }

    /// The sizes the buttons of bar `i` have their icons in.
    fn icon_sizes(&self, i: usize) -> Sizes {
        let ((px, large), islands) = (self.icon_px(i), self.bars[i].is_islands());
        // On islands each has a picture with twice the pixels, whether it grows or not.
        Sizes { px, large: (self.cfg.zoom || islands).then_some(large), only_large: islands }
    }

    /// The icons of an app's button as last read; `None` while it has none at all.
    fn icons_of(&self, g: &Group, sizes: Sizes) -> Option<Two> {
        let before = || g.windows.iter().filter_map(|w| self.drawn_as.get(w)).find_map(|key| self.icons.kept(key, sizes));
        self.icons.kept(&g.key, sizes).or_else(before)
    }

    /// Sees to the icons of dock `i`'s apps. A dock that has none yet waits for them,
    /// and comes with all of them. Later nobody waits: an app that is new comes with its
    /// icon, and one that gets another keeps the old one until then.
    fn read_icons(&mut self, i: usize) {
        let (sizes, since) = (self.icon_sizes(i), Instant::now());
        let waits = self.icons.is_new_size(sizes.px);
        self.look_at_icons(i, sizes);
        while waits && self.icons.read_now(since) {
            self.look_at_icons(i, sizes);
        }
        self.icons.ask(&self.tx);
    }

    /// The same for a dock that is away, when there is an app it has no icon for.
    pub(super) fn read_new_icons(&mut self, i: usize) {
        let sizes = self.icon_sizes(i);
        if self.groups_for(i).iter().any(|g| self.icons_of(g, sizes).is_none()) {
            self.read_icons(i);
        }
    }

    fn look_at_icons(&mut self, i: usize, sizes: Sizes) {
        let there: HashSet<&String> = self.tasks.groups().iter().map(|g| &g.key).collect();
        self.coming.retain(|(key, _)| there.contains(key));
        self.drawn_as.retain(|w, _| self.tasks.window(*w).is_some());
        for g in self.groups_for(i) {
            let sources = self.icon_sources(&g);
            // Whether its window has an icon of its own shows once its program's is read.
            let unread = self.first_window(&g).map(|w| w.exe.clone()).filter(|exe| icons::is_program_unread(exe));
            let is_known = unread.is_none();
            if let Some(exe) = unread {
                self.icons.want_program(exe);
            }
            let is_there = self.icons.gather(&self.dev, &g.key, &sources, sizes) && is_known;
            if is_there {
                self.drawn_as.extend(g.windows.iter().map(|w| (*w, g.key.clone())));
            }
            let is_new = !is_there && self.icons_of(&g, sizes).is_none();
            let id = (g.key, sizes.px);
            if is_new { self.coming.insert(id) } else { self.coming.remove(&id) };
        }
    }

    /// One button per app, for a bar at `scale`.
    pub(super) fn task_cells(&mut self, i: usize) -> Vec<TaskCell> {
        self.read_icons(i);
        let sizes = self.icon_sizes(i);
        let active = self.tasks.active();
        let groups = self.bar_groups(i);
        let mut out = Vec::with_capacity(groups.len());
        for g in &groups {
            let waits = self.agents_wait && !g.windows.is_empty() && g.windows.iter().filter_map(|h| self.tasks.window(*h)).any(|w| crate::ai::agents::is_t3(&w.exe));
            let (icon, large) = self.icons_of(g, sizes).unwrap_or_default();
            let unread = if self.cfg.badges { self.badges.count(&self.app_ids(g)) } else { 0 };
            out.push(TaskCell {
                key: g.key.clone(),
                several: g.windows.len() > 1,
                icon,
                large,
                px: sizes.px,
                badge: badges::label(unread),
                running: !g.windows.is_empty(),
                active: active.is_some_and(|a| g.windows.contains(&a)),
                flashing: g.flashing || waits,
                pinned: g.pin.is_some(),
            });
        }
        out
    }

    /// Whether each dock shows only its own screen's windows; with `Main` that of the
    /// main screen shows all of them.
    pub(super) fn apart(&self) -> bool {
        self.cfg.apps != BarApps::All && self.bars.len() > 1
    }

    /// The apps dock `i` shows, in order (a button's number is its index).
    pub(super) fn bar_groups(&self, i: usize) -> Vec<Group> {
        let mut all = self.groups_for(i);
        if !self.coming.is_empty() {
            let px = self.icon_px(i).0;
            all.retain(|g| !self.coming.contains(&(g.key.clone(), px)));
        }
        all
    }

    /// The same with those that are still to come (see `coming`).
    fn groups_for(&self, i: usize) -> Vec<Group> {
        let shown = tasks::without_hidden(self.tasks.groups(), &self.cfg.hidden_apps);
        if !self.apart() || self.cfg.apps == BarApps::Main && self.main_bar() == Some(i) {
            return shown;
        }
        let id = &self.bars[i].monitor.id;
        // A window not placed yet shows everywhere rather than nowhere.
        tasks::on_screen(&shown, self.cfg.apps == BarApps::Screen, |w| self.screens.get(&w).is_none_or(|s| s == id))
    }

    /// The ids (lower case) an app's notifications can carry.
    pub(super) fn app_ids(&self, g: &Group) -> Vec<String> {
        let pin = self.pin_entry(g).and_then(|e| match pins::pin_target(&e) {
            PinTarget::App(id) => Some(id),
            PinTarget::Path(_) => None,
        });
        let windows = g.windows.iter().filter_map(|h| self.tasks.window(*h)?.aumid.clone());
        windows.chain(pin).chain([g.key.clone()]).map(|s| s.to_lowercase()).collect()
    }

    /// The app in front has shown what it had to say. True when that is new.
    pub(super) fn read_by_eye(&mut self) -> bool {
        let g = self.tasks.active().and_then(|a| self.tasks.group_of(a)).map(|k| self.tasks.groups()[k].clone());
        g.is_some_and(|g| {
            let ids = self.app_ids(&g);
            self.badges.saw(&ids)
        })
    }

    /// Win and a digit: app `n`, on the main dock.
    pub(super) fn on_number(&mut self, n: usize, new_window: bool) {
        super::ring::on(self, super::ring::Event::Used);
        if let Some(i) = self.main_bar() {
            self.open_by_key(i, n, new_window);
        }
    }

    /// App `n` of dock `i`, by a key: its windows come one after the other, for there is
    /// no pointer to choose one with.
    pub(super) fn open_by_key(&mut self, i: usize, n: usize, new_window: bool) {
        let Some(g) = self.bar_groups(i).get(n).cloned() else { return };
        self.close_peek();
        match self.click_means(&g, Several::Next) {
            _ if new_window => self.launch_group(&g),
            TaskClick::Launch | TaskClick::Choose => self.launch_group(&g),
            TaskClick::Activate(h) => self.bring(h, i),
            TaskClick::Minimize(h) => self.tuck_away(h, i),
        }
    }

    fn pin_entry(&self, g: &Group) -> Option<String> {
        let slot = g.pin?;
        self.cfg.pinned.as_ref()?.get(slot).cloned()
    }

    pub(super) fn first_window(&self, g: &Group) -> Option<&TaskWindow> {
        g.windows.first().and_then(|h| self.tasks.window(*h))
    }

    /// Where an app's icon can come from, best first. One chosen here goes before
    /// all others, which are still there should its file be gone.
    fn icon_sources(&self, g: &Group) -> Vec<String> {
        // It is read here and now: the network could hold up the dock.
        let chosen = self.own_icon(&g.key).filter(|f| jumplist::on_this_pc(f)).map(|file| super::choose_icon::source(file));
        chosen.into_iter().chain(self.usual_icon_sources(g)).collect()
    }

    /// The app's icon, so many px large.
    pub(super) fn app_icon(&mut self, g: &Group, px: i32) -> Option<ID2D1Bitmap1> {
        let sources = self.icon_sources(g);
        self.icons.get(&self.dev, &g.key, &sources, px)
    }

    fn usual_icon_sources(&self, g: &Group) -> Vec<String> {
        let own = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        match self.first_window(g) {
            Some(w) if winwatch::is_this_program(w.hwnd) => {
                // By its process: started by another spelling of its path, our
                // own program looked like someone else's. The window's icon is
                // there for when none of the others can be read (#261).
                let mut v = icon_order(self.pin_entry(g), Some(pins::entry_for_window(w)), &own, &own, None, None);
                v.push(icons::window_source(w.hwnd));
                v
            }
            Some(w) => {
                let has_icon = icons::has_icon(&w.exe);
                let named = w.aumid.as_deref().is_some_and(|id| !tasks::is_web_app(id));
                let custom = if has_icon && !named { icons::custom_window_icon(w.hwnd, &w.exe) } else { None };
                let window = (!has_icon).then(|| icons::window_source(w.hwnd));
                let custom = custom.filter(|_| uses_window_icon(has_icon, named, true)).map(|icon| icons::custom_source(w.hwnd, icon));
                let mut v = icon_order(self.pin_entry(g), Some(pins::entry_for_window(w)), &w.exe, &own, window, custom);
                // As on Windows: the icon the window asks for (a browser
                // profile's, with its picture), unless it's under a pin.
                if let Some(icon) = self.own_relaunch(g).and_then(relaunch::icon) {
                    v.insert(0, icon);
                }
                v
            }
            None => self.pin_entry(g).into_iter().collect(),
        }
    }

    /// The window whose own icon, name and command the button takes, as on
    /// Windows' taskbar: an unpinned app's first window, when it names its
    /// own app id (they come with one).
    fn own_relaunch(&self, g: &Group) -> Option<isize> {
        let w = self.first_window(g).filter(|_| g.pin.is_none())?;
        w.aumid.as_ref().filter(|a| !a.is_empty()).map(|_| w.hwnd)
    }

    /// What opens the app (and what pinning it saves): its pin, else its
    /// packaged app id, else its program.
    pub(super) fn launch_entry(&self, g: &Group) -> Option<String> {
        if let Some(e) = self.pin_entry(g) {
            return Some(e);
        }
        window_launch(self.first_window(g)?)
    }

    /// The app's name as Start shows it, else its window's title, else its
    /// program's.
    fn group_name(&self, g: &Group) -> String {
        if let Some(name) = self.own_relaunch(g).and_then(|h| relaunch::of_window(h)?.1) {
            return name;
        }
        let shell = self
            .pin_entry(g)
            .into_iter()
            .chain(self.first_window(g).map(pins::entry_for_window))
            .filter(|e| matches!(pins::pin_target(e), PinTarget::App(_)) || e.to_lowercase().ends_with(".lnk"))
            .find_map(|e| icons::shell_name(&e));
        shell
            .or_else(|| self.first_window(g).map(|w| w.title.clone()).filter(|t| !t.is_empty()))
            .or_else(|| self.pin_entry(g).and_then(|e| icons::shell_name(&e)))
            .or_else(|| self.first_window(g).and_then(|w| std::path::Path::new(&w.exe).file_stem().map(|s| s.to_string_lossy().into_owned())))
            .unwrap_or_else(|| g.key.clone())
    }

    /// The application's own display name for the menu's launch row (never a
    /// document or channel window title).
    fn app_menu_name(&self, g: &Group) -> String {
        if let Some(name) = self.own_relaunch(g).and_then(|h| relaunch::of_window(h)?.1) {
            return name;
        }
        let shell = self
            .pin_entry(g)
            .into_iter()
            .chain(self.first_window(g).map(pins::entry_for_window))
            .filter(|e| matches!(pins::pin_target(e), PinTarget::App(_)) || e.to_lowercase().ends_with(".lnk"))
            .find_map(|e| icons::shell_name(&e));
        let exe = self
            .first_window(g)
            .map(|w| w.exe.clone())
            .filter(|e| !e.is_empty())
            .or_else(|| self.pin_entry(g).and_then(|e| pins::keys_for(&e).exe));
        shell
            .or_else(|| exe.as_deref().and_then(crate::taskmgr::sys::file_description))
            .or_else(|| exe.as_deref().and_then(|p| std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned())))
            .unwrap_or_else(|| self.group_name(g))
    }

    /// What a click on this app does now.
    fn click_means(&self, g: &Group, several: Several) -> TaskClick {
        // Only of several it matters which lies where.
        let behind = if g.windows.len() > 1 { super::tuck::behind_each_other(&g.windows) } else { Vec::new() };
        click_action(g, self.tasks.active(), &behind, winwatch::is_minimised, several)
    }

    /// A left click on app `g` (anchor: its button on screen, for the
    /// windows flyout).
    pub(super) fn click_task(&mut self, i: usize, g: usize, anchor: Option<RectI>) {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return };
        match self.click_means(&group, self.cfg.several) {
            TaskClick::Launch => {
                self.clicks.launches();
                self.launch_group(&group);
            }
            TaskClick::Activate(h) => self.bring(h, i),
            TaskClick::Minimize(h) => self.tuck_away(h, i),
            TaskClick::Choose => self.choose_window(i, g, &group.key, anchor),
        }
    }

    /// A click with the middle button on app `g`, which began with `press`.
    pub(super) fn middle_click(&mut self, i: usize, g: usize, press: &Press) {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return };
        match press.middle(tasks::middle_action(&group, self.tasks.active(), self.cfg.middle_close)) {
            MiddleClick::New => self.launch_group(&group),
            MiddleClick::Close(h) => {
                self.tip.hide();
                let _ = self.ask_to_close(h);
            }
            MiddleClick::Choose => {
                let anchor = self.bars[i].part_on_screen(BarHit::Task(g));
                self.choose_window(i, g, &group.key, anchor);
            }
            MiddleClick::Nothing => {}
        }
    }

    /// The windows of app `g` to choose from: as previews, or listed when
    /// there are more than fit.
    fn choose_window(&mut self, i: usize, g: usize, key: &str, anchor: Option<RectI>) {
        if let Some(a) = anchor
            && !(g < self.bars[i].shown_tasks() && self.show_peek(i, g))
        {
            self.toggle_windows_flyout(i, key, a);
        }
    }

    /// Opens the app (a new window when it's running), or opens Settings
    /// when the button belongs to Halong itself (#223).
    pub(super) fn launch_group(&mut self, g: &Group) {
        self.starts(&g.key);
        if self.is_own(g) {
            self.tx.send(AppEvent::Run(TrayCommand::OpenSettings));
            return;
        }
        self.expect_app(&g.key, super::passing::FROM_DOCK_MS);
        // A window that says how it's reopened (a browser: in its profile).
        if let Some((l, _)) = self.own_relaunch(g).and_then(relaunch::of_window)
            && relaunch::open(&l)
        {
            return;
        }
        let Some(e) = self.launch_entry(g) else { return };
        if !pins::launch(&e)
            && let Some(w) = self.first_window(g)
            && !w.exe.is_empty()
            && w.exe != e
        {
            pins::launch(&w.exe);
        }
    }

    /// Right click on app `g`: Jump List (if any), launch new window, pin or
    /// unpin, and close its windows. `anchor`: where it stands (px on the screen).
    pub(super) fn task_menu(&mut self, i: usize, g: usize, anchor: Option<RectI>) {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return };
        let key = group.key.clone();
        let jl = jumplist::load_for_group(self.first_window(&group), self.pin_entry(&group).as_deref());
        // The icons have their own time: a slow list doesn't take it.
        let deadline = std::time::Instant::now() + jumplist::LOAD_BUDGET;
        let Some(anchor) = anchor else { return };
        // Windows lets nobody but an administrator close or end those of a
        // program run as one: not offered, rather than doing nothing (#281).
        let closable = group.windows.iter().filter(|w| !winwatch::is_administrators(**w)).count();
        let entry = self.launch_entry(&group);
        let base_lines = task_lines(Facts {
            admin: !self.is_own(&group) && entry.as_deref().is_some_and(pins::can_run_as_admin),
            place: self.place_of(&group).is_some(),
            pinned: group.pin.is_some(),
            named: is_named(&key),
            own_icon: self.own_icon(&key).is_some(),
            windows: closable,
            end_task: windows_offers_end_task(),
        });
        let fixed = flyout::MENU_ROW_H + base_lines.iter().map(|l| if l.is_some() { flyout::MENU_ROW_H } else { flyout::MENU_SEP_H }).sum::<f32>();
        let section_meta: Vec<(usize, JumpKind, bool)> = jl
            .sections
            .iter()
            .map(|s| {
                let kind = match s.title.as_str() {
                    jumplist::PINNED => JumpKind::Pinned,
                    jumplist::TASKS => JumpKind::Tasks,
                    _ => JumpKind::Other,
                };
                (s.items.len(), kind, !s.title.is_empty())
            })
            .collect();
        let max_h = flyout::menu_max_height(anchor, self.bars[i].monitor.rect, self.bars[i].monitor.scale, self.bars[i].side);
        let keep = flyout::fit_jump_sections(&section_meta, fixed, max_h);
        let fitted: Vec<_> = jl
            .sections
            .into_iter()
            .zip(keep)
            .filter_map(|(mut s, k)| {
                if k == 0 {
                    return None;
                }
                s.items.truncate(k);
                Some(s)
            })
            .collect();
        let icon_px = icons::native_icon_px(MENU_ICON, self.bars[i].monitor.scale);
        let app_icon = self.icons.get(&self.dev, &group.key, &self.icon_sources(&group), icon_px);

        let mut m = DockMenu::default();
        for section in fitted {
            m.rule();
            if !section.title.is_empty() {
                m.says(Line::heading(section_title(&section.title)));
            }
            for item in section.items {
                let icon = if std::time::Instant::now() < deadline {
                    jumplist::load_item_icon(&self.dev, &item, icon_px).or_else(|| app_icon.clone())
                } else {
                    app_icon.clone()
                };
                m.put(Line::new(0, None, item.label).picture(icon).cut(), MenuCmd::Jump(item.action));
            }
        }
        m.rule();
        m.put(Line::new(0, None, self.app_menu_name(&group)).picture(app_icon), MenuCmd::Launch(key.clone()));
        for l in base_lines {
            match l {
                Some(l) if l.is_bad() => m.bad(l.glyph(), tr(l.label()), l.cmd(key.clone())),
                Some(l) => m.item(l.glyph(), tr(l.label()), l.cmd(key.clone())),
                None => m.rule(),
            }
        }
        self.open_menu(i, Of::App, m, anchor);
    }

    /// Whether the button is this program's own.
    fn is_own(&self, g: &Group) -> bool {
        let (own_exe, own_aumid) = own_identity();
        let pin_keys = self.pin_entry(g).map(|e| pins::keys_for(&e));
        is_own_group(pin_keys.as_ref(), self.first_window(g), own_exe, own_aumid.as_deref())
    }

    /// Where an app's program is: the one that runs, else the one its pin opens.
    fn place_of(&self, g: &Group) -> Option<pins::Place> {
        let runs = self.first_window(g).map(|w| w.exe.clone()).filter(|e| e.contains('\\'));
        runs.map(pins::Place::File).or_else(|| pins::place_of(&self.pin_entry(g)?))
    }

    /// Which apps found no room on dock `i`.
    fn without_room(&self, i: usize) -> Vec<Group> {
        self.bar_groups(i).into_iter().skip(self.bars[i].shown_tasks()).collect()
    }

    /// The apps that didn't fit, above their button; or that closes again.
    pub(super) fn toggle_more(&mut self, i: usize) {
        if let Some(f) = self.flyout.as_ref().filter(|f| f.is_more()) {
            let same = f.bar == i;
            self.close_flyout();
            if same {
                return;
            }
        }
        let last = self.last_close.as_ref().filter(|(_, b, _)| *b == i).map(|(k, _, t)| (k, *t));
        if flyout::should_reopen(last, &FlyoutKind::More, now_ms()) {
            self.open_more(i);
        }
    }

    fn open_more(&mut self, i: usize) {
        let apps: Vec<String> = self.without_room(i).into_iter().map(|g| g.key).collect();
        let Some(anchor) = self.bars[i].part_on_screen(BarHit::More).filter(|_| !apps.is_empty()) else { return };
        match Flyout::open(&self.dev, &self.theme, FlyoutKind::More, anchor, &self.bars[i].monitor, self.side, flyout::more_size(apps.len())) {
            Ok(f) => {
                let open = OpenFlyout { apps, ..OpenFlyout::new(f, i, anchor) };
                self.draw_more(&open);
                open.flyout.show();
                self.replace_flyout(open);
            }
            Err(e) => log::debug(&format!("taskbar: no list of more apps: {e}")),
        }
    }

    fn draw_more(&mut self, f: &OpenFlyout) {
        let px = icons::native_icon_px(MORE_ICON, f.flyout.scale());
        let groups = self.without_room(f.bar);
        let cells: Vec<MoreApp> = f
            .apps
            .iter()
            .filter_map(|key| groups.iter().find(|g| g.key == *key))
            .map(|g| {
                let sources = self.icon_sources(g);
                MoreApp { icon: self.icons.get(&self.dev, &g.key, &sources, px), name: self.app_menu_name(g), runs: !g.windows.is_empty(), calls: g.flashing }
            })
            .collect();
        if let Err(e) = f.flyout.draw(&self.dev, &self.text, &self.theme, |p| paint_more(p, &cells)) {
            log::debug(&format!("taskbar: more apps aren't drawn: {e}"));
        }
    }

    /// The list of more apps in step with the apps there are.
    fn refresh_more(&mut self, bar: usize) {
        let now: Vec<String> = self.without_room(bar).into_iter().map(|g| g.key).collect();
        let Some(f) = self.flyout.as_ref().filter(|f| f.is_more()) else { return };
        if now == f.apps {
            if let Some(f) = self.flyout.take() {
                self.draw_more(&f);
                self.flyout = Some(f);
            }
        } else if now.is_empty() {
            self.close_flyout();
        } else {
            self.open_more(bar);
        }
    }

    /// A click on one of them, which began with `press`, does what it does on the dock.
    fn more_click(&mut self, press: &Press, lp: LPARAM) {
        let Some(f) = self.flyout.as_ref() else { return };
        let (px, py) = point(lp);
        let (x, y) = f.flyout.to_dip(px, py);
        let Some((RowHit::Open(k), _)) = f.hit(x, y) else { return };
        let (bar, key, r) = (f.bar, f.apps.get(k).cloned(), f.flyout.on_screen(flyout::more_cells(f.apps.len())[k]));
        let Some(g) = key.and_then(|key| self.bar_groups(bar).iter().position(|g| g.key == key)) else { return };
        match press.button {
            Button::Right => self.task_menu(bar, g, r),
            Button::Middle => self.middle_click(bar, g, press),
            Button::Left => {
                // First, while this still has the focus.
                self.click_task(bar, g, r);
                self.close_flyout();
            }
        }
    }

    /// Right click on Start: locking, sleeping and leaving the PC, and the way to
    /// Windows' own menu there.
    pub(super) fn start_menu(&mut self, i: usize) {
        let Some(anchor) = self.bars[i].part_on_screen(BarHit::Start) else { return };
        let mut lines = menu::power_lines(super::launcher::power::can());
        lines.push(None);
        lines.push(Some(Line::new(WINDOWS_TOOLS, GLYPH_TOOLS, tr("Windows tools"))));
        self.put_up(i, Of::Power, lines, Vec::new(), At::Beside { anchor, side: self.side, gap: MENU_GAP });
    }

    /// Right click on the Recycle Bin.
    pub(super) fn bin_menu(&mut self, i: usize) {
        let mut m = DockMenu::default();
        for (label, glyph, cmd) in bin_lines(self.bin_full) {
            if *cmd == MenuCmd::EmptyBin { m.bad(*glyph, tr(label), cmd.clone()) } else { m.item(*glyph, tr(label), cmd.clone()) }
        }
        if let Some(anchor) = self.bars[i].part_on_screen(BarHit::Bin) {
            self.open_menu(i, Of::Dock, m, anchor);
        }
    }

    /// The keyboard languages, the one in use with a tick; picking one switches.
    pub(super) fn lang_menu(&mut self, i: usize) {
        // The menu takes the focus: the switch goes to the app in front now.
        let front = winwatch::foreground().filter(|h| !self.is_ours(*h)).or(self.front);
        self.lang_target = front.unwrap_or_default();
        let mut m = DockMenu::default();
        for (hkl, label, now) in lang::rows(&lang::installed(), lang::current_hkl()) {
            m.put(Line::new(0, None, label).on(now), MenuCmd::Language(hkl));
        }
        if let Some(anchor) = self.bars[i].part_on_screen(BarHit::Lang) {
            self.open_menu(i, Of::Dock, m, anchor);
        }
    }

    /// Right click on the dock itself, at (`x`, `y`) in bar `i` (client px).
    /// Halong's own commands are here as well as on the tray icon, so the
    /// icon can be hidden without losing Settings, Pause, Restart and Quit.
    pub(super) fn dock_menu(&mut self, i: usize, x: i32, y: i32) {
        let hides = self.cfg.hiding() != BarHide::Off;
        let update = matches!(crate::update::status(), crate::update::Status::Ready(_));
        let mut m = DockMenu::default();
        for l in dock_lines(super::paused(), hides, super::enabled(), update) {
            match l {
                Some(l @ DockLine::RestartExplorer) => m.bad(l.glyph(), tr(l.label()), l.cmd()),
                Some(l) => m.put(Line::new(0, l.glyph(), tr(l.label())).bold(l == DockLine::Update), l.cmd()),
                None => m.rule(),
            }
        }
        let b = &self.bars[i];
        // In the middle over the pointer, and never to its left alone.
        let anchor = geometry::pointer_anchor(b.body(), b.rect.left + x, b.rect.top + y, b.side.is_vertical());
        self.open_menu(i, Of::Dock, m, anchor);
    }

    /// Shift and a right click on a tray icon: where it stands, and the end of its
    /// program. With `opens`, a right click on one whose app can't be reached for
    /// its own menu: that is opened first of all.
    pub(super) fn icon_menu(&mut self, i: usize, icon: &Icon, opens: bool, anchor: Option<RectI>) {
        let mut m = DockMenu::default();
        if opens {
            m.item(GLYPH_OPEN, tr("Open"), MenuCmd::Start(icon.exe.clone()));
            m.rule();
        }
        // Windows' own signs have their place.
        if sign_page(icon.id).is_none() {
            let shown = self.tray_view.shown.iter().any(|s| s.id == icon.id);
            for (label, glyph, cmd) in tray_lines(shown, owner_to_end(icon), &choice_key(icon)) {
                if matches!(cmd, MenuCmd::EndPid(_)) { m.bad(glyph, tr(label), cmd) } else { m.item(glyph, tr(label), cmd) }
            }
        }
        if let Some(anchor) = anchor {
            self.open_menu(i, Of::App, m, anchor);
        }
    }

    /// Opens a menu of dock `i` over `anchor` (px on the screen).
    fn open_menu(&mut self, i: usize, of: Of, m: DockMenu, anchor: RectI) {
        self.put_up(i, of, m.lines, m.cmds, At::Beside { anchor, side: self.side, gap: MENU_GAP });
    }

    fn put_up(&mut self, i: usize, of: Of, lines: Lines, cmds: Vec<MenuCmd>, at: At) {
        self.tip.hide();
        self.close_peek();
        menu::show_at(self.bars[i].hwnd, of, lines, at, &self.theme, &self.tx);
        self.asked = Some(Asked { bar: i, at, cmds });
    }

    /// Line `id` of the menu that was open was chosen: does what it says. The page
    /// of Settings that is to be opened for it, if any.
    pub(super) fn picked(&mut self, id: u32) -> Option<&'static str> {
        let Asked { bar, at, cmds } = self.asked.take()?;
        if bar >= self.bars.len() {
            return None;
        }
        let cmd = if id == WINDOWS_TOOLS { MenuCmd::WindowsTools } else { cmds.get((id as usize).checked_sub(1)?)?.clone() };
        match cmd {
            MenuCmd::Page(page) => return Some(page),
            // The question stands where the menu stood.
            MenuCmd::AskExplorer => {
                let mut m = DockMenu::default();
                m.says(Line::question(tr("Restart Explorer? Open folders will close.")));
                m.rule();
                m.bad(GLYPH_REFRESH, tr(DockLine::RestartExplorer.label()), MenuCmd::RestartExplorer);
                m.item(GLYPH_CLOSE, tr("Cancel"), MenuCmd::Nothing);
                self.put_up(bar, Of::Dock, m.lines, m.cmds, at);
            }
            cmd => self.run_menu(bar, cmd),
        }
        None
    }

    /// Saves one of the dock's settings; the change arrives with the config.
    pub(super) fn save(&self, key: &str, value: &str) {
        if let Err(e) = save_key("taskbar", key, value) {
            log::debug(&format!("taskbar: {e}"));
        }
    }

    /// Does what a menu line says.
    fn run_menu(&mut self, i: usize, cmd: MenuCmd) {
        let groups = self.bar_groups(i);
        let find = |key: &str| groups.iter().position(|g| g.key == key);
        match cmd {
            MenuCmd::Admin(key) => {
                if let Some(entry) = find(&key).and_then(|g| self.launch_entry(&groups[g])) {
                    self.starts(&key);
                    // Windows asks first, and the time runs from now.
                    self.expect_app(&key, super::passing::FROM_LAUNCHER_MS);
                    pins::launch_as_admin(&entry);
                }
            }
            MenuCmd::Reveal(key) => {
                if let Some(place) = find(&key).and_then(|g| self.place_of(&groups[g])) {
                    self.expect(super::passing::FROM_DOCK_MS);
                    crate::search::running::launch_in_background(move || place.show());
                }
            }
            MenuCmd::ChangeIcon(key) => super::choose_icon::choose(key, &self.tx),
            MenuCmd::OwnIcon(key) => self.forget_icon(&key),
            MenuCmd::Hide(key) => self.hide_app(key),
            MenuCmd::PlaceTray(key, show) => self.place_tray_icon(&key, show),
            MenuCmd::EndPid(pid) => {
                end_program(pid);
                self.sweep_tray_soon(self.bars[i].hwnd);
            }
            MenuCmd::TogglePin(key) => {
                if let Some(g) = find(&key) {
                    self.toggle_pin(&groups[g]);
                }
            }
            MenuCmd::CloseAll(key) => {
                if let Some(g) = find(&key) {
                    groups[g].windows.iter().for_each(|w| winwatch::close(*w));
                }
            }
            MenuCmd::EndTask(key) => {
                if let Some(g) = find(&key) {
                    self.end_task(&groups[g]);
                    self.sweep_tray_soon(self.bars[i].hwnd);
                }
            }
            MenuCmd::Launch(key) => {
                if let Some(g) = find(&key) {
                    self.launch_group(&groups[g]);
                }
            }
            MenuCmd::Jump(action) => {
                self.expect(super::passing::FROM_DOCK_MS);
                jumplist::launch_item(&action);
            }

            MenuCmd::Run(c) => self.tx.send(AppEvent::Run(c)),
            MenuCmd::WindowsTools => self.open_windows_ui(i, super::shortcuts::ShellUi::QuickLinks),
            MenuCmd::RestartExplorer => super::explorer::restart(),
            MenuCmd::Nothing | MenuCmd::Page(_) | MenuCmd::AskExplorer => {}
            MenuCmd::Start(exe) => {
                self.expect(super::passing::FROM_DOCK_MS);
                crate::controls::system::open(&exe);
            }
            MenuCmd::OpenBin => {
                self.expect(super::passing::FROM_DOCK_MS);
                bin::open();
            }
            MenuCmd::EmptyBin => bin::empty(),
            MenuCmd::SetAutohide(on) => self.save("autohide", if on { "true" } else { "false" }),
            MenuCmd::Language(hkl) => {
                lang::switch_to(self.lang_target, hkl);
                // The app takes it a moment later; the label follows then.
                unsafe {
                    SetTimer(Some(self.bars[i].hwnd), TIMER_LANG, LANG_MS, None);
                }
            }
        }
    }

    /// Ends the app's programs; Explorer's windows are only closed.
    fn end_task(&self, g: &Group) {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::Threading::GetCurrentProcessId;
        use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
        let running: Vec<(u32, &str, isize)> = g
            .windows
            .iter()
            .map(|&h| {
                let mut pid = 0u32;
                unsafe {
                    GetWindowThreadProcessId(HWND(h as *mut _), Some(&mut pid));
                }
                (pid, self.tasks.window(h).map_or("", |w| w.exe.as_str()), h)
            })
            .collect();
        let pids: Vec<(u32, &str)> = running.iter().map(|&(p, e, _)| (p, e)).collect();
        let ending = to_end(&pids, unsafe { GetCurrentProcessId() });
        for &(pid, _, h) in &running {
            if !ending.contains(&pid) {
                winwatch::close(h);
            }
        }
        ending.into_iter().for_each(end_program);
    }

    /// The app leaves the dock. Settings lists it, to have it back; until then it
    /// comes only while it calls.
    fn hide_app(&mut self, key: String) {
        if !self.cfg.hidden_apps.iter().any(|h| tasks::same_button(h, &key)) {
            self.cfg.hidden_apps.push(key);
            self.save("hidden_apps", &toml_array(&self.cfg.hidden_apps));
            self.redraw_all();
        }
    }

    fn toggle_pin(&mut self, g: &Group) {
        let list = self.cfg.pinned.clone().unwrap_or_default();
        let unpinned = g.pin.and_then(|slot| list.get(slot).cloned());
        let new = match g.pin {
            Some(slot) => pins::pinned_without(&list, slot),
            None => match self.launch_entry(g) {
                Some(e) => pins::pinned_with(&list, &e),
                None => return,
            },
        };
        self.set_pinned(new);
        // Off Windows' own taskbar too, or Start still offers to unpin it (#38).
        if let Some(entry) = unpinned {
            let done = pins::unpin_from_windows(&entry);
            log::debug(&format!("taskbar: unpinned in Windows too: {done}"));
        }
    }

    /// Saves the pins and shows them at once (the config reload that
    /// follows then changes nothing).
    pub(super) fn set_pinned(&mut self, list: Vec<String>) {
        if let Err(e) = save_key("taskbar", "pinned", &toml_array(&list)) {
            log::debug(&format!("taskbar: {e}"));
            return;
        }
        self.cfg.pinned = Some(list);
        self.load_pins();
        self.redraw_all();
    }

    fn group_windows(&self, key: &str) -> Vec<isize> {
        self.tasks.groups().iter().find(|g| g.key == key).map(|g| g.windows.iter().take(MAX_ROWS).copied().collect()).unwrap_or_default()
    }

    /// A click on an app with several windows: opens its list, or closes it
    /// when it's already open (or only just closed).
    fn toggle_windows_flyout(&mut self, i: usize, key: &str, anchor: RectI) {
        let kind = FlyoutKind::Windows(key.to_string());
        if let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == kind) {
            let same = f.bar == i;
            self.close_flyout();
            if same {
                return;
            }
        }
        let last = self.last_close.as_ref().filter(|(_, b, _)| *b == i).map(|(k, _, t)| (k, *t));
        if flyout::should_reopen(last, &kind, now_ms()) {
            self.show_windows_flyout(i, key, anchor);
        }
    }

    /// Opens (or replaces) the windows list of app `key`.
    fn show_windows_flyout(&mut self, i: usize, key: &str, anchor: RectI) {
        let rows = self.group_windows(key);
        if rows.is_empty() {
            self.close_flyout();
            return;
        }
        let size = (flyout::LIST_W, flyout::list_height(rows.len()));
        let kind = FlyoutKind::Windows(key.to_string());
        match Flyout::open(&self.dev, &self.theme, kind, anchor, &self.bars[i].monitor, self.side, size) {
            Ok(f) => {
                let open = OpenFlyout { rows, ..OpenFlyout::new(f, i, anchor) };
                self.draw_windows_flyout(&open);
                open.flyout.show();
                self.replace_flyout(open);
            }
            Err(e) => log::debug(&format!("taskbar flyout failed: {e}")),
        }
    }

    fn draw_windows_flyout(&self, f: &OpenFlyout) {
        let rows = flyout::row_rects(f.rows.len(), flyout::LIST_W);
        let active = self.tasks.active();
        let items: Vec<(String, bool)> =
            f.rows.iter().map(|h| (self.tasks.window(*h).map(|w| w.title.clone()).unwrap_or_default(), Some(*h) == active)).collect();
        let theme = &self.theme;
        let res = f.flyout.draw(&self.dev, &self.text, theme, |p| {
            for (r, (title, front)) in rows.iter().zip(&items) {
                let st = TextStyle {
                    size: ROW_TEXT,
                    weight: if *front { 600 } else { 400 },
                    color: theme.text,
                    align: Align::Left,
                    ..TextStyle::default()
                };
                let text = RectF { x: r.x + ROW_INDENT, w: r.w - ROW_INDENT - flyout::CLOSE_W, ..*r };
                p.text(if title.is_empty() { tr("Untitled window") } else { title }, text, &st);
                let close = RectF { x: r.x + r.w - flyout::CLOSE_W, w: flyout::CLOSE_W, ..*r };
                p.icon(GLYPH_CLOSE, close, CLOSE_SIZE, theme.subtext);
            }
        });
        if let Err(e) = res {
            log::debug(&format!("taskbar flyout draw failed: {e}"));
        }
    }

    /// The tip of app button `g`: its window's title, or how many it has.
    pub(super) fn task_tip(&self, i: usize, g: usize) -> String {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return String::new() };
        let name = self.group_name(&group);
        match group.windows.as_slice() {
            [] => name,
            [one] => self.tasks.window(*one).map(|w| w.title.clone()).filter(|t| !t.is_empty()).unwrap_or(name),
            many => trf("{} — {} windows", &[&name, &many.len()]),
        }
    }

    /// Keeps an open windows list in step with the app's windows.
    pub(super) fn refresh_flyout(&mut self) {
        let Some(f) = &self.flyout else { return };
        if f.is_more() {
            let bar = f.bar;
            return self.refresh_more(bar);
        }
        let FlyoutKind::Windows(key) = &f.flyout.kind else { return };
        let rows = self.group_windows(key);
        if rows == f.rows {
            self.draw_windows_flyout(f);
        } else if rows.len() < 2 {
            // Nothing left to choose between.
            self.close_flyout();
        } else {
            let (i, anchor, key) = (f.bar, f.anchor, key.clone());
            self.show_windows_flyout(i, &key, anchor);
        }
    }

    /// Puts `open` up in place of any flyout showing (which fades away).
    pub(super) fn replace_flyout(&mut self, open: OpenFlyout) {
        self.launcher_closes();
        if let Some(old) = self.flyout.replace(open) {
            self.break_off_in(old.flyout.hwnd.0 as isize);
            self.tip.hide();
            self.fade(old.flyout);
        }
        self.tell_open();
    }

    /// Says what of the dock's is open, and on which screen (`panels::open_here`):
    /// after each change of `flyout`.
    pub(super) fn tell_open(&self) {
        let now = self.flyout.as_ref().and_then(|f| Some((counts_as(&f.flyout.kind), self.bars.get(f.bar)?.monitor.id.as_str())));
        for what in [Open::Start, Open::Menu] {
            panels::set_open(what, now.filter(|(w, _)| *w == what).map(|(_, monitor)| monitor));
        }
    }

    /// Closes the flyout, remembering it so a click on its button right
    /// after doesn't reopen it.
    pub(super) fn close_flyout(&mut self) {
        self.launcher_closes();
        if let Some(f) = self.flyout.take() {
            self.break_off_in(f.flyout.hwnd.0 as isize);
            let was_tray = f.is_overflow();
            let bar = f.bar;
            if was_tray {
                self.tip.hide();
            }
            self.last_close = Some((f.flyout.kind.clone(), bar, now_ms()));
            self.fade(f.flyout);
            // The "^" points back into the screen.
            if was_tray && bar < self.bars.len() {
                self.redraw(bar);
            }
            self.tell_open();
        }
    }

    /// Lets a closed flyout shrink and fade before its window goes.
    fn fade(&mut self, mut f: Flyout) {
        let now = Instant::now();
        let ms = f.fade_out();
        self.fading.push((f, now + Duration::from_millis(u64::from(ms))));
        self.arm_fade(now);
    }

    /// Arms `TIMER_FADE` for the earliest closing window across flyouts, peeks and tips.
    pub(super) fn arm_fade(&self, now: Instant) {
        for b in &self.bars {
            unsafe {
                let _ = KillTimer(Some(b.hwnd), TIMER_FADE);
            }
        }
        let deadlines = self.fading.iter().map(|(_, due)| *due).chain(self.peeks_going.iter().map(|(_, due)| *due)).chain(self.tip.next_due());
        if let (Some(ms), Some(b)) = (next_fade_ms(deadlines, now), self.bars.first()) {
            unsafe {
                SetTimer(Some(b.hwnd), TIMER_FADE, ms, None);
            }
        }
    }

    /// Drops only the windows whose close animation has finished, keeping longer ones alive.
    pub(super) fn drop_faded(&mut self) {
        let now = Instant::now();
        let mut dropped_start = false;
        self.fading.retain(|(f, due)| {
            if *due <= now {
                dropped_start |= f.kind == FlyoutKind::Start;
                false
            } else {
                true
            }
        });
        self.peeks_going.retain(|(_, due)| *due > now);
        self.tip.sweep_due(now);
        self.arm_fade(now);
        // Back in its mark: a dock that only came for it goes too. No window may have
        // changed since.
        if dropped_start {
            self.refresh_hiding();
        }
    }

    /// What of the open flyout is at `at` (client px), by a name that lasts.
    fn target_in(&self, f: &OpenFlyout, at: (i32, i32)) -> Target {
        let (x, y) = f.flyout.to_dip(at.0, at.1);
        let found = match f.hit(x, y).map(|(h, _)| h) {
            Some(RowHit::Open(k)) if f.is_overflow() => f.tray.get(k).map(|ic| Target::Tray(ic.id)),
            Some(RowHit::Open(k)) if f.is_more() => f.apps.get(k).map(|key| Target::App(key.clone())),
            Some(RowHit::Open(k)) => f.rows.get(k).map(|w| Target::Window { hwnd: *w, closes: false }),
            Some(RowHit::Close(k)) => f.rows.get(k).map(|w| Target::Window { hwnd: *w, closes: true }),
            None => None,
        };
        found.unwrap_or(Target::Ground)
    }

    /// A button went down in the open flyout.
    fn on_flyout_press(&mut self, (button, again): (Button, bool), at: (i32, i32)) {
        if !self.may_press(button) {
            return;
        }
        let Some(f) = self.flyout.as_ref() else { return };
        let (window, on) = (f.flyout.hwnd.0 as isize, self.target_in(f, at));
        // Only those under "^" are in the order they are kept in.
        let what = match &on {
            Target::Tray(id) if button == Button::Left && !again && !f.all => f.tray.iter().find(|ic| ic.id == *id).map(|ic| What::Tray(order_key(ic))),
            _ => None,
        };
        let closes = match &on {
            Target::App(key) if button == Button::Middle => self.bar_groups(f.bar).iter().find(|g| g.key == *key).and_then(|g| self.would_close(g)),
            _ => None,
        };
        self.clicks.down(Press { button, window, on, at, closes, what, ..Press::default() }, again);
    }

    /// Messages for the open flyout's window.
    pub(super) fn on_flyout(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if self.flyout.as_ref().is_some_and(OpenFlyout::is_launcher) {
            return self.on_launcher(msg, wp, lp);
        }
        if let Some(press) = Button::down(msg) {
            self.on_flyout_press(press, point(lp));
        }
        if msg == WM_MOUSEMOVE && self.clicks.came_up(wp) {
            self.break_off();
        }
        let ends = Button::up(msg).zip(self.flyout.as_ref()).map(|(b, f)| (b, f.flyout.hwnd.0 as isize, self.target_in(f, point(lp)))).map(|(b, window, on)| self.clicks.up(b, window, &on));
        let overflow = self.flyout.as_ref().is_some_and(OpenFlyout::is_overflow);
        if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED)
            && let Some(f) = &mut self.flyout
        {
            f.flyout.press((msg == WM_LBUTTONDOWN).then(|| point(lp)), &self.theme);
        }
        // F10 comes as a system key; with Alt held the others do, and are no
        // concern of ours.
        if overflow && (msg == WM_KEYDOWN || (msg == WM_SYSKEYDOWN && wp.0 as u16 == VK_F10.0)) {
            return self.on_overflow_key(wp, lp).then_some(LRESULT(0));
        }
        if overflow && msg == WM_MOUSEMOVE && self.pointer_rests() {
            return Some(LRESULT(0));
        }
        let icon_at = |f: &OpenFlyout| {
            let (px, py) = point(lp);
            let (x, y) = f.flyout.to_dip(px, py);
            match f.hit(x, y) {
                Some((RowHit::Open(k), _)) => Some(k),
                _ => None,
            }
        };
        match msg {
            WM_LBUTTONDOWN if overflow => {}
            WM_MOUSEMOVE if overflow && self.clicks.now().is_some_and(|p| p.what.is_some()) => {
                let f = self.flyout.as_ref()?;
                let (hwnd, over) = (f.flyout.hwnd, icon_at(f));
                self.flyout_drag(hwnd, point(lp), over);
            }
            WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP if !matches!(ends, Some(Ends::Click(_))) => {
                if let Some(Ends::Drag(p)) = ends {
                    let how = p.ending();
                    self.end_drag(p, how);
                }
            }
            WM_CAPTURECHANGED => self.break_off_in(self.flyout.as_ref()?.flyout.hwnd.0 as isize),
            WM_CANCELMODE => {
                self.break_off_in(self.flyout.as_ref()?.flyout.hwnd.0 as isize);
                return None;
            }
            WM_TIMER if wp.0 == TIMER_DRAG => self.on_drag_timer(),
            WM_MOUSEMOVE => {
                let f = self.flyout.as_mut()?;
                let (px, py) = point(lp);
                let (x, y) = f.flyout.to_dip(px, py);
                let found = f.hit(x, y);
                let hit = found.map(|(h, _)| h);
                if !f.tracking {
                    track_leave(f.flyout.hwnd, TME_LEAVE);
                    f.tracking = true;
                }
                if hit != f.hover {
                    f.hover = hit;
                    f.flyout.show_hover(found.map(|(_, r)| r), &self.theme);
                    if overflow {
                        self.tip.hide();
                        if hit.is_some() {
                            // Hover tracking ends with each hover: armed again per icon.
                            track_leave(f.flyout.hwnd, TME_HOVER | TME_LEAVE);
                        }
                    }
                }
            }
            WM_MOUSEHOVER if overflow => self.on_overflow_hover(),
            WM_MOUSELEAVE => {
                if overflow {
                    self.tip.hide();
                }
                self.press_left(self.flyout.as_ref()?.flyout.hwnd.0 as isize);
                let f = self.flyout.as_mut()?;
                f.tracking = false;
                if f.hover.take().is_some() {
                    f.flyout.show_hover(None, &self.theme);
                }
            }
            WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP if self.flyout.as_ref().is_some_and(OpenFlyout::is_overflow) => {
                self.overflow_click(msg, lp);
            }
            WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP if self.flyout.as_ref().is_some_and(OpenFlyout::is_more) => {
                if let Some(Ends::Click(press)) = ends {
                    self.more_click(&press, lp);
                }
            }
            WM_LBUTTONUP => {
                let f = self.flyout.as_ref()?;
                let (px, py) = point(lp);
                let (x, y) = f.flyout.to_dip(px, py);
                let hit = f.hit(x, y).map(|(h, _)| h);
                match hit {
                    Some(RowHit::Open(r)) => {
                        let (h, bar) = (f.rows[r], f.bar);
                        // Activate first, while the flyout still holds the focus.
                        self.bring(h, bar);
                        self.close_flyout();
                    }
                    Some(RowHit::Close(r)) => {
                        let win = f.rows[r];
                        let _ = self.ask_to_close(win);
                    }
                    None => {}
                }
            }
            WM_CLOSE => self.on_flyout_left(),
            WM_TIMER if wp.0 == TIMER_TRAY_MENU => self.on_tray_menu_timer(),
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// `HSHELL_GETMINRECT`: a window is minimising; it animates into its
    /// app's button (or into "more"), as `button_of` picks it.
    ///
    /// Any program can send the dock this message with any number as lParam
    /// (GHSA-grp4-h77j-fgxm), and a forged one looks the same as the real one.
    /// The real one comes from Windows, which copies SHELLHOOKINFO onto this
    /// thread's stack above the running code, so a pointer anywhere else is
    /// refused before it is read or written. One that lands on the stack by
    /// luck is still only written to when it names a window of the dock's.
    pub(super) fn min_rect(&self, lp: isize) -> LRESULT {
        answer_min_rect(lp, |h| self.button_of(h))
    }

    /// Where window `h` minimises to and is restored from, on screen: its
    /// button on the dock it was just clicked on, else on the dock of its own
    /// screen, else on the first dock.
    fn button_of(&self, h: isize) -> Option<RectI> {
        let docks: Vec<&str> = self.bars.iter().map(|b| b.monitor.id.as_str()).collect();
        let i = pick_min_bar(&docks, h, self.window_monitor(h).as_deref(), self.min_bar, now_ms())?;
        let key = self.tasks.group_of(h).map(|g| self.tasks.groups()[g].key.as_str());
        let bar = &self.bars[i];
        bar.part_on_screen(min_rect_hit(&self.bar_groups(i), h, key, bar.shown_tasks())?)
    }

    /// The screen `h` is on: the one last seen while it was on screen
    /// (minimised windows are parked off-screen), else a direct lookup for one
    /// not seen yet.
    fn window_monitor(&self, h: isize) -> Option<String> {
        if let Some(id) = self.screens.get(&h) {
            return Some(id.clone());
        }
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
        // Null for a window already parked at (-32000, -32000), so pick_min_bar
        // falls back to the first dock instead of a random edge.
        let mon = unsafe { MonitorFromWindow(HWND(h as *mut _), MONITOR_DEFAULTTONULL) };
        crate::monitors::info_for(mon).map(|m| m.id)
    }

    /// Remembers where `h`'s button is before the dock minimises or restores
    /// it: Windows asks a moment later, often while the dock is still busy
    /// with the click (`min_rect_while_busy`). `bar` is the dock it was asked on.
    pub(super) fn note_button(&mut self, h: isize, bar: usize) {
        self.min_bar = Some((h, bar, now_ms()));
        MOVING.set(self.button_of(h).map(|r| (h, r)));
    }

    /// Brings window `h` forward, out of its button when it is minimised.
    pub(super) fn bring(&mut self, h: isize, bar: usize) {
        self.note_button(h, bar);
        self.comes_forward(h);
        winwatch::activate(h);
    }

    /// Minimises window `h` into its button.
    fn tuck_away(&mut self, h: isize, bar: usize) {
        self.note_button(h, bar);
        self.poke_window(h, crate::render::hopper::Poke::Dip);
        winwatch::minimize(h);
    }

    /// Whether `h` is one of our own windows (their activation isn't a
    /// window change for the dock).
    pub(super) fn is_ours(&self, h: isize) -> bool {
        self.bars.iter().any(|b| b.hwnd.0 as isize == h)
            || self.peek.as_ref().is_some_and(|p| p.hwnd.0 as isize == h)
            || self.flyout.as_ref().is_some_and(|f| f.flyout.hwnd.0 as isize == h)
            || self.fading.iter().any(|(f, _)| f.hwnd.0 as isize == h)
            || self.handoff.is_hwnd(h)
    }
}

/// Milliseconds until the earliest closing window is ready to be dropped,
/// or `None` when nothing is fading out.
fn next_fade_ms(deadlines: impl IntoIterator<Item = Instant>, now: Instant) -> Option<u32> {
    let earliest = deadlines.into_iter().min()?;
    let ms = earliest.saturating_duration_since(now).as_millis();
    Some((ms as u32).max(1))
}

/// One app in the list of those without room.
struct MoreApp {
    icon: Option<ID2D1Bitmap1>,
    name: String,
    runs: bool,
    calls: bool,
}

/// Smooth's sizes there (DIP): the icon, its name, and the line under one that runs.
const MORE_ICON: f32 = 36.0;
const MORE_TEXT: f32 = 11.5;
const MORE_DOT: (f32, f32) = (6.0, 3.0);

fn paint_more(p: &mut Painter, apps: &[MoreApp]) {
    let t = p.theme;
    for (r, a) in flyout::more_cells(apps.len()).into_iter().zip(apps) {
        let r = r.inset(2.0);
        let middle = r.x + r.w / 2.0;
        let icon = RectF { x: middle - MORE_ICON / 2.0, y: r.y + 12.0, w: MORE_ICON, h: MORE_ICON };
        match &a.icon {
            Some(b) => p.crisp_image(b, icon),
            None => crate::ui::parts::letter(p, icon, &a.name),
        }
        if a.runs {
            let (w, h) = MORE_DOT;
            p.round_rect(RectF { x: middle - w / 2.0, y: r.y + 51.0, w, h }, h / 2.0, if a.calls { t.warn() } else { t.accent });
        }
        let st = TextStyle { size: MORE_TEXT, color: t.text, align: Align::Center, ellipsis: true, ..TextStyle::default() };
        p.text(&a.name, RectF { x: r.x + 4.0, y: r.y + r.h - 26.0, w: r.w - 8.0, h: 18.0 }, &st);
    }
}

/// The number of the line for Windows' own menu, behind those of `power_lines`.
const WINDOWS_TOOLS: u32 = 100;

/// The program of a tray icon, if it may be ended: neither we nor Explorer, and
/// none that runs as administrator, which would only refuse.
fn owner_to_end(icon: &Icon) -> Option<u32> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let hwnd = super::tray::wide_handle(icon.hwnd);
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid));
    }
    let pid = to_end(&[(pid, icon.exe.as_str())], unsafe { GetCurrentProcessId() }).pop()?;
    (!winwatch::is_administrators(hwnd)).then_some(pid)
}

/// Which dock a window minimises to or restores from: the one its button was
/// just clicked on, else the dock on its screen, else the first dock.
fn pick_min_bar(bar_monitors: &[&str], hwnd: isize, window_monitor: Option<&str>, clicked: Option<(isize, usize, u64)>, now_ms: u64) -> Option<usize> {
    if bar_monitors.is_empty() {
        return None;
    }
    if let Some((clicked_hwnd, bar, at)) = clicked
        && clicked_hwnd == hwnd
        && bar < bar_monitors.len()
        && now_ms.saturating_sub(at) <= MIN_BAR_MS
    {
        return Some(bar);
    }
    if let Some(mon) = window_monitor
        && let Some(i) = bar_monitors.iter().position(|id| *id == mon)
    {
        return Some(i);
    }
    Some(0)
}

/// Which part of a dock a minimising or restoring window animates to: its
/// app's button on that dock, or "more" when the button overflowed.
fn min_rect_hit(groups: &[Group], hwnd: isize, group_key: Option<&str>, shown: usize) -> Option<BarHit> {
    let g = groups
        .iter()
        .position(|g| g.windows.contains(&hwnd))
        .or_else(|| group_key.and_then(|k| groups.iter().position(|g| g.key == k)))?;
    Some(if g < shown { BarHit::Task(g) } else { BarHit::More })
}

fn own_identity() -> &'static (String, Option<String>) {
    static OWN: std::sync::OnceLock<(String, Option<String>)> = std::sync::OnceLock::new();
    OWN.get_or_init(|| {
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        (exe, winwatch::own_aumid())
    })
}

/// Whether a dock button's pin or open window belongs to this Halong copy.
fn is_own_group(pin: Option<&PinKeys>, window: Option<&TaskWindow>, own_exe: &str, own_aumid: Option<&str>) -> bool {
    let own_win = TaskWindow { hwnd: 0, title: String::new(), aumid: own_aumid.map(str::to_string), exe: own_exe.to_string() };
    if pin.is_some_and(|p| matches_pin(&own_win, p)) {
        return true;
    }
    let own_pin = PinKeys { aumid: own_aumid.map(str::to_string), exe: (!own_exe.is_empty()).then(|| own_exe.to_string()) };
    window.is_some_and(|w| matches_pin(w, &own_pin))
}

thread_local! {
    /// The window the dock last minimised or brought forward, and its button.
    static MOVING: Cell<Option<(isize, RectI)>> = const { Cell::new(None) };
}

/// `HSHELL_GETMINRECT` while the host runs and can't be asked. Left without an
/// answer, Windows restores the window from nowhere, and Windows 10 may then
/// not draw it at all (#363).
pub(super) fn min_rect_while_busy(lp: isize) -> LRESULT {
    answer_min_rect(lp, |h| MOVING.get().filter(|(moving, _)| *moving == h).map(|(_, r)| r))
}

/// Writes where `button_of` says the window in the SHELLHOOKINFO at `lp` goes.
/// Never inlined: its frame has to lie below the caller's.
#[inline(never)]
fn answer_min_rect(lp: isize, button_of: impl FnOnce(isize) -> Option<RectI>) -> LRESULT {
    let here = 0u8;
    let (mut low, mut high) = (0usize, 0usize);
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    if !minrect_on_our_stack(lp as usize, &here as *const u8 as usize, high) {
        return LRESULT(0);
    }
    let info = lp as *mut SHELLHOOKINFO;
    // SAFETY: `info` is aligned and lies whole in the committed, live part
    // of this thread's stack (where Windows puts the real SHELLHOOKINFO),
    // so reading it cannot fault.
    let hwnd = unsafe { (*info).hwnd };
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return LRESULT(0);
    }
    let Some(r) = button_of(hwnd.0 as isize) else { return LRESULT(0) };
    unsafe {
        (*info).rc = RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
    }
    LRESULT(1)
}

/// True when a SHELLHOOKINFO at `p` is aligned and lies whole between this
/// call's own stack frame (`here`) and the top of the thread's stack (`high`).
fn minrect_on_our_stack(p: usize, here: usize, high: usize) -> bool {
    p % std::mem::align_of::<SHELLHOOKINFO>() == 0 && p > here && p.checked_add(std::mem::size_of::<SHELLHOOKINFO>()).is_some_and(|end| end <= high)
}

#[cfg(test)]
mod tests {
    #[test]
    fn start_and_search_count_as_start_and_all_else_as_a_menu() {
        use super::{FlyoutKind, Open, counts_as};
        assert_eq!(counts_as(&FlyoutKind::Start), Open::Start);
        assert_eq!([FlyoutKind::Windows("a".into()), FlyoutKind::More, FlyoutKind::TrayOverflow].map(|k| counts_as(&k)), [Open::Menu; 3]);
    }

    #[test]
    fn an_empty_bin_offers_nothing_to_empty() {
        let labels = |full| super::bin_lines(full).iter().map(|(label, ..)| *label).collect::<Vec<_>>();
        assert_eq!(labels(true), ["Open", "Empty Recycle Bin"]);
        assert_eq!(labels(false), ["Open"]);
    }

    #[test]
    fn a_window_the_dock_restores_has_its_place_while_the_dock_is_busy() {
        use crate::layout::RectI;
        use std::hint::black_box;
        use windows::Win32::UI::WindowsAndMessaging::{GetDesktopWindow, SHELLHOOKINFO};
        let (h, r) = (unsafe { GetDesktopWindow() }, RectI { left: 10, top: 20, right: 58, bottom: 68 });
        // As Windows does it: SHELLHOOKINFO further up this thread's stack.
        let ask = || {
            let mut info = SHELLHOOKINFO { hwnd: h, ..Default::default() };
            let got = super::min_rect_while_busy(black_box(&mut info) as *mut _ as isize).0;
            let rc = black_box(&info).rc;
            (got, (rc.left, rc.top, rc.right, rc.bottom))
        };
        assert_eq!(ask(), (0, (0, 0, 0, 0)), "nothing moves");
        super::MOVING.set(Some((h.0 as isize, r)));
        assert_eq!(ask(), (1, (10, 20, 58, 68)));
        super::MOVING.set(Some((h.0 as isize + 1, r)));
        assert_eq!(ask(), (0, (0, 0, 0, 0)), "another window's place");
    }

    #[test]
    fn a_minimise_rectangle_is_only_written_on_the_stack_windows_gave_it() {
        use super::minrect_on_our_stack as ok;
        let size = std::mem::size_of::<windows::Win32::UI::WindowsAndMessaging::SHELLHOOKINFO>();
        let (here, high) = (0x1000_0000usize, 0x1010_0000usize);
        assert!(ok(here + 0x400, here, high));
        assert!(ok(high - size, here, high));
        // Below the running code, past the top, cut off at the top, misaligned, and zero.
        assert!(!ok(here - 0x400, here, high));
        assert!(!ok(high, here, high));
        assert!(!ok(high - size + 8, here, high));
        assert!(!ok(here + 0x401, here, high));
        assert!(!ok(0, here, high));
        assert!(!ok(usize::MAX - 7, here, high));
    }

    #[test]
    fn a_web_app_opens_as_itself_and_not_its_browser() {
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let win = |aumid: Option<&str>| TaskWindow { hwnd: 1, title: String::new(), aumid: aumid.map(String::from), exe: chrome.into() };
        assert_eq!(window_launch(&win(Some("Chrome._crx_abcdefghijklmnop"))), Some(r"shell:AppsFolder\Chrome._crx_abcdefghijklmnop".to_string()));
        assert_eq!(window_launch(&win(Some("Chrome"))), Some(chrome.to_string()));
        assert_eq!(window_launch(&win(None)), Some(chrome.to_string()));
    }

    use super::*;

    #[test]
    fn our_own_windows_take_the_icon_from_our_program() {
        let own = r"E:\app\halong.exe";
        let pkg = r"shell:AppsFolder\Halong!App".to_string();
        // Someone else's app: pin, then its app id, then its program.
        assert_eq!(
            icon_order(Some("pin".into()), Some(pkg.clone()), r"C:\x.exe", own, None, None),
            ["pin".to_string(), pkg.clone(), r"C:\x.exe".to_string()]
        );
        // Ours (any letter case): the program first.
        assert_eq!(icon_order(None, Some(pkg), r"e:\APP\Halong.exe", own, None, None)[0], r"e:\APP\Halong.exe");
    }

    #[test]
    fn a_window_icon_is_used_when_the_program_has_none_or_the_app_picked_its_own() {
        // (program has an icon, app names itself with an id, window's icon differs)
        assert!(uses_window_icon(false, false, false), "Avalonia apps (#49)");
        assert!(uses_window_icon(true, false, true), "a custom or web app icon (#63)");
        assert!(!uses_window_icon(true, false, false), "the program's own is sharper");
        assert!(!uses_window_icon(true, true, true), "packaged apps and browsers keep their id's icon");
    }

    #[test]
    fn a_custom_window_icon_comes_after_the_pin_and_before_the_program() {
        // As Windows' taskbar: a pinned app keeps its pin's icon (#63).
        let own = r"E:\app\halong.exe";
        let v = icon_order(Some("pin".into()), Some("entry".into()), r"C:\files.exe", own, None, Some("window:7:9".into()));
        assert_eq!(v, ["pin", "window:7:9", "entry", r"C:\files.exe"]);
        let v = icon_order(None, Some("entry".into()), r"C:\files.exe", own, None, Some("window:7:9".into()));
        assert_eq!(v[0], "window:7:9");
    }

    #[test]
    fn an_app_whose_program_has_no_icon_shows_its_windows_own() {
        // Avalonia apps set their icon on the window only (#49).
        let own = r"E:\app\halong.exe";
        let v = icon_order(Some("pin".into()), Some("entry".into()), r"C:\game.exe", own, Some("window:7".into()), None);
        assert_eq!(v, ["window:7", "pin", "entry", r"C:\game.exe"]);
    }

    #[test]
    fn an_apps_menu_offers_pinning_and_closing_what_is_open() {
        let menu = |pinned, windows| task_lines(Facts { pinned, windows, ..Facts::default() });
        assert_eq!(menu(false, 0), [Some(TaskLine::Pin)]);
        assert_eq!(menu(true, 1), [Some(TaskLine::Unpin), None, Some(TaskLine::CloseOne)]);
        assert_eq!(menu(false, 3), [Some(TaskLine::Pin), None, Some(TaskLine::CloseAll)]);
        assert_eq!((TaskLine::Unpin.label(), TaskLine::CloseAll.label()), ("Unpin from taskbar", "Close all windows"));
    }

    #[test]
    fn end_task_is_offered_only_when_windows_offers_it_and_something_runs() {
        let menu = |windows| task_lines(Facts { windows, end_task: true, ..Facts::default() });
        assert_eq!(menu(1), [Some(TaskLine::Pin), None, Some(TaskLine::CloseOne), Some(TaskLine::EndTask)]);
        assert_eq!(menu(0), [Some(TaskLine::Pin)], "nothing running to end");
        assert_eq!(TaskLine::EndTask.label(), "End task");
    }

    #[test]
    fn an_apps_menu_has_three_parts_and_offers_only_what_can_be_done() {
        use TaskLine::*;
        let all = Facts { admin: true, place: true, pinned: true, named: true, own_icon: false, windows: 1, end_task: false };
        assert_eq!(task_lines(all), [Some(Admin), Some(Reveal), None, Some(Unpin), Some(ChangeIcon), Some(Hide), None, Some(CloseOne)]);
        assert_eq!(task_lines(Facts { own_icon: true, admin: false, ..all })[..4], [Some(Reveal), None, Some(Unpin), Some(OwnIcon)]);
        let nameless = task_lines(Facts { named: false, place: false, admin: false, ..all });
        assert_eq!(nameless, [Some(Unpin), None, Some(CloseOne)], "nothing could be kept about it, and no line comes first");
        assert!(is_named("spotify") && is_named(r"c:\a\b.exe") && !is_named("hwnd:12") && !is_named("pin:3"));
    }

    #[test]
    fn a_tray_icons_menu_puts_it_on_the_other_side_and_can_end_its_program() {
        let menu = |shown, pid| tray_lines(shown, pid, "chat.exe|7").into_iter().map(|(label, _, cmd)| (label, cmd)).collect::<Vec<_>>();
        assert_eq!(menu(true, None), [("Put under ^", MenuCmd::PlaceTray("chat.exe|7".into(), false))]);
        assert_eq!(menu(false, Some(12)), [("Keep on the dock", MenuCmd::PlaceTray("chat.exe|7".into(), true)), ("End task", MenuCmd::EndPid(12))]);
    }

    #[test]
    fn each_line_of_a_menu_does_what_stands_in_it() {
        let mut m = DockMenu::default();
        m.says(Line::heading("Recent"));
        m.item('a', "One", MenuCmd::OpenBin);
        m.rule();
        m.bad('b', "Two", MenuCmd::EmptyBin);
        let ids: Vec<(u32, bool)> = m.lines.iter().flatten().map(|l| (l.id, l.bad)).collect();
        assert_eq!((ids, m.cmds), (vec![(0, false), (1, false), (2, true)], vec![MenuCmd::OpenBin, MenuCmd::EmptyBin]));
        assert!(TaskLine::EndTask.is_bad() && !TaskLine::CloseAll.is_bad());
    }

    /// An app's menu, the dock's own, Start's and a tray icon's, in English and
    /// Vietnamese. Run: NP_SHOTS=<folder> cargo test picture_menus -- --ignored --test-threads=1
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_menus() {
        use super::super::peek::pictures;
        use crate::config::Rgba;
        use crate::i18n::{Lang, set};
        use crate::ui::painter::shot;
        for (lang, code) in [(Lang::En, "en"), (Lang::Vi, "vi")] {
            set(lang);
            for (name, theme) in pictures::themes() {
                let facts = Facts { admin: true, place: true, pinned: false, named: true, own_icon: false, windows: 2, end_task: true };
                let add = |m: &mut DockMenu, (label, glyph, cmd): (&str, char, MenuCmd), bad: bool| if bad { m.bad(glyph, tr(label), cmd) } else { m.item(glyph, tr(label), cmd) };
                let app = |p: &mut Painter| {
                    let icon = shot::app_icon(p, 32, '\u{E774}', Rgba(0x3B, 0x82, 0xF6, 0xFF));
                    let mut m = DockMenu::default();
                    m.says(Line::heading(section_title("Recent")));
                    m.put(Line::new(0, None, "A page with quite a long title of its own that is cut").picture(Some(icon.clone())).cut(), MenuCmd::Nothing);
                    m.rule();
                    m.put(Line::new(0, None, "Browser").picture(Some(icon)), MenuCmd::Nothing);
                    for l in task_lines(facts) {
                        match l {
                            Some(l) => add(&mut m, (l.label(), l.glyph(), MenuCmd::Nothing), l.is_bad()),
                            None => m.rule(),
                        }
                    }
                    m.lines
                };
                let dock = |_: &mut Painter| {
                    let mut m = DockMenu::default();
                    for l in dock_lines(false, true, true, false) {
                        match l {
                            Some(l) => add(&mut m, (l.label(), l.glyph(), MenuCmd::Nothing), l == DockLine::RestartExplorer),
                            None => m.rule(),
                        }
                    }
                    m.lines
                };
                let question = |_: &mut Painter| {
                    let mut m = DockMenu::default();
                    m.says(Line::question(tr("Restart Explorer? Open folders will close.")));
                    m.rule();
                    m.bad(GLYPH_REFRESH, tr("Restart Explorer"), MenuCmd::Nothing);
                    m.item(GLYPH_CLOSE, tr("Cancel"), MenuCmd::Nothing);
                    m.lines
                };
                let start = |_: &mut Painter| {
                    let mut v = menu::power_lines(super::super::launcher::power::Can { sleep: true, standby: false, hibernate: true });
                    v.extend([None, Some(Line::new(WINDOWS_TOOLS, GLYPH_TOOLS, tr("Windows tools")))]);
                    v
                };
                let lang = |_: &mut Painter| {
                    let mut m = DockMenu::default();
                    for (label, on) in [("English (United States)", false), ("Ti\u{1EBF}ng Vi\u{1EC7}t (Vi\u{1EC7}t Nam)", true)] {
                        m.put(Line::new(0, None, label).on(on), MenuCmd::Nothing);
                    }
                    m.lines
                };
                type Make<'a> = &'a dyn Fn(&mut Painter) -> Lines;
                let all: [(&str, Make, Option<usize>, Option<usize>); 6] = [("app", &app, Some(4), None), ("dock", &dock, None, None), ("question", &question, Some(2), None), ("start", &start, Some(0), None), ("start-asked", &start, Some(5), Some(5)), ("lang", &lang, None, None)];
                for (what, make, lit, asked) in all {
                    let back: &dyn Fn(&mut Painter, RectF, f32) = &|p, r, radius| pictures::glass(p, r, radius);
                    let mut size = (0.0, 0.0);
                    shot::drawn(&shot::device(), (8, 8), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
                        let lines = make(p);
                        size = menu::sample(p, lines, None, None, back);
                    });
                    shot::take(&format!("menu-{what}-{code}-{name}"), size.0 as u32, size.1 as u32, |p| {
                        let p = &mut shot::as_if(p, &theme);
                        let lines = make(p);
                        menu::sample(p, lines, lit, asked, back);
                    });
                }
                // The apps without room.
                let (w, h) = flyout::more_size(7);
                shot::take(&format!("more-{code}-{name}"), w as u32, h as u32, |p| {
                    let p = &mut shot::as_if(p, &theme);
                    pictures::glass(p, RectF { x: 0.0, y: 0.0, w, h }, 24.0);
                    let apps: Vec<MoreApp> = (0..7)
                        .map(|i| MoreApp {
                            icon: (i != 6).then(|| shot::app_icon(p, 72, ['\u{E8B7}', '\u{E774}', '\u{E715}', '\u{E8D6}', '\u{E91B}', '\u{E70B}', 'x'][i], Rgba(0x3B, 0x82, 0xF6, 0xFF))),
                            name: ["Explorer", "Browser", "Mail", "Music", "Pictures with a long name", "Notes", "Zed"][i].into(),
                            runs: i % 2 == 0,
                            calls: i == 2,
                        })
                        .collect();
                    paint_more(p, &apps);
                    let c = theme.glow();
                    p.round_rect(flyout::more_cells(7)[1].inset(2.0), 14.0, c);
                });
            }
        }
        set(Lang::En);
    }

    #[test]
    fn the_dock_menu_leads_to_settings_and_what_is_windows_own() {
        let lines = dock_lines(false, true, true, false);
        assert_eq!(lines[..5], [Some(DockLine::Settings), Some(DockLine::OnTheDock), None, Some(DockLine::TaskManager), Some(DockLine::RestartExplorer)]);
        assert_eq!(DockLine::TaskManager.label(), "Task Manager");
        assert!(matches!(DockLine::TaskManager.cmd(), MenuCmd::Start(ref e) if e == "taskmgr.exe"));
        // Nothing closes every folder without a question.
        assert_eq!(DockLine::RestartExplorer.cmd(), MenuCmd::AskExplorer);
        // A ready update comes first.
        assert_eq!(dock_lines(false, true, true, true)[..3], [Some(DockLine::Update), None, Some(DockLine::Settings)]);
        let MenuCmd::Page(page) = DockLine::OnTheDock.cmd() else { panic!("not a page") };
        assert!(crate::settings::pages::pages().iter().any(|p| p.title == page), "{page}");
    }

    #[test]
    fn the_dock_menu_keeps_our_commands_for_a_hidden_tray_icon() {
        let has = |v: &[Option<DockLine>], l| v.contains(&Some(l));
        // No update ready, notch showing, auto-hide on, our bar replacing Windows'.
        let lines = dock_lines(false, true, true, false);
        assert!(has(&lines, DockLine::Pause(false)) && has(&lines, DockLine::Autohide(false)) && has(&lines, DockLine::WindowsTaskbar));
        // A paused notch offers to show again; Windows' taskbar is offered only while ours replaces it.
        let lines = dock_lines(true, false, false, true);
        assert!(has(&lines, DockLine::Pause(true)) && has(&lines, DockLine::Autohide(true)) && !has(&lines, DockLine::WindowsTaskbar));
        assert_eq!((DockLine::Pause(true).label(), DockLine::Pause(false).label()), ("Show notch", "Pause notch"));
        // Settings, Restart and Quit are always there, Restart and Quit last.
        assert_eq!(lines[lines.len() - 2..], [Some(DockLine::Restart), Some(DockLine::Quit)]);
        assert!(!lines.windows(2).any(|w| w[0].is_none() && w[1].is_none()));
    }

    #[test]
    fn end_task_never_ends_us_or_explorer_and_ends_each_program_once() {
        let running = [(10, "C:\\A\\app.exe"), (10, "C:\\A\\app.exe"), (11, "C:\\A\\app.exe"), (7, "C:\\Windows\\Explorer.EXE"), (5, "E:\\pp\\halong.exe")];
        assert_eq!(to_end(&running, 5), [10, 11]);
    }

    #[test]
    fn our_own_pin_or_window_is_recognised() {
        let own_exe = r"C:\Users\me\AppData\Local\Programs\Halong\halong.exe";
        let store_id = "Halong.Personal_abc!Halong";
        let exe_pin = PinKeys { aumid: None, exe: Some(own_exe.to_ascii_uppercase()) };
        let store_pin = PinKeys { aumid: Some(store_id.into()), exe: None };
        let other_pin = PinKeys { aumid: None, exe: Some(r"C:\Windows\notepad.exe".into()) };

        assert!(is_own_group(Some(&exe_pin), None, own_exe, None));
        assert!(is_own_group(Some(&store_pin), None, own_exe, Some(store_id)));
        assert!(!is_own_group(Some(&other_pin), None, own_exe, Some(store_id)));

        let own_win = TaskWindow { hwnd: 1, title: "Halong Settings".into(), aumid: None, exe: own_exe.into() };
        let other_win = TaskWindow { hwnd: 2, title: "Notepad".into(), aumid: None, exe: r"C:\Windows\notepad.exe".into() };
        assert!(is_own_group(None, Some(&own_win), own_exe, None));
        assert!(!is_own_group(None, Some(&other_win), own_exe, None));
    }

    #[test]
    fn a_minimising_window_picks_the_dock_on_its_own_screen() {
        let bars = [r"\\.\DISPLAY1", r"\\.\DISPLAY2"];
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY2"), None, 5000), Some(1));
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY1"), None, 5000), Some(0));
    }

    #[test]
    fn a_recent_dock_click_steers_the_minimise_animation_to_that_dock() {
        let bars = [r"\\.\DISPLAY1", r"\\.\DISPLAY2"];
        // Window lives on monitor 1, but its button was clicked on monitor 2's dock.
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY1"), Some((10, 1, 4000)), 4500), Some(1));
        // Another window isn't steered by that click.
        assert_eq!(pick_min_bar(&bars, 20, Some(r"\\.\DISPLAY1"), Some((10, 1, 4000)), 4500), Some(0));
        // An expired click falls back to the window's own screen.
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY1"), Some((10, 1, 4000)), 4000 + MIN_BAR_MS + 1), Some(0));
        // A stale bar index past the end of the current bars is ignored.
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY2"), Some((10, 3, 4000)), 4500), Some(1));
    }

    #[test]
    fn a_window_on_a_screen_without_a_dock_falls_back_to_the_first_dock() {
        let primary_only = [r"\\.\DISPLAY1"];
        assert_eq!(pick_min_bar(&primary_only, 10, Some(r"\\.\DISPLAY2"), None, 5000), Some(0));
        assert_eq!(pick_min_bar(&primary_only, 10, None, None, 5000), Some(0));
        assert_eq!(pick_min_bar(&[], 10, Some(r"\\.\DISPLAY1"), None, 5000), None);
    }

    #[test]
    fn min_rect_uses_each_docks_own_button_index_and_more_when_overflowed() {
        let grp = |key: &str, pin, windows: &[isize]| Group { key: key.into(), pin, windows: windows.to_vec(), flashing: false };
        // Global list: PinA (0), PinB (1), AppOnMon1 (2), AppOnMon2 (3).
        let all = [grp("pin_a", Some(0), &[]), grp("pin_b", Some(1), &[30]), grp("mon1_app", None, &[10]), grp("mon2_app", None, &[20])];
        // apps = "screen" on monitor 2: PinA (0), PinB (1), AppOnMon2 (2) — index 2, not 3.
        let screen_mon2 = tasks::on_screen(&all, true, |w| matches!(w, 20 | 30));
        assert_eq!(min_rect_hit(&screen_mon2, 20, Some("mon2_app"), 5), Some(BarHit::Task(2)));
        assert_eq!(min_rect_hit(&screen_mon2, 20, Some("mon2_app"), 2), Some(BarHit::More));
        // apps = "open" on monitor 2: PinB (0), AppOnMon2 (1) — indices 0 and 1, not 1 and 3.
        let open_mon2 = tasks::on_screen(&all, false, |w| matches!(w, 20 | 30));
        assert_eq!(min_rect_hit(&open_mon2, 30, Some("pin_b"), 5), Some(BarHit::Task(0)));
        assert_eq!(min_rect_hit(&open_mon2, 20, Some("mon2_app"), 5), Some(BarHit::Task(1)));
        // A pinned app on another screen still matches its pin on a fallback dock via group key.
        let screen_mon1 = tasks::on_screen(&all, true, |w| w == 10);
        assert_eq!(min_rect_hit(&screen_mon1, 30, Some("pin_b"), 5), Some(BarHit::Task(1)));
        // An unpinned window absent from the dock returns None.
        assert_eq!(min_rect_hit(&screen_mon1, 20, Some("mon2_app"), 5), None);
    }

    #[test]
    fn fade_timer_picks_earliest_deadline_without_dropping_longer_closes_early() {
        let t0 = Instant::now();
        assert_eq!(next_fade_ms([], t0), None);
        let tip = t0 + Duration::from_millis(170);
        let start = t0 + Duration::from_millis(280);
        assert_eq!(next_fade_ms([start, tip], t0), Some(170));
        // Once the tip is due at t0 + 170ms, Start still has 110ms left.
        let t1 = t0 + Duration::from_millis(170);
        let remaining: Vec<Instant> = [start, tip].into_iter().filter(|due| *due > t1).collect();
        assert_eq!(remaining, vec![start]);
        assert_eq!(next_fade_ms(remaining, t1), Some(110));
        // Already-expired deadline clamps to 1ms so SetTimer stays valid.
        assert_eq!(next_fade_ms([t0], t1), Some(1));
    }
}
