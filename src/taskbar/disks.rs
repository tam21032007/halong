//! How much room the drive Windows is on has and how busy it is, for its gauge.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::sync::Mutex;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE, IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER};
use windows::core::HSTRING;

use crate::events::{AppEvent, EventSender};

/// The drive's idle time and its clock when last asked: how busy it is needs two
/// looks.
static LAST: Mutex<Option<(i64, i64)>> = Mutex::new(None);

/// The drive Windows is on.
pub(super) fn letter() -> char {
    std::env::var("SystemDrive").ok().and_then(|d| d.chars().next()).filter(char::is_ascii_alphabetic).unwrap_or('C')
}

/// Reads it on a thread of its own; the answer is an `AppEvent::DockDisk`.
pub(super) fn read(activity: bool, tx: &EventSender) {
    let tx = tx.clone();
    crate::net::spawn("dock-disk", move || {
        let letter = letter();
        let (mut free, mut total) = (0u64, 0u64);
        let root = HSTRING::from(format!("{letter}:\\"));
        if unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None) }.is_err() {
            return;
        }
        let now = if activity { drive(letter).and_then(times) } else { None };
        let was = std::mem::replace(&mut *LAST.lock().unwrap_or_else(|e| e.into_inner()), now);
        // Where Windows doesn't count it, the gauge falls back to the room.
        let busy = now.map(|n| was.map_or(0.0, |w| busy(w, n)));
        tx.send(AppEvent::DockDisk { free, total, busy });
    });
}

/// The part of the time between two readings of (idle time, clock) that was
/// not idle.
fn busy(was: (i64, i64), now: (i64, i64)) -> f32 {
    let (idle, time) = (now.0 - was.0, now.1 - was.1);
    if time <= 0 {
        return 0.0;
    }
    (1.0 - idle as f64 / time as f64).clamp(0.0, 1.0) as f32
}

/// Asks a drive something that needs no rights and doesn't wake it up.
fn ask<T: Default>(path: &str, code: u32) -> Option<T> {
    unsafe {
        let h = CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None).ok()?;
        let (mut out, mut n) = (T::default(), 0u32);
        let done = DeviceIoControl(h, code, None, 0, Some((&raw mut out).cast()), size_of::<T>() as u32, Some(&mut n), None);
        let _ = CloseHandle(h);
        done.ok().map(|_| out)
    }
}

/// The number of the drive a letter is on. A volume over several drives has none.
fn drive(letter: char) -> Option<u32> {
    ask::<STORAGE_DEVICE_NUMBER>(&format!(r"\\.\{letter}:"), IOCTL_STORAGE_GET_DEVICE_NUMBER).map(|d| d.DeviceNumber)
}

fn times(n: u32) -> Option<(i64, i64)> {
    ask::<DISK_PERFORMANCE>(&format!(r"\\.\PhysicalDrive{n}"), IOCTL_DISK_PERFORMANCE).map(|p| (p.IdleTime, p.QueryTime))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_is_the_time_not_idle() {
        assert_eq!(busy((0, 0), (75, 100)), 0.25);
        assert_eq!(busy((10, 100), (10, 200)), 1.0);
        assert_eq!(busy((0, 0), (0, 0)), 0.0, "asked twice at once");
        assert_eq!(busy((0, 0), (120, 100)), 0.0, "never less than none");
    }

    #[test]
    fn the_drive_windows_is_on_has_a_letter() {
        assert!(letter().is_ascii_alphabetic());
    }
}
