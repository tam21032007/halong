//! How the PC uses its power: the mode (the slider in Windows' power settings)
//! and the power plans. Windows can take a third of a second to say which are
//! on, so they are only read on a thread of their own.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::sync::OnceLock;

use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Power::{ACCESS_SCHEME, PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme};
use windows::core::{GUID, s, w};

use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Efficiency,
    Balanced,
    Performance,
}

pub const MODES: [Mode; 3] = [Mode::Efficiency, Mode::Balanced, Mode::Performance];

pub fn label(m: Mode) -> &'static str {
    match m {
        Mode::Efficiency => tr("Efficiency"),
        Mode::Balanced => tr("Balanced"),
        Mode::Performance => tr("Performance"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub id: u128,
    /// As Windows calls it, in its language.
    pub name: String,
    pub active: bool,
}

/// Windows' own names for the three places of the slider. "Better performance"
/// is only on some PCs, and counts as the last one.
const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const BETTER: GUID = GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f);
const BEST: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

fn mode_of(g: GUID) -> Mode {
    match g {
        EFFICIENCY => Mode::Efficiency,
        BEST | BETTER => Mode::Performance,
        _ => Mode::Balanced,
    }
}

fn guid_of(m: Mode) -> GUID {
    match m {
        Mode::Efficiency => EFFICIENCY,
        Mode::Balanced => GUID::zeroed(),
        Mode::Performance => BEST,
    }
}

/// The two calls for it, which Windows has had since 2017 without writing of
/// them. `None` where it hasn't.
struct Overlay {
    get: unsafe extern "system" fn(*mut GUID) -> u32,
    set: unsafe extern "system" fn(*const GUID) -> u32,
}

fn overlay() -> Option<&'static Overlay> {
    static CALLS: OnceLock<Option<Overlay>> = OnceLock::new();
    CALLS
        .get_or_init(|| unsafe {
            let dll = LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            // SAFETY: both take one GUID by its address and answer with an error number.
            Some(Overlay {
                get: std::mem::transmute(GetProcAddress(dll, s!("PowerGetEffectiveOverlayScheme"))?),
                set: std::mem::transmute(GetProcAddress(dll, s!("PowerSetActiveOverlayScheme"))?),
            })
        })
        .as_ref()
}

/// `None` when the plan in use has no modes.
fn mode() -> Option<Mode> {
    let mut g = GUID::zeroed();
    let r = unsafe { (overlay()?.get)(&mut g) };
    (r == 0).then(|| mode_of(g))
}

const REFUSED: &str = k!("Windows didn't change it");

pub fn set_mode(m: Mode) -> Result<(), String> {
    let done = overlay().is_some_and(|o| unsafe { (o.set)(&guid_of(m)) } == 0);
    if done { Ok(()) } else { Err(REFUSED.into()) }
}

fn active_plan() -> Option<GUID> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut p) != ERROR_SUCCESS || p.is_null() {
            return None;
        }
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p.cast())));
        Some(g)
    }
}

fn name_of(plan: &GUID) -> Option<String> {
    let mut b = [0u16; 256];
    let mut bytes = size_of_val(&b) as u32;
    let r = unsafe { PowerReadFriendlyName(None, Some(plan), None, None, Some(b.as_mut_ptr().cast()), &mut bytes) };
    let len = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    (r == ERROR_SUCCESS && len > 0).then(|| String::from_utf16_lossy(&b[..len]))
}

/// Nobody has this many.
const MOST: u32 = 32;

fn plans() -> Vec<Plan> {
    let active = active_plan();
    let each = |i: u32| {
        let (mut g, mut size) = (GUID::zeroed(), size_of::<GUID>() as u32);
        let r = unsafe { PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some((&raw mut g).cast()), &mut size) };
        (r == ERROR_SUCCESS).then_some(g)
    };
    (0..MOST).map_while(each).filter_map(|g| Some(Plan { id: g.to_u128(), name: name_of(&g)?, active: active == Some(g) })).collect()
}

pub fn set_plan(id: u128) -> Result<(), String> {
    let r = unsafe { PowerSetActiveScheme(None, Some(&GUID::from_u128(id))) };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(REFUSED.into()) }
}

/// What the page shows.
pub fn read() -> (Option<Mode>, Vec<Plan>) {
    (mode(), plans())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_leads_back_to_itself_and_anything_else_is_balanced() {
        for m in MODES {
            assert_eq!(mode_of(guid_of(m)), m);
        }
        assert_eq!(mode_of(BETTER), Mode::Performance);
        assert_eq!(mode_of(GUID::from_u128(7)), Mode::Balanced);
    }

    /// Only reads. The names are Windows' own, and one of them is in use.
    #[test]
    fn this_pcs_plans_can_be_read() {
        let (_, plans) = read();
        assert!(plans.iter().filter(|p| p.active).count() <= 1);
        assert!(plans.iter().all(|p| !p.name.is_empty() && !p.name.contains('\0')));
    }
}
