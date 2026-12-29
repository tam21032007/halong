//! The tiles of quick settings: what each says and does for a state of the PC,
//! the same in the island's tab and in the panel above the dock.

use super::panel::CtlAction;
use super::power;
use super::service::{ControlAction, ControlsState};
use crate::i18n::tr;
use crate::panels::QuickPage;
use crate::widgets::panel::GLYPH_FOCUS;
use crate::widgets::timer;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileId {
    Wifi,
    Bluetooth,
    Sound,
    Power,
    Airplane,
    Accessibility,
    EnergySaver,
    /// A time of focus (`widgets::timer`), with quiet from others.
    Focus,
    NightLight,
    Hotspot,
    Nearby,
    Cast,
    Project,
    Mic,
    /// Windows' Do Not Disturb.
    Quiet,
    /// This program's own colours.
    Dark,
    Screenshot,
    Picker,
    Captions,
    Hdr,
}

/// The large ones, each with a page of its own behind it.
pub const WIDE: [TileId; 4] = [TileId::Wifi, TileId::Bluetooth, TileId::Sound, TileId::Power];

/// The small ones above the dock: Smooth's eight, and what else Windows has.
pub const ABOVE_DOCK: [[TileId; 8]; 2] = [
    [TileId::Quiet, TileId::Focus, TileId::Dark, TileId::Screenshot, TileId::Picker, TileId::NightLight, TileId::Cast, TileId::Accessibility],
    [TileId::Airplane, TileId::Hotspot, TileId::Nearby, TileId::Project, TileId::Mic, TileId::EnergySaver, TileId::Captions, TileId::Hdr],
];

/// And in the tab. Screenshots and colours are in the Tools tab, live captions
/// on the page behind Accessibility.
pub const IN_TAB: [TileId; 12] = [
    TileId::Quiet,
    TileId::Focus,
    TileId::NightLight,
    TileId::Dark,
    TileId::Airplane,
    TileId::Accessibility,
    TileId::Hotspot,
    TileId::Nearby,
    TileId::Cast,
    TileId::Project,
    TileId::Mic,
    TileId::EnergySaver,
];

const GLYPH_WIFI: char = '\u{E701}';
const GLYPH_CABLE: char = '\u{E839}';
const GLYPH_BLUETOOTH: char = '\u{E702}';
const GLYPH_SPEAKERS: char = '\u{E7F5}';
const GLYPH_HEADPHONES: char = '\u{E7F6}';
pub const GLYPH_SAVER: char = '\u{EC0A}';
/// A needle low, in the middle and high: the power modes.
pub const GLYPH_MODES: [char; 3] = ['\u{EC48}', '\u{EC49}', '\u{EC4A}'];

/// How a tile looks: on (accent), off, or not on this PC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileState {
    On,
    Off,
    Missing,
}

fn switch(v: Option<bool>) -> TileState {
    match v {
        Some(true) => TileState::On,
        Some(false) => TileState::Off,
        None => TileState::Missing,
    }
}

/// A small tile.
#[derive(Clone, Debug, PartialEq)]
pub struct TileSpec {
    pub id: TileId,
    pub glyph: char,
    /// The short word on it, and all of its name.
    pub word: &'static str,
    pub name: &'static str,
    pub state: TileState,
    /// It opens this page; else it is a switch, or does something once.
    pub page: Option<QuickPage>,
}

impl TileSpec {
    /// Whether it is on, for one that can be.
    pub fn on(&self) -> Option<bool> {
        let does_once = self.page.is_some() || matches!(self.id, TileId::Screenshot | TileId::Picker);
        (!does_once).then_some(self.state == TileState::On)
    }
}

/// How the small tile `id` stands. `dark`: the colours in use are.
pub fn tile(id: TileId, st: &ControlsState, dark: bool) -> TileSpec {
    let one = |glyph, word, name, state| TileSpec { id, glyph, word, name, state, page: None };
    let opens = |glyph, word, page| TileSpec { page: Some(page), ..one(glyph, word, word, TileState::Off) };
    match id {
        TileId::Quiet => one('\u{EA8F}', tr("Quiet"), tr("Do not disturb"), switch(st.quiet)),
        TileId::Focus => one(GLYPH_FOCUS, tr("Focus"), tr("Focus"), switch(Some(timer::in_focus()))),
        TileId::Dark => one('\u{E771}', if dark { tr("Dark") } else { tr("Light") }, tr("Dark colours"), switch(Some(dark))),
        TileId::Screenshot => one('\u{E8B9}', tr("Capture"), tr("Screenshot"), TileState::Off),
        TileId::Picker => one('\u{EF3C}', tr("Pick colour"), tr("Colour picker"), TileState::Off),
        TileId::NightLight => one('\u{F08C}', tr("Night light"), tr("Night light"), switch(st.night_light)),
        TileId::Cast => opens('\u{EC15}', tr("Cast"), QuickPage::Cast),
        TileId::Accessibility => opens('\u{E776}', tr("Accessibility"), QuickPage::Accessibility),
        TileId::Airplane => one('\u{E709}', tr("Airplane"), tr("Airplane mode"), switch(st.airplane)),
        TileId::Hotspot => one('\u{E704}', tr("Hotspot"), tr("Mobile hotspot"), switch(st.hotspot)),
        TileId::Nearby => one('\u{E72D}', tr("Nearby share"), tr("Nearby sharing"), switch(st.nearby)),
        TileId::Project => opens('\u{EBC6}', tr("Project"), QuickPage::Project),
        TileId::Mic => one(if st.mic_muted == Some(true) { '\u{EC54}' } else { '\u{E720}' }, tr("Microphone"), tr("Microphone"), switch(st.mic_muted.map(|m| !m))),
        TileId::EnergySaver => one(GLYPH_SAVER, tr("Energy saver"), tr("Energy saver"), switch(st.energy_saver)),
        TileId::Captions => one('\u{ED1E}', tr("Captions"), tr("Live captions"), switch(st.access.live_captions)),
        TileId::Hdr => one('\u{E7F4}', tr("HDR"), tr("HDR"), switch(st.hdr)),
        // These are large.
        TileId::Wifi => opens(GLYPH_WIFI, tr("Wi-Fi"), QuickPage::Wifi),
        TileId::Bluetooth => opens(GLYPH_BLUETOOTH, tr("Bluetooth"), QuickPage::Bluetooth),
        TileId::Sound => opens(GLYPH_SPEAKERS, tr("Sound"), QuickPage::Sound),
        TileId::Power => opens(GLYPH_MODES[1], tr("Power"), QuickPage::Power),
    }
}

/// What this PC doesn't have goes to the end; the rest keeps its order.
pub fn present_first(mut all: Vec<TileSpec>) -> Vec<TileSpec> {
    all.sort_by_key(|t| t.state == TileState::Missing);
    all
}

/// A wide tile.
#[derive(Clone, Debug, PartialEq)]
pub struct WideSpec {
    pub id: TileId,
    pub glyph: char,
    pub title: &'static str,
    /// What it is connected to, or how it stands.
    pub sub: String,
    pub on: bool,
    /// What a press on it does; nothing where the PC lacks it.
    pub press: Option<Press>,
    /// The page its arrow leads to.
    pub page: Option<QuickPage>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    Do(CtlAction),
    Page(QuickPage),
}

/// How the wide tile `id` stands.
pub fn wide(id: TileId, st: &ControlsState) -> WideSpec {
    let toggle = || Some(Press::Do(CtlAction::Toggle(id)));
    let not_connected = || tr("Not connected").to_string();
    match id {
        TileId::Bluetooth => {
            let on = st.bluetooth == Some(true);
            let device = st.bt_connected.as_ref().filter(|(name, _)| on && !name.is_empty());
            let sub = match (st.bluetooth, device) {
                (None, _) => tr("Not available").into(),
                (Some(false), _) => tr("Off").into(),
                (_, Some((name, Some(pct)))) => format!("{pct}% \u{00B7} {name}"),
                (_, Some((name, None))) => name.clone(),
                _ => tr("On").into(),
            };
            WideSpec { id, glyph: GLYPH_BLUETOOTH, title: tr("Bluetooth"), sub, on, press: st.bluetooth.and_then(|_| toggle()), page: st.bluetooth.map(|_| QuickPage::Bluetooth) }
        }
        TileId::Sound => {
            let out = st.outputs.iter().find(|o| o.default);
            let muted = st.volume.is_none_or(|(_, m)| m);
            WideSpec {
                id,
                glyph: if out.is_some_and(|o| o.headphones) { GLYPH_HEADPHONES } else { GLYPH_SPEAKERS },
                title: tr("Sound"),
                sub: out.map_or(tr("No output").into(), |o| o.name.clone()),
                on: !muted && out.is_some(),
                press: st.volume.map(|_| Press::Do(CtlAction::SpeakerMute)),
                page: Some(QuickPage::Sound),
            }
        }
        TileId::Power => {
            let saver = st.energy_saver == Some(true) || st.power == Some(power::Mode::Efficiency);
            let plan = || st.plans.iter().find(|p| p.active).map(|p| p.name.clone());
            let glyph = if saver { GLYPH_SAVER } else { GLYPH_MODES[st.power.map_or(1, |m| m as usize)] };
            let sub = st.power.map(|m| power::label(m).to_string()).or_else(plan).unwrap_or_default();
            WideSpec { id, glyph, title: tr("Power"), sub, on: saver, press: Some(Press::Page(QuickPage::Power)), page: Some(QuickPage::Power) }
        }
        _ => {
            let name = st.wifi_name.as_ref().filter(|_| st.wifi == Some(true));
            let page = st.wifi.map(|_| QuickPage::Wifi);
            match (st.wifi, name, &st.network) {
                (Some(on), Some(_), _) | (Some(on), None, None) => {
                    let sub = name.cloned().unwrap_or_else(|| if on { not_connected() } else { tr("Off").into() });
                    WideSpec { id, glyph: GLYPH_WIFI, title: tr("Wi-Fi"), sub, on, press: toggle(), page }
                }
                // On a cable what that is called says more than Wi-Fi without a
                // network. A press leads to where both are.
                (_, _, cable) => {
                    let press = page.map_or(Press::Do(CtlAction::NetworkSettings), Press::Page);
                    WideSpec { id, glyph: GLYPH_CABLE, title: tr("Network"), sub: cable.clone().unwrap_or_else(not_connected), on: cable.is_some(), press: Some(press), page }
                }
            }
        }
    }
}

/// The service call for flipping a tile, and the new value to show.
pub fn flip(st: &mut ControlsState, id: TileId) -> Option<ControlAction> {
    use super::access::AccessItem;
    fn toggle(v: &mut Option<bool>) -> Option<bool> {
        let on = !(*v)?;
        *v = Some(on);
        Some(on)
    }
    Some(match id {
        TileId::Wifi => ControlAction::Wifi(toggle(&mut st.wifi)?),
        TileId::Bluetooth => ControlAction::Bluetooth(toggle(&mut st.bluetooth)?),
        TileId::Airplane => ControlAction::Airplane(toggle(&mut st.airplane)?),
        TileId::NightLight => ControlAction::NightLight(toggle(&mut st.night_light)?),
        TileId::Hotspot => ControlAction::Hotspot(toggle(&mut st.hotspot)?),
        TileId::Nearby => ControlAction::Nearby(toggle(&mut st.nearby)?),
        TileId::EnergySaver => ControlAction::EnergySaver(toggle(&mut st.energy_saver)?),
        TileId::Mic => ControlAction::MicMute(toggle(&mut st.mic_muted)?),
        TileId::Quiet => ControlAction::Quiet(toggle(&mut st.quiet)?),
        TileId::Captions => ControlAction::Access(AccessItem::LiveCaptions, toggle(&mut st.access.live_captions)?),
        TileId::Hdr => ControlAction::Hdr(toggle(&mut st.hdr)?),
        TileId::Focus | TileId::Accessibility | TileId::Cast | TileId::Project | TileId::Sound | TileId::Power | TileId::Dark | TileId::Screenshot | TileId::Picker => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::audio::Output;

    fn state() -> ControlsState {
        ControlsState { wifi: Some(true), wifi_name: Some("Home".into()), bluetooth: Some(false), mic_muted: Some(false), volume: Some((0.2, false)), ..ControlsState::default() }
    }

    #[test]
    fn wifi_says_its_network_and_a_cable_what_it_is_called() {
        let of = |st: &ControlsState| {
            let w = wide(TileId::Wifi, st);
            (w.title, w.sub, w.on, w.press)
        };
        let toggle = Some(Press::Do(CtlAction::Toggle(TileId::Wifi)));
        assert_eq!(of(&state()), ("Wi-Fi", "Home".into(), true, toggle.clone()));
        let off = ControlsState { wifi: Some(false), ..state() };
        assert_eq!(of(&off), ("Wi-Fi", "Off".into(), false, toggle.clone()));
        let alone = ControlsState { wifi_name: None, ..state() };
        assert_eq!(of(&alone), ("Wi-Fi", "Not connected".into(), true, toggle));
        let cable = ControlsState { network: Some("Lan".into()), ..alone };
        assert_eq!(of(&cable), ("Network", "Lan".into(), true, Some(Press::Page(QuickPage::Wifi))));
        // No radio at all: Windows' own page.
        let desktop = ControlsState { wifi: None, ..cable };
        assert_eq!(of(&desktop), ("Network", "Lan".into(), true, Some(Press::Do(CtlAction::NetworkSettings))));
        assert_eq!(wide(TileId::Wifi, &desktop).page, None);
    }

    #[test]
    fn bluetooth_says_what_is_connected_and_how_full_it_is() {
        let of = |st: ControlsState| wide(TileId::Bluetooth, &st).sub;
        let buds = |pct| ControlsState { bluetooth: Some(true), bt_connected: Some(("Buds".into(), pct)), ..state() };
        assert_eq!(of(buds(Some(80))), "80% \u{00B7} Buds");
        assert_eq!(of(buds(None)), "Buds");
        assert_eq!(of(ControlsState { bt_connected: None, ..buds(None) }), "On");
        assert_eq!(of(ControlsState { bluetooth: Some(false), ..buds(None) }), "Off", "off: nothing is connected");
        let none = wide(TileId::Bluetooth, &ControlsState { bluetooth: None, ..state() });
        assert_eq!((none.press, none.page), (None, None));
    }

    #[test]
    fn sound_is_on_unless_it_is_muted() {
        let out = Output { name: "Buds".into(), default: true, headphones: true, ..Output::default() };
        let st = ControlsState { outputs: vec![out], ..state() };
        let w = wide(TileId::Sound, &st);
        assert_eq!((w.glyph, w.sub.as_str(), w.on), (GLYPH_HEADPHONES, "Buds", true));
        assert!(!wide(TileId::Sound, &ControlsState { volume: Some((0.5, true)), ..st }).on);
        assert_eq!(wide(TileId::Sound, &state()).sub, "No output");
    }

    #[test]
    fn missing_hardware_goes_last_and_a_flip_of_it_does_nothing() {
        let mut st = state();
        assert_eq!(tile(TileId::Hotspot, &st, true).state, TileState::Missing);
        assert_eq!(flip(&mut st, TileId::Hotspot), None);
        assert_eq!(flip(&mut st, TileId::Bluetooth), Some(ControlAction::Bluetooth(true)));
        assert_eq!(st.bluetooth, Some(true));
        assert_eq!(flip(&mut st, TileId::Mic), Some(ControlAction::MicMute(true)));
        let bare = ControlsState::default();
        let order: Vec<TileId> = present_first(IN_TAB.map(|id| tile(id, &bare, true)).to_vec()).iter().take(5).map(|t| t.id).collect();
        assert_eq!(order, [TileId::Focus, TileId::Dark, TileId::Accessibility, TileId::Cast, TileId::Project]);
    }

    #[test]
    fn every_tile_is_somewhere_and_none_twice() {
        let above: Vec<TileId> = ABOVE_DOCK.concat();
        for list in [&above[..], &IN_TAB[..]] {
            assert!(list.iter().enumerate().all(|(i, t)| !list[..i].contains(t) && !WIDE.contains(t)));
        }
        // What the tab leaves out is reached elsewhere on the island.
        let only_above: Vec<TileId> = above.iter().copied().filter(|t| !IN_TAB.contains(t)).collect();
        assert_eq!(only_above, [TileId::Screenshot, TileId::Picker, TileId::Captions, TileId::Hdr]);
        assert!(IN_TAB.iter().all(|t| above.contains(t)));
    }

    #[test]
    fn a_tile_that_does_something_once_is_no_switch() {
        let st = state();
        assert_eq!(tile(TileId::Screenshot, &st, true).on(), None);
        assert_eq!(tile(TileId::Cast, &st, true).on(), None);
        assert_eq!((tile(TileId::Dark, &st, true).on(), tile(TileId::Dark, &st, false).on()), (Some(true), Some(false)));
        assert_eq!((tile(TileId::Dark, &st, true).word, tile(TileId::Dark, &st, false).word), ("Dark", "Light"));
    }
}
