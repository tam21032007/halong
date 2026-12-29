#![windows_subsystem = "windows"]

#[macro_use]
mod i18n;
mod access;
mod ai;
mod app;
mod autostart;
mod backup;
mod calendar;
mod clipboard;
mod controls;
mod crash;
mod notes;
mod notifications;
mod config;
mod events;
mod home;
mod kept;
mod launch;
mod layout;
mod leave;
mod log;
mod monitors;
mod music;
mod net;
mod panels;
mod settings;
mod shelf;
mod setup;
mod sqlite;
mod store;
mod support;
mod switcher;
mod taskbar;
mod popups;
mod presence;
mod preview;
mod render;
mod screentime;
mod search;
mod taskmgr;
mod todo;
mod tools;
mod trial;
mod ui;
mod update;
mod wallpaper;
mod welcome;
mod widgets;
mod window;
mod winver;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, FindWindowW, GetMessageW, MSG, PostMessageW, TranslateMessage};
use windows::System::DispatcherQueueController;
use windows::core::Result;

/// What the program is called, wherever code puts the words together. In the
/// texts of `i18n` it is written out, as a key has to be one literal; the name
/// in lower case (the exe, the package) is `CARGO_PKG_NAME`.
pub const NAME: &str = "Halong";

/// The mutex the running copy holds: there is only one of them. It has the name
/// PixelPerch 1.4.2 gave it, as window classes have (docs/DECISIONS.md, "Names"):
/// so that program and this one never run at the same time.
pub const ONLY_ONE: &str = r"Local\PixelPerch.Personal.SingleInstance";

fn main() {
    let done = run().inspect_err(|e| log::debug(&format!("fatal: {e}")));
    // Not by returning: see there.
    leave::now(i32::from(done.is_err()));
}

/// What windows with glass need on their thread. Keep it while they are there.
pub fn ui_thread() -> Result<DispatcherQueueController> {
    unsafe {
        // Tests have one such thread after the other. With the last of them
        // Windows would unload what the next one still knows the address of.
        #[cfg(test)]
        {
            static STAYS: std::sync::Once = std::sync::Once::new();
            STAYS.call_once(|| {
                let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
            });
        }
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        // Drag-out of clipboard items needs OLE on the UI thread.
        windows::Win32::System::Ole::OleInitialize(None)?;
        // The compositor needs a DispatcherQueue on this (UI) thread.
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
    }
}

fn run() -> Result<()> {
    // Before anything else: going on would be as the installed copy, with its
    // keys, its data and its place at sign-in.
    if let Some(home) = trial::unusable() {
        log::debug(&format!("NP_HOME is no whole path, so nothing is started: {}", home.display()));
        leave::now(1);
    }
    // `halong.exe --settings` opens the Settings window.
    let args: Vec<String> = std::env::args().collect();
    // `halong.exe --watchdog <pid>` restores Windows' taskbar if that
    // process dies while it is hidden. Not a second instance of the app.
    if let Some(job) = taskbar::watchdog::job(&args) {
        leave::now(taskbar::watchdog::run(job) as i32);
    }
    // `halong.exe --icons` reads icons for the app that started it.
    if taskbar::icon_helper::is_helper(&args) {
        taskbar::icon_helper::run();
        return Ok(());
    }
    // `halong.exe --fetch` reads web pages for it.
    if net::helper::is_helper(&args) {
        net::helper::run();
        return Ok(());
    }
    // `halong.exe --claude-statusline` is asked by Claude Code.
    if ai::claude_line::asked(&args) {
        ai::claude_line::run();
        return Ok(());
    }
    // `halong.exe --quit` and `--restore`, for scripts and for the day
    // there is no taskbar.
    if let Some(order) = setup::orders::asked(&args) {
        leave::now(setup::orders::run(order));
    }
    // The words' language, for the setup window too.
    i18n::apply(&app::load_startup_config().0.general.language);
    // Installing, updating, removing.
    let exe = std::env::current_exe().unwrap_or_default();
    let args = &args[1.min(args.len())..];
    if let Some(job) = setup::job(&exe, args) {
        // Setting up is about the installed copy, never about one for trying.
        if trial::on() {
            log::debug("NP_HOME is set: nothing is installed or removed");
            leave::now(1);
        }
        leave::now(setup::run(job));
    }
    // Before it counts as running: opened by hand meanwhile, that one starts.
    launch::let_screens_settle(args);
    unsafe {
        let mutex = CreateMutexW(None, true, &trial::named(ONLY_ONE))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Sign-in should not disturb the already-running copy, even if it is paused.
            if launch::opens_settings(args, true)
                && let Ok(existing) = FindWindowW(&trial::named(window::overlay::CLASS), None)
            {
                let _ = PostMessageW(Some(existing), events::WM_APP_SHOW, WPARAM(1), LPARAM(0));
            }
            return Ok(());
        }

        crash::note_panics();
        // Before anything is written into them.
        setup::older::keep(&config::data_dir());
        // Before anything reads the files it brings.
        backup::finish();

        // A run that ended without restoring Windows' taskbar left a marker.
        // With the dock on, it takes over the taskbar as it is, still hidden.
        setup::smooth::note_start(args);
        let (cfg, cfg_text, cfg_err) = app::load_startup_config();
        // A restored backup's may be another, and the first read may have failed.
        if cfg_text.is_some() {
            i18n::apply(&cfg.general.language);
        }
        if !taskbar::takes_over(&cfg.taskbar) {
            taskbar::explorer::recover_at_startup();
        }
        store::come_back_after_updates();
        if taskbar::shows(&cfg.taskbar) {
            taskbar::icon_cache::get_ready();
        }
        let _queue = ui_thread()?;

        let hwnd = window::overlay::create()?;
        let (tx, rx) = events::EventSender::new(hwnd);
        // One that couldn't be read at all is read again soon, and told then.
        if let Some(e) = cfg_err.filter(|_| cfg_text.is_some()) {
            tx.send(events::AppEvent::ConfigError(e));
        }
        let app = app::App::new(cfg, cfg_text, tx, rx, mutex)?;
        window::overlay::attach(hwnd, Box::new(app));
        if launch::opens_settings(args, false) {
            let _ = PostMessageW(Some(hwnd), events::WM_APP_SHOW, WPARAM(1), LPARAM(0));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        taskbar::explorer::finish();
        Ok(())
    }
}
