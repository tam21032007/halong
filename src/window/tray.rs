//! Notification-area (tray) icon and its right-click menu.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::LoadIconW;
use windows::core::PCWSTR;

use crate::config::Theme;
use crate::events::{EventSender, WM_APP_TRAY};
use crate::i18n::tr;
use crate::ui::menu::{self, Line, Of};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayCommand {
    OpenSettings,
    TogglePause,
    Restart,
    Quit,
    /// Turn our taskbar off and give Windows' back.
    ShowWindowsTaskbar,
    UseOwnTaskbar,
    /// Put the fetched update in place.
    Update,
}

const ID_SETTINGS: u32 = 1;
const ID_PAUSE: u32 = 2;
const ID_RESTART: u32 = 3;
const ID_QUIT: u32 = 4;
const ID_SHOW_TASKBAR: u32 = 5;
const ID_UPDATE: u32 = 6;
const ID_USE_OWN: u32 = 7;
/// A separator line in `menu_items`.
const SEPARATOR: u32 = 0;

/// The menu's entries, top to bottom: (command id, label); id 0 is a
/// separator. "Show Windows taskbar" appears only while our bar replaces it,
/// "Install update" only when there is one.
pub fn menu_items(paused: bool, taskbar: bool, update: bool) -> Vec<(u32, &'static str)> {
    let mut items = if update { vec![(ID_UPDATE, tr("Install update")), (SEPARATOR, "")] } else { Vec::new() };
    items.extend([(ID_SETTINGS, tr("Settings")), (ID_PAUSE, if paused { tr("Show notch") } else { tr("Pause notch") })]);
    if taskbar {
        items.push((ID_SHOW_TASKBAR, tr("Show Windows taskbar")));
    } else {
        items.push((ID_USE_OWN, tr("Use Halong's taskbar")));
    }
    items.extend([(SEPARATOR, ""), (ID_RESTART, tr("Restart this program")), (ID_QUIT, tr("Quit"))]);
    items
}

pub struct Tray {
    hwnd: HWND,
    /// Whether the icon is added right now (off in Settings: hidden).
    shown: bool,
}

impl Tray {
    /// Adds the icon when `show`. Call again after Explorer restarts
    /// (`TaskbarCreated`) to re-add it.
    pub fn add(hwnd: HWND, show: bool) -> Tray {
        let mut tray = Tray { hwnd, shown: false };
        tray.set_visible(show);
        tray
    }

    /// Shows or hides the icon (the `general.show_tray_icon` setting).
    pub fn set_visible(&mut self, show: bool) {
        if show == self.shown {
            return;
        }
        self.shown = show;
        if show {
            self.add_icon();
        } else {
            self.remove_icon();
        }
    }

    /// Re-adds the icon after Explorer restarted (it drops them all); does
    /// nothing while it is hidden.
    pub fn readd(&self) {
        if self.shown {
            self.add_icon();
        }
    }

    fn add_icon(&self) {
        unsafe {
            let mut nid = self.data();
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = WM_APP_TRAY;
            // Icon resource 1 from res/app.rc.
            if let Ok(inst) = GetModuleHandleW(None) {
                nid.hIcon = LoadIconW(Some(inst.into()), PCWSTR(1 as _)).unwrap_or_default();
            }
            let tip: Vec<u16> = crate::NAME.encode_utf16().collect();
            nid.szTip[..tip.len()].copy_from_slice(&tip);
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    fn remove_icon(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }

    /// Shows the menu at the cursor, or `at` (px on the screen). What is chosen comes
    /// as `Picked` (`TrayCommand::of`). `taskbar`: our bar is replacing Windows'
    /// (offers to undo that); `update`: one can be installed.
    pub fn show_menu(&self, paused: bool, taskbar: bool, update: bool, at: Option<(i32, i32)>, theme: &Theme, tx: &EventSender) {
        let line = |(id, label): (u32, &'static str)| (id != SEPARATOR).then(|| Line::new(id, glyph_of(id, paused), label).bold(id == ID_UPDATE));
        menu::show(self.hwnd, Of::Island, menu_items(paused, taskbar, update).into_iter().map(line).collect(), at, theme, tx);
    }
}

fn glyph_of(id: u32, paused: bool) -> Option<char> {
    Some(match id {
        ID_SETTINGS => '\u{E713}',
        ID_PAUSE => if paused { '\u{E768}' } else { '\u{E769}' },
        ID_RESTART => '\u{E72C}',
        ID_QUIT => '\u{E8BB}',
        ID_SHOW_TASKBAR | ID_USE_OWN => '\u{E75B}',
        ID_UPDATE => '\u{E896}',
        _ => return None,
    })
}

impl TrayCommand {
    /// What was chosen in the menu.
    pub fn of(id: u32) -> Option<TrayCommand> {
        Some(match id {
            ID_SETTINGS => TrayCommand::OpenSettings,
            ID_PAUSE => TrayCommand::TogglePause,
            ID_RESTART => TrayCommand::Restart,
            ID_QUIT => TrayCommand::Quit,
            ID_SHOW_TASKBAR => TrayCommand::ShowWindowsTaskbar,
            ID_USE_OWN => TrayCommand::UseOwnTaskbar,
            ID_UPDATE => TrayCommand::Update,
            _ => return None,
        })
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove_icon();
    }
}

/// Whether what lies on `theme` should be made for dark glass: its words are light.
pub fn wants_dark_menu(theme: &crate::config::Theme) -> bool {
    let crate::config::Rgba(r, g, b, _) = theme.text;
    // Rec. 709 luma, 0..=255.
    0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32 > 128.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_is_dark_when_the_theme_has_light_words() {
        use crate::config::{Rgba, Theme};
        assert!(wants_dark_menu(&Theme::default()));
        let light = Theme { text: Rgba(0x10, 0x10, 0x12, 0xFF), ..Theme::default() };
        assert!(!wants_dark_menu(&light));
    }

    #[test]
    fn every_line_of_the_menu_has_a_glyph_and_does_something() {
        for (paused, taskbar) in [(false, true), (true, false)] {
            for (id, _) in menu_items(paused, taskbar, true).into_iter().filter(|(id, _)| *id != SEPARATOR) {
                assert!(TrayCommand::of(id).is_some() && glyph_of(id, paused).is_some(), "{id}");
            }
        }
        assert_eq!(TrayCommand::of(SEPARATOR), None);
    }

    #[test]
    fn app_menu_offers_only_the_other_taskbar() {
        for update in [true, false] {
            for enabled in [true, false] {
                let entries = menu_items(false, enabled, update);
                let actions: Vec<_> = entries.iter().filter(|(id, _)| matches!(*id, ID_SHOW_TASKBAR | ID_USE_OWN)).copied().collect();
                assert_eq!(actions, [if enabled { (ID_SHOW_TASKBAR, "Show Windows taskbar") } else { (ID_USE_OWN, "Use Halong's taskbar") }]);
            }
        }
        assert!(menu_items(false, true, false).iter().any(|(_, s)| *s == "Show Windows taskbar"));
        assert!(!menu_items(false, false, false).iter().any(|(_, s)| *s == "Show Windows taskbar"));
        assert!(menu_items(true, false, false).iter().any(|(_, s)| *s == "Show notch"));
        let has = |update| menu_items(false, false, update).iter().any(|(_, s)| *s == "Install update");
        assert!(has(true) && !has(false));
    }
}
