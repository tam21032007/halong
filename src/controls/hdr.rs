//! Brightness of screens on a cable while they show HDR. Many take a value
//! over the cable then and do nothing with it, so this is the brightness
//! Windows has for ordinary content, as in its Settings under Display, HDR.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE, DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_PATH_TARGET_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, LUID};

/// Windows counts this brightness in thousandths of 80 nits. Its own slider has
/// a hundred steps, from 80 to 480 nits.
const DIMMEST: u32 = 1000;
const STEP: u32 = 50;

fn level_of(white: u32) -> f32 {
    (white.saturating_sub(DIMMEST) as f32 / STEP as f32 / 100.0).min(1.0)
}

fn white_of(level: f32) -> u32 {
    DIMMEST + STEP * (level.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`, which tells HDR from a wide range
/// of colours.
#[repr(C)]
struct ColorInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    encoding: u32,
    bits: u32,
    mode: u32,
}

#[repr(C)]
struct SetWhite {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    white: u32,
    last: u8,
}

const COLOR_INFO: i32 = 15;
const HDR: u32 = 2;
/// In the older answer: "advanced colour" is on.
const ADVANCED_ON: u32 = 2;
/// Not documented, though Twinkle Tray uses it too. So the answer is always
/// checked, and after a no it isn't asked again.
const SET_WHITE: i32 = 0xFFFF_FFEE_u32 as i32;
static REFUSED: AtomicBool = AtomicBool::new(false);

/// Where a question goes: a graphics card, and a cable of it.
#[derive(Clone, Copy)]
struct Target {
    adapter: LUID,
    id: u32,
}

fn header<T>(kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, t: Target) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: size_of::<T>() as u32, adapterId: t.adapter, id: t.id }
}

/// A screen wired into the computer itself keeps its own brightness, with HDR
/// too.
fn built_in(t: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    [
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
    ]
    .contains(&t)
}

fn shows_hdr(t: Target) -> bool {
    unsafe {
        let mut c = ColorInfo { header: header::<ColorInfo>(DISPLAYCONFIG_DEVICE_INFO_TYPE(COLOR_INFO), t), flags: 0, encoding: 0, bits: 0, mode: 0 };
        if DisplayConfigGetDeviceInfo(&mut c.header) == 0 {
            return c.mode == HDR;
        }
        // Older versions of Windows only know "advanced colour".
        let header = header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, t);
        let mut c = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO { header, ..Default::default() };
        DisplayConfigGetDeviceInfo(&mut c.header) == 0 && c.Anonymous.value & ADVANCED_ON != 0
    }
}

/// `DISPLAYCONFIG_SET_HDR_STATE`, and the older way to say the same.
#[repr(C)]
struct SetOn {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    on: u32,
}

const SET_HDR: i32 = 16;
/// In the newer answer: the screen can show HDR.
const CAN_HDR: u32 = 1 << 4;
/// In the older one: it can show "advanced colour".
const CAN_ADVANCED: u32 = 1;

fn can_hdr(t: Target) -> bool {
    unsafe {
        let mut c = ColorInfo { header: header::<ColorInfo>(DISPLAYCONFIG_DEVICE_INFO_TYPE(COLOR_INFO), t), flags: 0, encoding: 0, bits: 0, mode: 0 };
        if DisplayConfigGetDeviceInfo(&mut c.header) == 0 {
            return c.flags & CAN_HDR != 0;
        }
        let header = header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, t);
        let mut c = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO { header, ..Default::default() };
        DisplayConfigGetDeviceInfo(&mut c.header) == 0 && c.Anonymous.value & CAN_ADVANCED != 0
    }
}

/// What is behind the screen `name`, wired in or not.
fn behind(name: &str) -> Vec<Target> {
    paths().iter().filter(|p| name_of(p).as_deref() == Some(name)).map(|p| target_of(&p.targetInfo)).collect()
}

/// Whether the screen `name` shows HDR; `None`: it can't.
pub fn is_on(name: &str) -> Option<bool> {
    let all = behind(name);
    all.iter().any(|t| can_hdr(*t)).then(|| all.iter().any(|t| shows_hdr(*t)))
}

/// Turns it on or off there. Whether Windows did.
pub fn switch(name: &str, on: bool) -> bool {
    let set = |t: Target, kind: DISPLAYCONFIG_DEVICE_INFO_TYPE| {
        let s = SetOn { header: header::<SetOn>(kind, t), on: u32::from(on) };
        (unsafe { DisplayConfigSetDeviceInfo(&s.header) }) == 0
    };
    let can: Vec<Target> = behind(name).into_iter().filter(|t| can_hdr(*t)).collect();
    !can.is_empty() && can.into_iter().all(|t| set(t, DISPLAYCONFIG_DEVICE_INFO_TYPE(SET_HDR)) || set(t, DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE))
}

/// Whether the screen `name` is the computer's own.
pub fn is_built_in(name: &str) -> bool {
    paths().iter().any(|p| built_in(p.targetInfo.outputTechnology) && name_of(p).as_deref() == Some(name))
}

fn paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    unsafe {
        let (mut n, mut k) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut k) != ERROR_SUCCESS {
            return Vec::new();
        }
        let (mut paths, mut modes) = (vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); k as usize]);
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut n, paths.as_mut_ptr(), &mut k, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return Vec::new();
        }
        paths.truncate(n as usize);
        paths
    }
}

/// What GDI calls the screen a path leads to: `\\.\DISPLAY1`.
fn name_of(p: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let from = Target { adapter: p.sourceInfo.adapterId, id: p.sourceInfo.id };
    let header = header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, from);
    let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header, ..Default::default() };
    let there = unsafe { DisplayConfigGetDeviceInfo(&mut s.header) } == 0;
    let len = s.viewGdiDeviceName.iter().position(|c| *c == 0).unwrap_or(s.viewGdiDeviceName.len());
    there.then(|| String::from_utf16_lossy(&s.viewGdiDeviceName[..len]))
}

fn target_of(t: &DISPLAYCONFIG_PATH_TARGET_INFO) -> Target {
    Target { adapter: t.adapterId, id: t.id }
}

/// The screens on a cable that show HDR now, each with what is behind it: more
/// than one when it is duplicated.
fn screens() -> Vec<(String, Target)> {
    if REFUSED.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let on_cable = |p: &DISPLAYCONFIG_PATH_INFO| !built_in(p.targetInfo.outputTechnology) && shows_hdr(target_of(&p.targetInfo));
    paths().iter().filter(|p| on_cable(p)).filter_map(|p| Some((name_of(p)?, target_of(&p.targetInfo)))).collect()
}

/// Their names, as GDI has them.
pub fn names() -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for (name, _) in screens() {
        if !all.contains(&name) {
            all.push(name);
        }
    }
    all
}

fn targets(name: &str) -> impl Iterator<Item = Target> {
    screens().into_iter().filter(move |(n, _)| n == name).map(|(_, t)| t)
}

/// 0..=1, as Windows' slider stands.
pub fn get(name: &str) -> Option<f32> {
    targets(name).find_map(|t| {
        let header = header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, t);
        let mut w = DISPLAYCONFIG_SDR_WHITE_LEVEL { header, ..Default::default() };
        (unsafe { DisplayConfigGetDeviceInfo(&mut w.header) } == 0).then(|| level_of(w.SDRWhiteLevel))
    })
}

pub fn set(name: &str, level: f32) -> bool {
    let mut done = false;
    for t in targets(name) {
        let s = SetWhite { header: header::<SetWhite>(DISPLAYCONFIG_DEVICE_INFO_TYPE(SET_WHITE), t), white: white_of(level), last: 1 };
        if unsafe { DisplayConfigSetDeviceInfo(&s.header) } != 0 {
            crate::log::debug("brightness: Windows doesn't take the one for HDR");
            REFUSED.store(true, Ordering::Relaxed);
            return false;
        }
        done = true;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_of_an_hdr_screen_is_that_of_windows_slider() {
        assert_eq!((level_of(1000), level_of(3500), level_of(6000)), (0.0, 0.5, 1.0));
        assert_eq!((white_of(0.0), white_of(0.5), white_of(1.0)), (1000, 3500, 6000));
        assert_eq!((level_of(0), level_of(9000), white_of(-1.0), white_of(2.0)), (0.0, 1.0, 1000, 6000));
        for n in 0..=100 {
            assert_eq!(white_of(level_of(1000 + 50 * n)), 1000 + 50 * n);
        }
    }

    #[test]
    fn structures_have_the_size_windows_expects() {
        assert_eq!((size_of::<ColorInfo>(), size_of::<SetWhite>(), size_of::<SetOn>()), (36, 28, 24));
    }

    /// Only reads.
    #[test]
    fn a_screen_that_shows_no_hdr_has_no_such_brightness() {
        assert_eq!(get(r"\\.\NO-SUCH-SCREEN"), None);
        for name in names() {
            assert!(name.starts_with(r"\\.\"));
            assert!(get(&name).is_none_or(|l| (0.0..=1.0).contains(&l)));
        }
    }
}
