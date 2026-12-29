//! What stands on the pages of quick settings, for a state of the PC: their
//! rows, their titles, where Windows has more of it, and what an empty one says.

use super::access::AccessItem;
use super::panel::CtlAction;
use super::project::{self, ProjectMode};
use super::service::{ControlsState, DetailKind};
use super::wifi::{LOCATION_OFF, WRONG_PASSWORD, WifiNet};
use crate::i18n::{tr, trf};
use crate::panels::QuickPage;

/// What sits at the right end of a row.
#[derive(Clone, Debug, PartialEq)]
pub enum RowControl {
    None,
    Switch(bool),
    /// Does what the row is for; the row itself does nothing then.
    Button(&'static str),
    /// A small sign.
    Sign(char),
}

/// One row of a page (a network, a device, a switch).
#[derive(Clone, Debug, PartialEq)]
pub struct DetailRow {
    pub glyph: char,
    pub title: String,
    pub sub: Option<String>,
    /// It is the one that is connected, or in use.
    pub selected: bool,
    pub control: RowControl,
    pub action: Option<CtlAction>,
    /// `sub` says what went wrong.
    pub warns: bool,
    /// What a press does, for screen readers, where the row doesn't say it.
    pub does: Option<&'static str>,
}

impl DetailRow {
    fn new(glyph: char, title: &str) -> DetailRow {
        DetailRow { glyph, title: title.to_string(), sub: None, selected: false, control: RowControl::None, action: None, warns: false, does: None }
    }

    /// One of several of which one is in use.
    pub fn is_choice(&self) -> bool {
        matches!(self.action, Some(CtlAction::ProjectRow(_) | CtlAction::PowerPlan(_)))
    }
}

pub const GLYPH_LOCK: char = '\u{E72E}';
const WIFI_BARS: [char; 5] = ['\u{E871}', '\u{E872}', '\u{E873}', '\u{E874}', '\u{E701}'];

pub fn bars(n: &WifiNet) -> char {
    WIFI_BARS[usize::from(n.bars.min(4))]
}

/// What to say of a network that couldn't be joined.
fn not_joined(n: &WifiNet) -> String {
    if n.secure { tr(WRONG_PASSWORD).into() } else { trf("Windows couldn't join {}", &[&n.ssid]) }
}

fn wifi_rows(st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    let named = |who: &Option<String>, n: &WifiNet| who.as_deref() == Some(n.ssid.as_str());
    let each = |(i, n): (usize, &WifiNet)| {
        let busy = pending == Some(n.ssid.as_str()) || named(&st.joining, n);
        let failed = named(&st.not_joined, n) && !busy && !n.connected;
        let sub = match () {
            _ if busy => Some(tr("Working on it…").to_string()),
            _ if failed => Some(not_joined(n)),
            _ if n.connected && n.secure => Some(tr("Connected, secured").into()),
            _ if n.connected => Some(tr("Connected").into()),
            // That it wants a password says the lock.
            _ => (!n.secure).then(|| tr("Open network").into()),
        };
        // Pressed by accident the connection would be gone: that has a button.
        let control = match () {
            _ if n.connected => RowControl::Button(tr("Disconnect")),
            _ if n.secure => RowControl::Sign(GLYPH_LOCK),
            _ => RowControl::None,
        };
        DetailRow { sub, control, selected: n.connected, warns: failed, action: Some(CtlAction::WifiRow(i)), does: Some(tr("Connect")), ..DetailRow::new(bars(n), &n.ssid) }
    };
    st.networks.iter().enumerate().map(each).collect()
}

fn bt_rows(st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    let each = |(i, d): (usize, &super::bluetooth::BtDevice)| {
        // The connected device's battery, when it says.
        let battery = st.bt_connected.as_ref().filter(|(name, _)| d.connected && *name == d.name).and_then(|(_, pct)| *pct);
        let sub = match (pending == Some(d.address.as_str()), d.connected, battery) {
            (true, ..) => tr("Working on it…").to_string(),
            (_, true, Some(pct)) => format!("{} \u{00B7} {pct}%", tr("Connected")),
            (_, true, None) => tr("Connected").to_string(),
            _ => tr("Paired").to_string(),
        };
        let glyph = if d.audio { '\u{E7F6}' } else { '\u{E702}' };
        // Only what plays sound can be told to connect.
        let control = if d.audio && d.connected { RowControl::Button(tr("Disconnect")) } else { RowControl::None };
        DetailRow { sub: Some(sub), selected: d.connected, control, action: d.audio.then_some(CtlAction::BtRow(i)), does: Some(tr("Connect")), ..DetailRow::new(glyph, &d.name) }
    };
    st.bt_devices.iter().enumerate().map(each).collect()
}

fn access_rows(st: &ControlsState) -> Vec<DetailRow> {
    let a = &st.access;
    let all = [
        (AccessItem::Magnifier, '\u{E71E}', tr("Magnifier"), a.magnifier),
        (AccessItem::ColorFilters, '\u{E790}', tr("Color filters"), a.color_filters),
        (AccessItem::Narrator, '\u{ED1E}', tr("Narrator"), a.narrator),
        (AccessItem::MonoAudio, '\u{E767}', tr("Mono audio"), a.mono_audio),
        (AccessItem::LiveCaptions, '\u{ED1E}', tr("Live captions"), a.live_captions),
        (AccessItem::StickyKeys, '\u{E765}', tr("Sticky keys"), a.sticky_keys),
        (AccessItem::VoiceAccess, '\u{E720}', tr("Voice access"), a.voice_access),
    ];
    let each = |(item, glyph, title, on): (AccessItem, char, &str, Option<bool>)| Some(DetailRow { control: RowControl::Switch(on?), action: Some(CtlAction::AccessRow(item)), ..DetailRow::new(glyph, title) });
    all.into_iter().filter_map(each).collect()
}

fn project_rows(st: &ControlsState) -> Vec<DetailRow> {
    let each = |m| {
        let glyph = match m {
            ProjectMode::PcOnly => '\u{E7F8}',
            ProjectMode::Duplicate => '\u{EBC6}',
            ProjectMode::Extend | ProjectMode::SecondOnly => '\u{E7F4}',
        };
        DetailRow { selected: st.project == Some(m), action: Some(CtlAction::ProjectRow(m)), ..DetailRow::new(glyph, project::label(m)) }
    };
    project::ALL.into_iter().map(each).collect()
}

/// The plans; the modes stand above them, side by side.
fn plan_rows(st: &ControlsState) -> Vec<DetailRow> {
    let each = |p: &super::power::Plan| DetailRow { selected: p.active, action: Some(CtlAction::PowerPlan(p.id)), ..DetailRow::new('\u{E945}', &p.name) };
    st.plans.iter().map(each).collect()
}

fn cast_rows(st: &ControlsState) -> Vec<DetailRow> {
    st.cast_targets.iter().map(|n| DetailRow { action: Some(CtlAction::CastRow), does: Some(tr("Cast")), ..DetailRow::new('\u{EC15}', n) }).collect()
}

/// The rows of a page for the current state. Sound and the icons in the
/// background have lines of their own (`pages`).
pub fn detail_rows(page: QuickPage, st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    match page {
        QuickPage::Wifi => wifi_rows(st, pending),
        QuickPage::Bluetooth => bt_rows(st, pending),
        QuickPage::Accessibility => access_rows(st),
        QuickPage::Project => project_rows(st),
        QuickPage::Cast => cast_rows(st),
        QuickPage::Power => plan_rows(st),
        QuickPage::Main | QuickPage::More | QuickPage::Sound | QuickPage::Tray => Vec::new(),
    }
}

/// What the service has to read while a page shows.
pub fn reads(page: QuickPage) -> Option<DetailKind> {
    Some(match page {
        QuickPage::Wifi => DetailKind::Wifi,
        QuickPage::Bluetooth => DetailKind::Bluetooth,
        // There are live captions among the second tiles.
        QuickPage::Accessibility | QuickPage::More => DetailKind::Accessibility,
        QuickPage::Project => DetailKind::Project,
        QuickPage::Cast => DetailKind::Cast,
        QuickPage::Power => DetailKind::Power,
        QuickPage::Main | QuickPage::Sound | QuickPage::Tray => return None,
    })
}

/// How the battery stands: "84% · 2 h left".
pub fn battery_words(st: &ControlsState) -> Option<String> {
    let (pct, _) = st.battery?;
    Some(format!("{pct}% \u{00B7} {}", battery_state(st)))
}

/// The same without how full it is.
pub fn battery_state(st: &ControlsState) -> String {
    match (st.battery, st.battery_minutes) {
        (Some((_, true)), _) => tr("Plugged in").to_string(),
        (_, Some(m)) => trf("{} left", &[&time_left(m)]),
        _ => tr("On battery").to_string(),
    }
}

pub fn time_left(minutes: u32) -> String {
    crate::ai::limits::span(i64::from(minutes) * 60)
}

pub fn title(page: QuickPage) -> &'static str {
    match page {
        QuickPage::Main | QuickPage::More => tr("Quick settings"),
        QuickPage::Wifi => tr("Wi-Fi"),
        QuickPage::Bluetooth => tr("Bluetooth"),
        QuickPage::Sound => tr("Sound"),
        QuickPage::Power => tr("Power"),
        QuickPage::Tray => tr("Show on the dock"),
        QuickPage::Accessibility => tr("Accessibility"),
        QuickPage::Project => tr("Project"),
        QuickPage::Cast => tr("Cast"),
    }
}

/// Where Windows has more of it: (what the button says, the page).
pub fn link(page: QuickPage) -> Option<(&'static str, &'static str)> {
    Some(match page {
        QuickPage::Wifi => (tr("More Wi-Fi settings"), "ms-settings:network-wifi"),
        QuickPage::Bluetooth => (tr("More Bluetooth settings"), "ms-settings:bluetooth"),
        QuickPage::Sound => (tr("More sound settings"), "ms-settings:sound"),
        QuickPage::Accessibility => (tr("More accessibility settings"), "ms-settings:easeofaccess"),
        QuickPage::Project | QuickPage::Cast => (tr("More display settings"), "ms-settings:display"),
        QuickPage::Power => (tr("More power settings"), "ms-settings:powersleep"),
        QuickPage::Main | QuickPage::More | QuickPage::Tray => return None,
    })
}

/// Whether Windows can be asked again what there is.
pub fn can_look_again(page: QuickPage) -> bool {
    matches!(page, QuickPage::Wifi | QuickPage::Bluetooth | QuickPage::Cast)
}

/// What an empty page says: a sign, a few words, and more below them.
pub fn empty(page: QuickPage, st: &ControlsState) -> (char, &'static str, &'static str) {
    const LOOKING: char = '\u{E721}';
    match page {
        QuickPage::Bluetooth if !st.list_ready && st.list_slow => {
            (LOOKING, tr("Looking…"), tr("Windows hasn't found your Bluetooth devices. If its own Bluetooth page keeps searching too, Windows can look for the problem."))
        }
        QuickPage::Wifi if !st.list_ready => (WIFI_BARS[4], tr("Looking…"), tr("Windows may ask for your location first")),
        _ if !st.list_ready => (LOOKING, tr("Looking…"), ""),
        QuickPage::Wifi if st.wifi == Some(false) => (WIFI_BARS[0], tr("Wi-Fi is off"), ""),
        QuickPage::Wifi if location_off(page, st) => ('\u{E707}', tr("Windows hides the networks"), tr(LOCATION_OFF)),
        QuickPage::Wifi => (WIFI_BARS[0], tr("No networks found"), ""),
        QuickPage::Bluetooth if st.bluetooth == Some(false) => ('\u{E702}', tr("Bluetooth is off"), ""),
        QuickPage::Bluetooth => ('\u{E702}', tr("No paired devices"), ""),
        QuickPage::Cast => ('\u{EC15}', tr("No wireless displays found"), ""),
        QuickPage::Tray => ('\u{E712}', tr("No app has an icon there now."), ""),
        _ => (LOOKING, tr("Not available"), ""),
    }
}

/// The Wi-Fi page is empty because Windows keeps the networks from it, not
/// because there are none.
pub fn location_off(page: QuickPage, st: &ControlsState) -> bool {
    let empty = st.list_ready && st.wifi != Some(false) && st.networks.is_empty();
    page == QuickPage::Wifi && empty && st.error.as_deref() == Some(LOCATION_OFF)
}

/// Where apps are allowed to know the location.
const LOCATION_PAGE: &str = "ms-settings:privacy-location";

/// Windows' troubleshooters, offered when Windows itself is stuck.
const TROUBLESHOOT: &str = "ms-settings:troubleshoot";

/// A button under the empty page's text: (label, Windows page).
pub fn help(page: QuickPage, st: &ControlsState) -> Option<(&'static str, &'static str)> {
    if location_off(page, st) {
        return Some((tr("Location"), LOCATION_PAGE));
    }
    (page == QuickPage::Bluetooth && !st.list_ready && st.list_slow).then_some((tr("Troubleshoot"), TROUBLESHOOT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::bluetooth::BtDevice;

    fn state() -> ControlsState {
        ControlsState { wifi: Some(true), wifi_name: Some("Home".into()), bluetooth: Some(false), ..ControlsState::default() }
    }

    #[test]
    fn a_bluetooth_list_windows_never_gives_offers_its_troubleshooter() {
        let asked = ControlsState { list_ready: false, ..state() };
        assert_eq!(empty(QuickPage::Bluetooth, &asked).1, "Looking…");
        assert_eq!(help(QuickPage::Bluetooth, &asked), None);
        let slow = ControlsState { list_slow: true, ..asked.clone() };
        assert!(empty(QuickPage::Bluetooth, &slow).2.starts_with("Windows hasn't found"));
        assert_eq!(help(QuickPage::Bluetooth, &slow), Some(("Troubleshoot", "ms-settings:troubleshoot")));
        // Wi-Fi waits for the location question instead.
        assert_eq!(help(QuickPage::Wifi, &slow), None);
        // A late list replaces it.
        let late = ControlsState { list_ready: true, ..slow };
        assert_eq!(help(QuickPage::Bluetooth, &late), None);
    }

    #[test]
    fn with_location_off_the_wifi_page_says_so_and_opens_its_settings() {
        let off = ControlsState { list_ready: true, error: Some(LOCATION_OFF.into()), ..state() };
        assert_eq!(empty(QuickPage::Wifi, &off).2, LOCATION_OFF);
        assert_eq!(help(QuickPage::Wifi, &off), Some(("Location", "ms-settings:privacy-location")));
        assert_eq!(help(QuickPage::Bluetooth, &off), None);
        // Another error, or none: there is nothing to turn on.
        for error in [None, Some("Windows couldn't list Wi-Fi networks".to_string())] {
            let st = ControlsState { error, ..off.clone() };
            assert_eq!(empty(QuickPage::Wifi, &st).1, "No networks found");
            assert_eq!(help(QuickPage::Wifi, &st), None);
        }
        // Where the page shows something else, the line below still says it.
        let net = WifiNet { ssid: "Home".into(), bars: 4, secure: true, connected: false, asks: false };
        assert!(!location_off(QuickPage::Wifi, &ControlsState { networks: vec![net], ..off.clone() }));
        assert!(!location_off(QuickPage::Wifi, &ControlsState { wifi: Some(false), ..off.clone() }));
        assert!(!location_off(QuickPage::Wifi, &ControlsState { list_ready: false, ..off }));
    }

    #[test]
    fn a_network_is_joined_by_a_press_on_it_and_left_by_a_button() {
        let net = |ssid: &str, secure, connected| WifiNet { ssid: ssid.into(), bars: 3, secure, connected, asks: false };
        let st = ControlsState { networks: vec![net("Home", true, true), net("Cafe", false, false), net("Flat", true, false)], ..state() };
        let rows = detail_rows(QuickPage::Wifi, &st, Some("Flat"));
        assert_eq!((&rows[0].control, rows[0].sub.as_deref(), rows[0].selected), (&RowControl::Button("Disconnect"), Some("Connected, secured"), true));
        assert_eq!((&rows[1].control, rows[1].sub.as_deref()), (&RowControl::None, Some("Open network")));
        assert_eq!((&rows[2].control, rows[2].sub.as_deref()), (&RowControl::Sign(GLYPH_LOCK), Some("Working on it…")));
        assert_eq!(rows[2].action, Some(CtlAction::WifiRow(2)));
        assert_eq!(detail_rows(QuickPage::Wifi, &st, None)[2].sub, None, "the lock says it");
    }

    #[test]
    fn a_network_that_could_not_be_joined_says_so_on_its_row() {
        let cafe = WifiNet { ssid: "Cafe".into(), bars: 3, secure: true, connected: false, asks: true };
        let st = ControlsState { networks: vec![cafe], not_joined: Some("Cafe".into()), ..state() };
        let of = |st: &ControlsState| detail_rows(QuickPage::Wifi, st, None).remove(0);
        assert_eq!((of(&st).sub.as_deref(), of(&st).warns), (Some(WRONG_PASSWORD), true));
        let again = ControlsState { joining: Some("Cafe".into()), ..st };
        assert_eq!((of(&again).sub.as_deref(), of(&again).warns), (Some("Working on it…"), false));
    }

    #[test]
    fn a_connected_bluetooth_device_shows_its_battery_beside_connected() {
        let dev = |name: &str, connected| BtDevice { address: name.into(), name: name.into(), connected, audio: true };
        let st = ControlsState { bt_devices: vec![dev("Buds", true), dev("Speaker", false)], bt_connected: Some(("Buds".into(), Some(80))), ..state() };
        let rows = detail_rows(QuickPage::Bluetooth, &st, None);
        assert_eq!(rows[0].sub.as_deref(), Some("Connected \u{00B7} 80%"));
        assert_eq!(rows[1].sub.as_deref(), Some("Paired"));
        // Not known yet: just connected.
        let unknown = ControlsState { bt_connected: Some(("Buds".into(), None)), ..st.clone() };
        assert_eq!(detail_rows(QuickPage::Bluetooth, &unknown, None)[0].sub.as_deref(), Some("Connected"));
        // A mouse connects by itself when it is moved.
        let mouse = ControlsState { bt_devices: vec![BtDevice { audio: false, ..dev("Mouse", false) }], ..st };
        assert_eq!(detail_rows(QuickPage::Bluetooth, &mouse, None)[0].action, None);
    }

    #[test]
    fn project_page_lists_four_modes_and_marks_the_current_one() {
        let st = ControlsState { project: Some(ProjectMode::Extend), ..state() };
        let rows = detail_rows(QuickPage::Project, &st, None);
        assert!(rows.len() == 4 && rows.iter().all(DetailRow::is_choice));
        assert_eq!(rows.iter().filter(|r| r.selected).map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Extend"]);
    }

    #[test]
    fn accessibility_page_has_switches_and_skips_missing_items() {
        let mut st = state();
        st.access.magnifier = Some(true);
        st.access.sticky_keys = Some(false);
        let rows = detail_rows(QuickPage::Accessibility, &st, None);
        let got: Vec<(&str, RowControl)> = rows.iter().map(|r| (r.title.as_str(), r.control.clone())).collect();
        assert_eq!(got, [("Magnifier", RowControl::Switch(true)), ("Sticky keys", RowControl::Switch(false))]);
    }

    #[test]
    fn how_the_battery_stands_is_said_in_words() {
        let on = ControlsState { battery: Some((84, false)), battery_minutes: Some(133), ..state() };
        assert_eq!(battery_words(&on).as_deref(), Some("84% \u{00B7} 2 h 13 min left"));
        assert_eq!(battery_words(&ControlsState { battery_minutes: None, ..on.clone() }).as_deref(), Some("84% \u{00B7} On battery"));
        assert_eq!(battery_words(&ControlsState { battery: Some((84, true)), ..on }).as_deref(), Some("84% \u{00B7} Plugged in"));
        assert_eq!(battery_words(&state()), None);
    }
}
