//! Windows' settings pages and its older tools, under their names and what
//! people call them.

pub struct Page {
    /// In English: shown with `tr`, and found by either.
    pub name: &'static str,
    /// Its sign among the results.
    pub glyph: char,
    /// Other words for it, with commas between.
    pub also: &'static str,
    pub address: &'static str,
}

const fn page(name: &'static str, glyph: char, also: &'static str, address: &'static str) -> Page {
    Page { name, glyph, also, address }
}

pub const PAGES: &[Page] = &[
    page(k!("Settings"), '\u{E713}', "windows settings,control panel", "ms-settings:"),
    page(k!("Display"), '\u{E7F4}', "screen,resolution,scale,monitor", "ms-settings:display"),
    page(k!("Night light"), '\u{F08C}', "blue light,warm", "ms-settings:nightlight"),
    page(k!("Sound"), '\u{E7F5}', "volume,speakers,audio,output", "ms-settings:sound"),
    page(k!("Microphone"), '\u{E720}', "mic,input,recording", crate::taskbar::tray::MIC_SETTINGS),
    page(k!("Volume mixer"), '\u{E995}', "app volume", "ms-settings:apps-volume"),
    page(k!("Notifications"), '\u{EA8F}', "do not disturb,focus", "ms-settings:notifications"),
    page(k!("Power and battery"), '\u{E83F}', "sleep,energy saver,power mode", "ms-settings:powersleep"),
    page(k!("Storage"), '\u{EDA2}', "disk space,free up,clean", "ms-settings:storagesense"),
    page(k!("Multitasking"), '\u{E7C4}', "snap,desktops,alt tab", "ms-settings:multitasking"),
    page(k!("Clipboard settings"), '\u{E77F}', "clipboard history", "ms-settings:clipboard"),
    page(k!("Remote Desktop"), '\u{E8AF}', "rdp", "ms-settings:remotedesktop"),
    page(k!("About this PC"), '\u{E946}', "pc name,version,ram,processor,specs", "ms-settings:about"),
    page(k!("Bluetooth and devices"), '\u{E702}', "bluetooth,headphones,pair", "ms-settings:bluetooth"),
    page(k!("Printers and scanners"), '\u{E749}', "print,scan", "ms-settings:printers"),
    page(k!("Mouse"), '\u{E962}', "pointer speed,scroll", "ms-settings:mousetouchpad"),
    page(k!("Touchpad"), '\u{EFA5}', "gestures,trackpad", "ms-settings:devices-touchpad"),
    page(k!("Typing"), '\u{E765}', "keyboard,autocorrect", "ms-settings:typing"),
    page(k!("Camera"), '\u{E722}', "webcam", "ms-settings:camera"),
    page(k!("Network and internet"), '\u{E968}', "internet,ethernet", "ms-settings:network-status"),
    page(k!("Wi-Fi"), '\u{E701}', "wifi,wireless", "ms-settings:network-wifi"),
    page(k!("VPN"), '\u{E705}', "", "ms-settings:network-vpn"),
    page(k!("Mobile hotspot"), '\u{E88A}', "tethering,share internet", "ms-settings:network-mobilehotspot"),
    page(k!("Airplane mode"), '\u{E709}', "flight mode", "ms-settings:network-airplanemode"),
    page(k!("Data usage"), '\u{E9D9}', "", "ms-settings:datausage"),
    page(k!("Background"), '\u{E8B9}', "wallpaper,desktop picture", "ms-settings:personalization-background"),
    page(k!("Colors"), '\u{E790}', "dark mode,light mode,accent,transparency", "ms-settings:colors"),
    page(k!("Themes"), '\u{E771}', "desktop icons", "ms-settings:themes"),
    page(k!("Lock screen"), '\u{E72E}', "screen saver", "ms-settings:lockscreen"),
    page(k!("Start settings"), '\u{E71D}', "start menu", "ms-settings:personalization-start"),
    page(k!("Taskbar settings"), '\u{E71D}', "taskbar", "ms-settings:taskbar"),
    page(k!("Fonts"), '\u{E8D2}', "typeface", "ms-settings:fonts"),
    page(k!("Installed apps"), '\u{E71D}', "uninstall,remove app,programs,add or remove programs,apps and features", "ms-settings:appsfeatures"),
    page(k!("Default apps"), '\u{E71D}', "default browser,open with", "ms-settings:defaultapps"),
    page(k!("Startup apps"), '\u{E7B5}', "autostart,open at sign in", "ms-settings:startupapps"),
    page(k!("Your info"), '\u{E77B}', "account,profile picture", "ms-settings:yourinfo"),
    page(k!("Sign-in options"), '\u{E8D7}', "password,pin,fingerprint,face", "ms-settings:signinoptions"),
    page(k!("Date and time"), '\u{E823}', "clock,time zone", "ms-settings:dateandtime"),
    page(k!("Language and region"), '\u{E774}', "keyboard language", "ms-settings:regionlanguage"),
    page(k!("Game Mode"), '\u{E7FC}', "gaming", "ms-settings:gaming-gamemode"),
    page(k!("Accessibility"), '\u{E776}', "ease of access", "ms-settings:easeofaccess"),
    page(k!("Text size"), '\u{E8E9}', "bigger text", "ms-settings:easeofaccess-display"),
    page(k!("Magnifier"), '\u{E8A3}', "zoom", "ms-settings:easeofaccess-magnifier"),
    page(k!("Privacy and security"), '\u{EA18}', "permissions", "ms-settings:privacy"),
    page(k!("Windows Security"), '\u{EA18}', "virus,antivirus,defender,firewall", "windowsdefender:"),
    page(k!("Location"), '\u{E707}', "gps", "ms-settings:privacy-location"),
    page(k!("Windows Update"), '\u{E777}', "updates", "ms-settings:windowsupdate"),
    page(k!("Recovery"), '\u{E81C}', "reset this pc", "ms-settings:recovery"),
    page(k!("Troubleshoot"), '\u{E90F}', "fix problems", "ms-settings:troubleshoot"),
    page(k!("Activation"), '\u{E8D7}', "product key,license", "ms-settings:activation"),
];

/// Windows' own tools that its app list leaves out: the address is a file in
/// its System32 folder. Services, Event Viewer and the like are in that list.
pub const TOOLS: &[Page] = &[
    page(k!("Device Manager"), '\u{E950}', "devmgmt.msc,drivers,hardware", "devmgmt.msc"),
    page(k!("Disk Management"), '\u{EDA2}', "diskmgmt.msc,partitions,format a drive,drive letter", "diskmgmt.msc"),
    page(k!("Environment variables"), '\u{E943}', "path variable,system variables,advanced system settings", "SystemPropertiesAdvanced.exe"),
    page(k!("System properties"), '\u{E977}', "sysdm.cpl,computer name,domain", "sysdm.cpl"),
    page(k!("Windows features"), '\u{E74C}', "optionalfeatures,turn windows features on or off,hyper-v,wsl", "OptionalFeatures.exe"),
    page(k!("Programs and Features"), '\u{E71D}', "appwiz.cpl,add or remove programs,uninstall a program", "appwiz.cpl"),
    page(k!("Network connections"), '\u{E968}', "ncpa.cpl,network adapters", "ncpa.cpl"),
    page(k!("Sound devices"), '\u{E7F5}', "mmsys.cpl,playback devices,recording devices", "mmsys.cpl"),
    page(k!("Power plans"), '\u{E945}', "powercfg.cpl,power options", "powercfg.cpl"),
    // Not in Windows Home.
    page(k!("Group Policy"), '\u{E713}', "gpedit.msc,local group policy editor", "gpedit.msc"),
    page(k!("Local Security Policy"), '\u{EA18}', "secpol.msc", "secpol.msc"),
];

/// The user's own folders, wherever they are: Windows finds them by these.
pub const FOLDERS: &[Page] = &[
    page(k!("Desktop"), '\u{E8B7}', "", "shell:Desktop"),
    page(k!("Documents"), '\u{E8B7}', "my documents", "shell:Personal"),
    page(k!("Downloads"), '\u{E8B7}', "", "shell:Downloads"),
    page(k!("Pictures"), '\u{E8B7}', "photos", "shell:My Pictures"),
    page(k!("Music"), '\u{E8B7}', "songs", "shell:My Music"),
    page(k!("Videos"), '\u{E8B7}', "movies", "shell:My Video"),
];

/// The settings page or tool at `address`.
pub fn at(address: &str) -> Option<&'static Page> {
    PAGES.iter().chain(TOOLS).find(|p| p.address == address)
}

/// A tool's full path, when this Windows has it; `None` for a settings page.
pub fn tool_path(address: &str) -> Option<String> {
    TOOLS.iter().any(|t| t.address == address).then(|| crate::controls::system::system32(address)).flatten()
        .filter(|p| std::path::Path::new(p).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_plain_file_names_and_open_from_windows_own_folder() {
        for t in TOOLS {
            assert!(!t.address.contains(['\\', '/', ':', ' ']), "{}", t.address);
            assert!(at(t.address).is_some());
        }
        let path = tool_path("devmgmt.msc").expect("in every Windows");
        assert!(path.to_lowercase().ends_with(r"\system32\devmgmt.msc"), "{path}");
        assert_eq!(tool_path("ms-settings:display"), None);
        assert_eq!(tool_path("cmd.exe"), None, "only what is listed");
    }

    #[test]
    fn every_page_has_a_name_and_an_address_of_its_own() {
        let mut seen = std::collections::HashSet::new();
        for p in PAGES {
            assert!(!p.name.is_empty() && p.address.contains(':'), "{}", p.name);
            assert!(seen.insert(p.address), "{} twice", p.address);
            assert!(p.name == "Settings" || p.glyph != '\u{E713}', "{} has no sign of its own", p.name);
            assert!(p.also.is_empty() || p.also.split(',').all(|w| !w.trim().is_empty() && w.trim() == w), "{}", p.name);
        }
    }
}
