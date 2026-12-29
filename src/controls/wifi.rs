//! The Wi-Fi network list shown inside the island, through Windows' native
//! Wi-Fi API: scan, join a network (by its saved profile, or with the password
//! typed here), disconnect. The first list may wait for the user: Windows asks
//! them for permission.
//!
//! A typed password goes to Windows and nowhere else: it is never logged or
//! kept (`Secret`). Joining with one is from Smooth (GPL-3.0-only), changed
//! since.

use crate::i18n::trf;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    DOT11_AUTH_ALGO_80211_OPEN, DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA_PSK, DOT11_AUTH_ALGO_WPA3_SAE, DOT11_AUTH_ALGORITHM, DOT11_BSS_TYPE, DOT11_CIPHER_ALGO_TKIP, DOT11_CIPHER_ALGORITHM,
    WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE, WLAN_AVAILABLE_NETWORK_LIST,
    WLAN_CONNECTION_ATTRIBUTES, WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST, WLAN_INTERFACE_STATE, WLAN_INTF_OPCODE, WlanCloseHandle,
    WlanConnect, WlanDeleteProfile, WlanDisconnect, WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList, WlanOpenHandle, WlanQueryInterface, WlanScan, WlanSetProfile,
    dot11_BSS_type_infrastructure, wlan_connection_mode_profile, wlan_interface_state_connected, wlan_interface_state_not_ready, wlan_intf_opcode_current_connection,
    wlan_intf_opcode_interface_state,
};
use windows::core::{GUID, HSTRING, PCWSTR};

/// One row. A secured and an open network with the same name are two rows,
/// so a look-alike open network can't stand in for a secured one.
#[derive(Clone, Debug, PartialEq)]
pub struct WifiNet {
    pub ssid: String,
    /// 0..=4, like Windows' signal icon.
    pub bars: u8,
    pub secure: bool,
    pub connected: bool,
    /// Joining it takes a password Windows doesn't have yet, and one that can
    /// be typed here: not a company's, with names and certificates.
    pub asks: bool,
}

/// Something that must not be seen: `Debug` says nothing of it, and its memory
/// is wiped when it goes.
#[derive(Clone, PartialEq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: String) -> Secret {
        Secret(s)
    }

    fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe_text(std::mem::take(&mut self.0));
    }
}

/// Zeroes, in a way the compiler doesn't take for useless.
fn wipe<T: Default>(all: &mut [T]) {
    for v in all {
        // SAFETY: a plain write to a place we have.
        unsafe { std::ptr::write_volatile(v, T::default()) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Zeroes a text's memory as it goes, also behind its end, where letters stay
/// that were taken back.
pub(crate) fn wipe_text(text: String) {
    let mut all = text.into_bytes();
    all.resize(all.capacity(), 0);
    wipe(&mut all);
}

/// Hidden networks dropped, one row per name and security (connected, else
/// strongest), connected first, then by signal, then by name.
pub fn tidy_networks(nets: Vec<WifiNet>) -> Vec<WifiNet> {
    let mut out: Vec<WifiNet> = Vec::new();
    for n in nets.into_iter().filter(|n| !n.ssid.is_empty()) {
        match out.iter_mut().find(|o| o.ssid == n.ssid && o.secure == n.secure) {
            Some(o) => {
                // Windows lists one it has a profile for a second time without it.
                let asks = o.asks && n.asks;
                if (n.connected, n.bars) > (o.connected, o.bars) {
                    *o = n;
                }
                o.asks = asks;
            }
            None => out.push(n),
        }
    }
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.bars.cmp(&a.bars)).then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase())));
    out
}

/// Windows' 0..=100 signal quality as its four signal bars.
pub fn bars_of(quality: u32) -> u8 {
    match quality {
        0 => 0,
        1..=25 => 1,
        26..=50 => 2,
        51..=75 => 3,
        _ => 4,
    }
}

/// An SSID is up to 32 raw bytes; only `len` of them are the name.
pub fn ssid_text(len: u32, raw: &[u8; 32]) -> String {
    let n = usize::try_from(len).unwrap_or(usize::MAX).min(raw.len());
    String::from_utf8_lossy(&raw[..n]).into_owned()
}

/// The error `connect` gives for one that takes more than a password.
pub const NEEDS_PASSWORD: &str = k!("Needs a password: opening Windows' Wi-Fi list");
pub const WRONG_PASSWORD: &str = k!("Couldn't connect: check the password");
/// Windows hides nearby networks from apps while location is off.
pub const LOCATION_OFF: &str = k!("Turn on location for desktop apps to see networks");

const CLIENT_VERSION: u32 = 2;

/// A network as Windows lists it: the row, plus what joining it needs.
struct Seen {
    net: WifiNet,
    /// The saved profile's name, null-terminated.
    profile: Option<Vec<u16>>,
    bss: DOT11_BSS_TYPE,
    auth: DOT11_AUTH_ALGORITHM,
    cipher: DOT11_CIPHER_ALGORITHM,
}

/// Being joined with a profile made for it just now, which goes again if that
/// doesn't work: with a wrong password in it, nobody would be asked for the
/// right one.
#[derive(Clone, Debug, PartialEq)]
pub struct Joining {
    pub ssid: String,
    profile: String,
}

/// How a network is protected, in the words of Windows' profiles, for those
/// that take a password and nothing else.
fn protection(auth: DOT11_AUTH_ALGORITHM) -> Option<&'static str> {
    Some(match auth {
        DOT11_AUTH_ALGO_WPA3_SAE => "WPA3SAE",
        DOT11_AUTH_ALGO_RSNA_PSK => "WPA2PSK",
        DOT11_AUTH_ALGO_WPA_PSK => "WPAPSK",
        _ => return None,
    })
}

/// What kind of key was typed: a password, or the 64 digits made from one.
/// `None`: too short or too long to be right.
fn key_kind(auth: DOT11_AUTH_ALGORITHM, password: &str) -> Option<&'static str> {
    let n = password.len();
    match auth {
        // The newer way takes any length.
        DOT11_AUTH_ALGO_WPA3_SAE => (n > 0).then_some("passPhrase"),
        _ if n == 64 && password.bytes().all(|b| b.is_ascii_hexdigit()) => Some("networkKey"),
        _ => (8..=63).contains(&n).then_some("passPhrase"),
    }
}

/// The profile Windows wants for a network: its description in XML. `None` for
/// one that takes more than a password, or a password that can't be right.
fn profile_for(name: &str, ssid: &str, password: &Secret, auth: DOT11_AUTH_ALGORITHM, cipher: DOT11_CIPHER_ALGORITHM) -> Option<Secret> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let (auth_name, encryption, mode, key) = if auth == DOT11_AUTH_ALGO_80211_OPEN {
        // Anybody can put up an open network with the same name: it is never
        // joined unasked.
        ("open", "none", "manual", Secret::new(String::new()))
    } else {
        let encryption = if cipher == DOT11_CIPHER_ALGO_TKIP && auth != DOT11_AUTH_ALGO_WPA3_SAE { "TKIP" } else { "AES" };
        let kind = key_kind(auth, password.text())?;
        let typed = Secret::new(esc(password.text()));
        let key = format!("<sharedKey><keyType>{kind}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", typed.text());
        (protection(auth)?, encryption, "auto", Secret::new(key))
    };
    let (name, ssid, key) = (esc(name), esc(ssid), key.text());
    Some(Secret::new(format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><name>{ssid}</name></SSID></SSIDConfig>\
         <connectionType>ESS</connectionType><connectionMode>{mode}</connectionMode><MSM><security><authEncryption><authentication>{auth_name}</authentication><encryption>{encryption}</encryption>\
         <useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>"
    )))
}

fn seen_from(n: &WLAN_AVAILABLE_NETWORK) -> Seen {
    let name = &n.strProfileName;
    let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    let profile = (n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0 && len > 0).then(|| {
        let mut v = name[..len].to_vec();
        v.push(0);
        v
    });
    let secure = n.bSecurityEnabled.as_bool();
    Seen {
        net: WifiNet {
            ssid: ssid_text(n.dot11Ssid.uSSIDLength, &n.dot11Ssid.ucSSID),
            bars: bars_of(n.wlanSignalQuality),
            secure,
            connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
            asks: secure && profile.is_none() && protection(n.dot11DefaultAuthAlgorithm).is_some(),
        },
        profile,
        bss: n.dot11BssType,
        auth: n.dot11DefaultAuthAlgorithm,
        cipher: n.dot11DefaultCipherAlgorithm,
    }
}

/// Which of the adapters to use: one that is on a network, else one that can be.
fn best_adapter(states: &[WLAN_INTERFACE_STATE]) -> Option<usize> {
    let at = |f: &dyn Fn(WLAN_INTERFACE_STATE) -> bool| states.iter().position(|s| f(*s));
    at(&|s| s == wlan_interface_state_connected).or_else(|| at(&|s| s != wlan_interface_state_not_ready)).or_else(|| (!states.is_empty()).then_some(0))
}

pub struct Wifi {
    handle: HANDLE,
    iface: GUID,
}

// SAFETY: the handle stands for a connection to Windows' Wi-Fi service, whose
// functions may be called from any thread; nothing else in here changes.
unsafe impl Send for Wifi {}
unsafe impl Sync for Wifi {}

impl Drop for Wifi {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.handle, None) };
    }
}

impl Wifi {
    /// None when there's no Wi-Fi adapter.
    pub fn open() -> Option<Wifi> {
        let (mut version, mut handle) = (0u32, HANDLE::default());
        if unsafe { WlanOpenHandle(CLIENT_VERSION, None, &mut version, &mut handle) } != 0 {
            return None;
        }
        let mut w = Wifi { handle, iface: GUID::zeroed() };
        unsafe {
            let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            if WlanEnumInterfaces(handle, None, &mut list) != 0 || list.is_null() {
                return None;
            }
            let first = std::ptr::addr_of!((*list).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>();
            let all = std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize);
            let states: Vec<WLAN_INTERFACE_STATE> = all.iter().map(|i| i.isState).collect();
            let best = best_adapter(&states).map(|i| all[i].InterfaceGuid);
            WlanFreeMemory(list.cast());
            w.iface = best?;
        }
        Some(w)
    }

    /// Starts a scan; Windows fills in the results over the next few seconds.
    pub fn scan(&self) {
        unsafe { WlanScan(self.handle, &self.iface, None, None, None) };
    }

    fn seen(&self) -> Result<Vec<Seen>, String> {
        unsafe {
            let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            let r = WlanGetAvailableNetworkList(self.handle, &self.iface, 0, None, &mut list);
            if r == ERROR_ACCESS_DENIED.0 {
                return Err(LOCATION_OFF.into());
            }
            if r != 0 || list.is_null() {
                return Err(k!("Windows couldn't list Wi-Fi networks").into());
            }
            let first = std::ptr::addr_of!((*list).Network).cast::<WLAN_AVAILABLE_NETWORK>();
            let items = std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize);
            let out = items.iter().map(seen_from).collect();
            WlanFreeMemory(list.cast());
            Ok(out)
        }
    }

    pub fn networks(&self) -> Result<Vec<WifiNet>, String> {
        Ok(tidy_networks(self.seen()?.into_iter().map(|s| s.net).collect()))
    }

    /// The networks Windows sees now that are the row's: of its name, and as
    /// secured. A look-alike is another.
    fn those(&self, want: &WifiNet) -> Result<Vec<Seen>, String> {
        let same: Vec<Seen> = self.seen()?.into_iter().filter(|s| s.net.ssid == want.ssid && s.net.secure == want.secure).collect();
        if same.is_empty() { Err(trf("{} is out of range", &[&want.ssid])) } else { Ok(same) }
    }

    /// Joins the row's network through its saved profile. The profile carries
    /// the network's security, so Windows won't join a look-alike with the same
    /// name. An open one without a profile gets one; for one that takes more
    /// than a password the caller opens Windows' own list.
    pub fn connect(&self, want: &WifiNet) -> Result<Option<Joining>, String> {
        let same = self.those(want)?;
        if let Some((s, profile)) = same.iter().find_map(|s| s.profile.as_ref().map(|p| (s, p))) {
            return self.join(&want.ssid, profile, s.bss).map(|()| None);
        }
        if want.secure {
            return Err(NEEDS_PASSWORD.into());
        }
        self.connect_new(want, &Secret::new(String::new())).map(Some)
    }

    /// Joins one Windows doesn't know yet, with the password typed for it.
    pub fn connect_new(&self, want: &WifiNet, password: &Secret) -> Result<Joining, String> {
        let same = self.those(want)?;
        let takes = |s: &&Seen| if want.secure { protection(s.auth).is_some() } else { s.auth == DOT11_AUTH_ALGO_80211_OPEN };
        let Some(s) = same.iter().find(takes) else { return Err(NEEDS_PASSWORD.into()) };
        // Windows may have a profile of this name for another network, a
        // look-alike's too: that one stays as it is.
        for n in 1..=9 {
            let name = if n == 1 { want.ssid.clone() } else { format!("{} {n}", want.ssid) };
            let xml = profile_for(&name, &want.ssid, password, s.auth, s.cipher).ok_or(WRONG_PASSWORD)?;
            let mut wide: Vec<u16> = xml.text().encode_utf16().chain([0]).collect();
            let mut why = 0;
            let r = unsafe { WlanSetProfile(self.handle, &self.iface, 0, PCWSTR(wide.as_ptr()), None, false, None, &mut why) };
            wipe(&mut wide);
            match r {
                0 => {
                    let joining = Joining { ssid: want.ssid.clone(), profile: name };
                    let wide: Vec<u16> = joining.profile.encode_utf16().chain([0]).collect();
                    return match self.join(&want.ssid, &wide, dot11_BSS_type_infrastructure) {
                        Ok(()) => Ok(joining),
                        Err(e) => {
                            self.forget(&joining);
                            Err(e)
                        }
                    };
                }
                r if r == ERROR_ALREADY_EXISTS.0 => {}
                r => {
                    // Numbers only: Windows' reason says what it didn't like.
                    crate::log::debug(&format!("Wi-Fi: a new profile was refused: {r}, reason {why}"));
                    return Err(if want.secure { WRONG_PASSWORD.into() } else { trf("Windows couldn't join {}", &[&want.ssid]) });
                }
            }
        }
        Err(trf("Windows couldn't join {}", &[&want.ssid]))
    }

    fn join(&self, ssid: &str, profile: &[u16], bss: DOT11_BSS_TYPE) -> Result<(), String> {
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(profile.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: bss,
            dwFlags: 0,
        };
        match unsafe { WlanConnect(self.handle, &self.iface, &params, None) } {
            0 => Ok(()),
            _ => Err(trf("Windows couldn't join {}", &[&ssid])),
        }
    }

    /// Takes the profile made for it away again.
    pub fn forget(&self, j: &Joining) {
        unsafe { WlanDeleteProfile(self.handle, &self.iface, &HSTRING::from(&j.profile), None) };
    }

    pub fn disconnect(&self) {
        unsafe { WlanDisconnect(self.handle, &self.iface, None) };
    }

    /// Whether the adapter is on a network now. Asked of the adapter itself,
    /// so it answers with Wi-Fi switched off (as "no") and with Location off,
    /// when Windows won't list networks. Unreadable counts as on none.
    pub fn joined(&self) -> bool {
        self.query(wlan_intf_opcode_interface_state, |p| unsafe { *p.cast::<WLAN_INTERFACE_STATE>() }) == Some(wlan_interface_state_connected)
    }

    /// The name of the network it is on; None when Windows won't say
    /// (Location off for apps) or it is on none.
    pub fn joined_name(&self) -> Option<String> {
        self.query(wlan_intf_opcode_current_connection, |p| {
            let ssid = unsafe { &(*p.cast::<WLAN_CONNECTION_ATTRIBUTES>()).wlanAssociationAttributes.dot11Ssid };
            ssid_text(ssid.uSSIDLength, &ssid.ucSSID)
        })
        .filter(|s| !s.is_empty())
    }

    /// One answer about the adapter, read by `read` before Windows' copy is freed.
    fn query<T>(&self, what: WLAN_INTF_OPCODE, read: impl FnOnce(*const core::ffi::c_void) -> T) -> Option<T> {
        let (mut size, mut data) = (0u32, std::ptr::null_mut());
        let r = unsafe { WlanQueryInterface(self.handle, &self.iface, what, None, &mut size, &mut data, None) };
        if r != 0 || data.is_null() {
            return None;
        }
        let out = read(data.cast_const());
        unsafe { WlanFreeMemory(data) };
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use windows::Win32::NetworkManagement::WiFi::{
        DOT11_AUTH_ALGO_RSNA, DOT11_AUTH_ALGO_WPA, DOT11_AUTH_ALGO_WPA3, DOT11_AUTH_ALGO_WPA3_ENT, DOT11_CIPHER_ALGO_CCMP, DOT11_CIPHER_ALGO_NONE, wlan_interface_state_disconnected,
    };

    fn net(ssid: &str, bars: u8, connected: bool) -> WifiNet {
        WifiNet { ssid: ssid.into(), bars, secure: true, connected, asks: false }
    }

    /// Made-up words, as the text Windows would get.
    fn profile(ssid: &str, password: &str, auth: DOT11_AUTH_ALGORITHM, cipher: DOT11_CIPHER_ALGORITHM) -> Option<String> {
        profile_for(ssid, ssid, &Secret::new(password.into()), auth, cipher).map(|s| s.text().to_string())
    }

    #[test]
    fn a_password_is_never_shown_or_logged() {
        let s = Secret::new("hunter22".into());
        assert_eq!(format!("{s:?}"), "Secret");
        let a = super::super::service::ControlAction::WifiJoin(net("Home", 3, false), s.clone());
        let said = format!("{a:?}");
        assert!(said.contains("Home") && !said.contains("hunter"), "{said}");
        // Wiped, not only let go of.
        let mut b = *b"hunter22";
        wipe(&mut b);
        assert_eq!(b, [0; 8]);
    }

    #[test]
    fn an_open_network_is_joined_only_when_asked_for() {
        let p = profile("open", "", DOT11_AUTH_ALGO_80211_OPEN, DOT11_CIPHER_ALGO_NONE).unwrap();
        assert!(p.contains("<authentication>open</authentication><encryption>none</encryption>") && p.contains("<connectionMode>manual</connectionMode>") && !p.contains("sharedKey"), "{p}");
    }

    #[test]
    fn each_protection_has_its_profile() {
        let of = |auth, cipher| profile("home", "secret-1", auth, cipher).unwrap();
        for (auth, cipher, want) in [
            (DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP, "<authentication>WPA2PSK</authentication><encryption>AES</encryption>"),
            (DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_TKIP, "<authentication>WPA2PSK</authentication><encryption>TKIP</encryption>"),
            (DOT11_AUTH_ALGO_WPA_PSK, DOT11_CIPHER_ALGO_TKIP, "<authentication>WPAPSK</authentication><encryption>TKIP</encryption>"),
            (DOT11_AUTH_ALGO_WPA3_SAE, DOT11_CIPHER_ALGO_TKIP, "<authentication>WPA3SAE</authentication><encryption>AES</encryption>"),
        ] {
            let p = of(auth, cipher);
            assert!(p.contains(want) && p.contains("<connectionMode>auto</connectionMode>") && p.contains("<keyType>passPhrase</keyType>") && p.contains("<keyMaterial>secret-1</keyMaterial>"), "{want}");
        }
    }

    #[test]
    fn names_and_passwords_cannot_break_the_profile() {
        let p = profile("a<b>&\"c", "p&<w\">1234", DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP).unwrap();
        assert!(p.contains("<name>a&lt;b&gt;&amp;&quot;c</name>") && p.contains("<keyMaterial>p&amp;&lt;w&quot;&gt;1234</keyMaterial>"));
        // The profile's own name may differ from the network's.
        let other = profile_for("home 2", "home", &Secret::new("secret-1".into()), DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP).unwrap();
        assert!(other.text().contains("<name>home 2</name><SSIDConfig><SSID><name>home</name>"));
    }

    #[test]
    fn a_companys_network_and_a_password_that_cannot_be_right_are_refused() {
        for auth in [DOT11_AUTH_ALGO_RSNA, DOT11_AUTH_ALGO_WPA, DOT11_AUTH_ALGO_WPA3, DOT11_AUTH_ALGO_WPA3_ENT] {
            assert!(protection(auth).is_none() && profile("corp", "secret-1", auth, DOT11_CIPHER_ALGO_CCMP).is_none());
        }
        for auth in [DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA_PSK] {
            assert_eq!(["", "seven77", &"x".repeat(64)].map(|p| key_kind(auth, p)), [None; 3]);
            assert_eq!(key_kind(auth, &"0aF9".repeat(16)), Some("networkKey"));
        }
        assert_eq!((key_kind(DOT11_AUTH_ALGO_WPA3_SAE, ""), key_kind(DOT11_AUTH_ALGO_WPA3_SAE, "short")), (None, Some("passPhrase")));
    }

    #[test]
    fn one_windows_has_the_password_of_doesnt_ask_for_it() {
        let asks = |ssid: &str, asks| WifiNet { asks, ..net(ssid, 2, false) };
        // Known, and listed a second time as one Windows has just seen.
        let got = tidy_networks(vec![asks("Home", false), WifiNet { bars: 4, ..asks("Home", true) }, asks("Cafe", true)]);
        assert_eq!(got.iter().map(|n| (n.ssid.as_str(), n.bars, n.asks)).collect::<Vec<_>>(), [("Home", 4, false), ("Cafe", 2, true)]);
    }

    #[test]
    fn of_several_adapters_the_one_on_a_network_is_used() {
        let (on, off, out) = (wlan_interface_state_connected, wlan_interface_state_disconnected, wlan_interface_state_not_ready);
        assert_eq!(best_adapter(&[out, off, on]), Some(2));
        assert_eq!(best_adapter(&[out, off]), Some(1));
        assert_eq!((best_adapter(&[out]), best_adapter(&[])), (Some(0), None));
    }

    #[test]
    fn signal_quality_maps_to_windows_four_bars() {
        assert_eq!(bars_of(0), 0);
        assert_eq!(bars_of(10), 1);
        assert_eq!(bars_of(50), 2);
        assert_eq!(bars_of(70), 3);
        assert_eq!(bars_of(100), 4);
    }

    #[test]
    fn ssid_reads_only_its_length_and_never_past_32_bytes() {
        let mut raw = [b'x'; 32];
        raw[..4].copy_from_slice(b"Home");
        assert_eq!(ssid_text(4, &raw), "Home");
        assert_eq!(ssid_text(99, &raw).len(), 32);
        assert_eq!(ssid_text(0, &raw), "");
    }

    #[test]
    fn networks_are_deduped_and_the_connected_one_comes_first() {
        let got = tidy_networks(vec![
            net("Cafe", 2, false),
            net("", 4, false),
            net("Home", 1, true),
            net("Cafe", 4, false),
            net("Attic", 4, false),
        ]);
        assert_eq!(got, [net("Home", 1, true), net("Attic", 4, false), net("Cafe", 4, false)]);
    }

    #[test]
    fn an_open_network_using_a_secured_networks_name_gets_its_own_row() {
        let open = WifiNet { secure: false, ..net("Home", 4, false) };
        let got = tidy_networks(vec![net("Home", 2, false), open.clone()]);
        assert_eq!(got, [open, net("Home", 2, false)]);
    }
}
