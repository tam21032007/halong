//! Cross-thread events delivered to the UI thread.
//!
//! Background threads and WinRT callbacks call `EventSender::send`. The event
//! goes into a channel and the overlay window gets `WM_APP_EVENT`, so the UI
//! thread drains the channel inside its normal message loop (no polling).

use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to the overlay window when events are waiting in the channel.
pub const WM_APP_EVENT: u32 = WM_APP + 1;
/// Posted by a second instance to ask the running one to show itself.
pub const WM_APP_SHOW: u32 = WM_APP + 2;
/// Tray icon callback message.
pub const WM_APP_TRAY: u32 = WM_APP + 3;
/// Posted when a compositor shrink animation finishes.
pub const WM_APP_ANIM_DONE: u32 = WM_APP + 4;
/// Posted by the WinEvent hook when the foreground window changes or moves.
pub const WM_APP_FOREGROUND: u32 = WM_APP + 5;
/// A window was cloaked or uncloaked (its handle in wParam), for the taskbar.
pub const WM_APP_TASKS: u32 = WM_APP + 7;

/// Win and a digit (app number from 0 in wParam; 1 in lParam: a new window).
pub const WM_APP_NUMBER: u32 = WM_APP + 8;

/// For the file preview: a `preview::Signal` in wParam.
pub const WM_APP_PREVIEW: u32 = WM_APP + 9;

/// From the screenshot picker: a `tools::picker::Signal` in wParam.
pub const WM_APP_PICKER: u32 = WM_APP + 10;

/// End the app (once nothing of it is running any more).
pub const WM_APP_QUIT: u32 = WM_APP + 11;
/// Windows' news for a dock registered as an app bar.
pub const WM_APP_APPBAR: u32 = WM_APP + 12;
/// Windows' own taskbar pins changed (#30).
pub const WM_APP_PINS: u32 = WM_APP + 13;
/// The network connection changed, for the dock's network button.
pub const WM_APP_NET: u32 = WM_APP + 14;
/// The display's next frame, while something glides (`ui::glide::Frames`).
pub const WM_APP_FRAME: u32 = WM_APP + 15;
/// Drawing failed because the graphics device is gone (#189).
pub const WM_APP_GPU_LOST: u32 = WM_APP + 16;
/// Something came into the Recycle Bin or left it (#364).
pub const WM_APP_BIN: u32 = WM_APP + 17;
/// Whether the Recycle Bin has anything in it (wParam).
pub const WM_APP_BIN_FULL: u32 = WM_APP + 18;
/// The Windows key or Win+S, for the dock's own Start or Search (wParam).
pub const WM_APP_LAUNCHER: u32 = WM_APP + 19;
/// For our own Alt+Tab: a `switcher::keys::Says` in wParam.
pub const WM_APP_SWITCH: u32 = WM_APP + 20;
/// Another program's window came to the front, or one of ours did.
pub const WM_APP_FRONT: u32 = WM_APP + 21;
/// Esc, while something is dragged along the dock (the number of that press in wParam).
pub const WM_APP_LET_GO: u32 = WM_APP + 22;
/// Win+T: the keyboard goes along the dock's apps.
pub const WM_APP_RING: u32 = WM_APP + 23;
/// To the thread of the Windows keys' hook: puts it in place once more.
pub const WM_APP_HOOK_AGAIN: u32 = WM_APP + 24;
// The next free one is WM_APP + 25. A message posted while the App is busy (a
// menu, a drag) is lost; what must arrive is an `AppEvent` (`EventSender`).

#[derive(Debug)]
pub enum AppEvent {
    ConfigChanged,
    /// A bar along a screen edge took, moved or gave back its space.
    WorkArea,

    /// config.toml failed to parse; the last good config stays active.
    ConfigError(crate::config::ConfigError),
    /// Master volume changed (0..=1).
    Volume { level: f32, muted: bool, popup: bool },
    MicMuted(bool),
    CapsLock(bool),
    Brightness(u8),
    BluetoothConnected { name: String, battery: Option<u8> },
    /// A Bluetooth device that was connected went away (#74).
    BluetoothDisconnected { name: String },
    /// The Wi-Fi network `name` was joined, or left (#74).
    WifiChanged { name: String, connected: bool },
    /// The default audio device changed; re-bind volume watchers.
    AudioDeviceChanged,
    /// The media session to show changed (None: nothing is playing anywhere).
    Media(Option<crate::music::MediaSnapshot>),
    /// Lyrics for (title, artist); empty when none were found.
    Lyrics { key: (String, String), lines: Vec<crate::music::lyrics::LyricLine> },
    /// The weather in the town that was typed, or why there is none.
    Weather { answer: Result<crate::widgets::weather::Report, crate::widgets::weather::Trouble> },
    /// What the places called `asked` are called in full, to choose from.
    Places { asked: String, names: Vec<String> },
    /// The wait for this run of the timer is over.
    TimerEnded(u64),
    /// A reminder's time has come.
    ReminderDue,
    /// The followed calendars were fetched again.
    CalendarsChanged,
    /// A calendar event starts soon (local minutes).
    EventSoon { what: String, at: i64 },
    Wallpaper(crate::wallpaper::News),
    /// The desktop's picture, small, for the dock's gauge.
    DockPicture(std::sync::Arc<crate::wallpaper::Pixels>),
    /// Icons for the dock's buttons, read in the background.
    DockIcons(std::sync::Arc<crate::taskbar::icon_cache::Read>),
    /// The colours taken from the desktop's picture are others now.
    WallpaperColours,
    /// It was blurred, for glass that shows it (`wallpaper::behind`).
    WallpaperBehind,
    /// Time to see whether there is a new picture of the day.
    DailyWallpaper,
    /// A task manager sample (only while the task manager panel is open).
    TaskSample(crate::taskmgr::sampler::SystemSample),
    /// Read for the Screen time tab.
    ScreenTime(crate::screentime::News),
    /// The Windows clipboard changed (`clipboard::reader` reads it).
    ClipboardChanged,
    /// Every notification Windows currently holds.
    Notifications(Vec<crate::notifications::store::NotifItem>),
    /// Whether Windows allowed reading notifications.
    NotificationAccess(bool),
    /// Whether the program of a message that was clicked has been told of it.
    NotificationTold { key: crate::notifications::store::Key, handed: crate::notifications::activator::Handed },
    /// Windows shows a message in its corner: there is a new one. The number is
    /// that banner's turn.
    BannerCame(u64),
    /// The list was read to its end for the banner of this turn, and what was new
    /// in it was sent before.
    BannerRead(u64),
    /// An app's picture, read for its notifications.
    AppIcon { aumid: String, size: (u32, u32), pixels: Vec<u8> },
    /// Quick Controls state (only while that tab is open).
    Controls(crate::controls::service::ControlsState),
    /// A command picked from the dock's own menu (as from the tray icon's).
    Run(crate::window::tray::TrayCommand),
    /// The dock's battery was clicked: open the notch's Quick Controls.
    OpenControls,
    /// Found by the Search tab's background threads.
    Search(crate::search::News),
    /// The same for the dock's own Search and Start.
    DockSearch(crate::search::News),
    /// Something was opened from them, or Esc was pressed: they close.
    CloseDockSearch,
    /// A file was loaded for the preview.
    Preview(crate::preview::News),
    /// For the Tools tab.
    Tool(crate::tools::News),
    Shelf(crate::shelf::News),
    /// Take a screenshot once the island is out of the way: of the whole
    /// screen, or of what is picked.
    Screenshot { whole: bool },
    /// The open tab is done (something was opened from it).
    CloseIsland,
    /// What looking for an update has found.
    Update(crate::update::Status),
    /// Notifications were set up from their tab, or not.
    Identity(crate::setup::identity::Outcome),
    /// An app added, changed or removed a tray icon.
    TrayChanged,

    // From here on: what the parts taken over from Smooth say to each other.
    /// Other numbers of the AI plans (`ai::limits::plans`).
    LimitsChanged,
    /// A limit of the plan `name` is nearly used up, or free again (`back`).
    /// `left`: per cent.
    LimitNews { name: String, window: String, back: bool, left: f32 },
    /// The agents in T3 Code, whenever one of them has changed.
    Agents(Vec<smooth_core::agents::Agent>),
    /// One of them is done, or waits for an answer (`waits`).
    AgentNews { title: String, detail: String, thread: String, waits: bool },
    /// How high the bars beside the music stand (0..=1), 30 times a second.
    Levels,
    /// Which apps use the microphone and the camera.
    InUse(crate::controls::in_use::InUse),
    /// What was copied, read in the background.
    Clipped(Box<crate::clipboard::reader::News>),
    /// Into the clipboard's history, though we wrote it ourselves or nobody
    /// copied it: a colour, a text dropped on the island. `code_from`: it is a
    /// login code in a message from there.
    ClipAdd { text: String, code_from: Option<String> },
    /// A text is dragged over the island.
    ClipOver,
    /// Paste into this window (raw HWND) once it is in front again. 0: nowhere,
    /// so it only says that something was copied.
    PasteInto { to: isize },
    /// Pick a colour from the screen once the island is out of the way.
    PickColour,
    /// Start the timer (`focus`: and keep it quiet meanwhile), or stop it.
    StartTimer { ms: u64, focus: bool },
    StopTimer,
    /// One of Windows' keys that opens ours instead (`[keys]`).
    Key(crate::taskbar::numkeys::Ask),
    /// Open the island on a tab, or close it when it is open there.
    OpenTab(crate::panels::PanelId),
    /// The dock's limits were clicked.
    OpenLimits,
    /// Search is about to open something: the dock gives its window the keyboard.
    /// `app`: the app it is, as an entry of the dock's pins; its icon hops.
    Opening { app: Option<String> },
    /// Other players are there, or can do other things (`music::session::players`).
    Players,
    /// Lock the PC, turn it off and so on.
    Power(crate::taskbar::launcher::power::Power),
    /// The app `entry` (as a pin) was taken off this PC, or why it wasn't.
    AppGone { entry: String, name: String, error: Option<String> },
    /// The drive Windows is on, in bytes; how busy it is (0..=1), when asked for.
    DockDisk { free: u64, total: u64, busy: Option<f32> },
    /// An icon was picked for the app with this button.
    DockIcon { key: String, path: String },
    /// Where Windows' taskbar is, said too late for the dock's start.
    DockSide(Option<crate::taskbar::geometry::Side>),
    /// The dock is to start, but Smooth is still running (`setup::smooth`).
    SmoothRuns,
    /// Smooth has ended, or come: whose the taskbar is now is looked at anew.
    SmoothChanged,
    /// An island of the dock was clicked: what it opens is to grow out of it.
    /// `bar`: the dock's window (raw HWND); `from`: the island (px on the screen).
    DockPanel { what: crate::panels::DockShows, bar: isize, from: crate::layout::RectI, monitor: String },
    /// Something was chosen in a menu of ours (`ui::menu`): whose, and what.
    Picked { of: crate::ui::menu::Of, id: u32 },
    /// A picture that flew across the screen has arrived (`render::flight`).
    Landed,
    /// The settings as they would be, while a slider is dragged: shown, not kept.
    TryConfig(Box<crate::config::Config>),
    /// A large window of ours (Settings) has closed: what it took can go back.
    WindowGone,
    /// What was shown lately has left memory behind (`render::device::has_grown`).
    MemoryGrown,
    /// Whose PC this is (`home::hello`).
    Named(String),
    /// What `user` does on GitHub.
    GitHub { user: String, answer: Result<crate::widgets::github::Activity, crate::widgets::github::Trouble> },
}

/// Cloneable, thread-safe handle for sending events to the UI thread.
#[derive(Clone)]
pub struct EventSender {
    tx: Sender<AppEvent>,
    /// Raw HWND value; HWND itself isn't `Send`.
    hwnd: isize,
}

impl EventSender {
    pub fn new(hwnd: HWND) -> (EventSender, Receiver<AppEvent>) {
        let (tx, rx) = channel();
        (EventSender { tx, hwnd: hwnd.0 as isize }, rx)
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    pub fn send(&self, e: AppEvent) {
        if self.tx.send(e).is_ok() {
            // If posting fails the window is gone and the app is shutting down.
            unsafe {
                let _ = PostMessageW(Some(self.hwnd()), WM_APP_EVENT, WPARAM(0), LPARAM(0));
            }
        }
    }
}
