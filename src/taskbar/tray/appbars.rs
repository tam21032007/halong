//! App bars of other programs (a second bar, a docked tool) while our window
//! stands before Windows' taskbar.
//!
//! A program asks for its strip with `SHAppBarMessage`. What it says lies in
//! memory shared with whichever process owns the first `Shell_TrayWnd`: ours.
//! Passed on as it is, Explorer can't open it, and the program gets no strip.
//! So it is laid out again for Explorer, and Explorer's answer copied back.
//! The layout isn't documented. It is known from the notes of the ManagedShell
//! project (github.com/cairoshell/ManagedShell), and a message that looks
//! otherwise is passed on untouched.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA};
use windows::core::{BOOL, s, w};

/// `COPYDATASTRUCT::dwData` of an app bar message.
pub const DATA_APPBAR: usize = 0;
/// How long Explorer gets to answer.
const ANSWER_MS: u32 = 2000;

#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarData {
    size: u32,
    hwnd: u32,
    callback: u32,
    edge: u32,
    rect: RECT,
    param: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarMsg {
    data: AppBarData,
    message: u32,
    _pad0: u32,
    /// The shared memory, and whose it is.
    shared: i64,
    source_pid: u32,
    _pad1: u32,
}

type AllocShared = unsafe extern "system" fn(*const c_void, u32, u32) -> *mut c_void;
type LockShared = unsafe extern "system" fn(*mut c_void, u32) -> *mut c_void;
type UnlockShared = unsafe extern "system" fn(*mut c_void) -> BOOL;
type FreeShared = unsafe extern "system" fn(*mut c_void, u32) -> BOOL;

/// Windows' functions for such memory. They are exported by name only.
struct Shared {
    alloc: AllocShared,
    lock: LockShared,
    unlock: UnlockShared,
    free: FreeShared,
}

fn shared() -> Option<&'static Shared> {
    static FOUND: OnceLock<Option<Shared>> = OnceLock::new();
    type Any = unsafe extern "system" fn() -> isize;
    let find = || unsafe {
        let m = LoadLibraryExW(w!("shlwapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        // SAFETY: the signatures as in shlwapi.h (SHAllocShared and the others).
        Some(Shared {
            alloc: std::mem::transmute::<Any, AllocShared>(GetProcAddress(m, s!("SHAllocShared"))?),
            lock: std::mem::transmute::<Any, LockShared>(GetProcAddress(m, s!("SHLockShared"))?),
            unlock: std::mem::transmute::<Any, UnlockShared>(GetProcAddress(m, s!("SHUnlockShared"))?),
            free: std::mem::transmute::<Any, FreeShared>(GetProcAddress(m, s!("SHFreeShared"))?),
        })
    };
    FOUND.get_or_init(find).as_ref()
}

/// Whether this is the layout we know, with memory to lay out again.
fn is_known(bytes: usize, msg: &AppBarMsg) -> bool {
    bytes == size_of::<AppBarMsg>() && msg.data.size as usize == size_of::<AppBarData>() && msg.shared != 0 && msg.source_pid != 0
}

/// Passes an app bar message on to Windows' taskbar at `tray`. `None`: it is
/// none we know, and has to go on as it is.
///
/// # Safety
/// `cds` is that of a `WM_COPYDATA` which is being handled.
pub unsafe fn forward(tray: HWND, wp: WPARAM, cds: &COPYDATASTRUCT) -> Option<LRESULT> {
    if cds.lpData.is_null() || cds.cbData as usize != size_of::<AppBarMsg>() {
        return None;
    }
    // SAFETY: as many bytes as the struct has; they may lie anywhere.
    let mut msg = unsafe { std::ptr::read_unaligned(cds.lpData as *const AppBarMsg) };
    if !is_known(cds.cbData as usize, &msg) {
        return None;
    }
    let sh = shared()?;
    let mut explorer = 0u32;
    unsafe {
        GetWindowThreadProcessId(tray, Some(&mut explorer));
        if explorer == 0 {
            return None;
        }
        let theirs = (sh.lock)(msg.shared as *mut c_void, msg.source_pid);
        if theirs.is_null() {
            return None;
        }
        let copy = (sh.alloc)(theirs, size_of::<AppBarData>() as u32, explorer);
        if copy.is_null() {
            let _ = (sh.unlock)(theirs);
            return None;
        }
        msg.shared = copy as isize as i64;
        msg.source_pid = explorer;
        let on = COPYDATASTRUCT { dwData: cds.dwData, cbData: size_of::<AppBarMsg>() as u32, lpData: (&mut msg as *mut AppBarMsg).cast() };
        let mut out = 0usize;
        let sent = SendMessageTimeoutW(tray, WM_COPYDATA, wp, LPARAM(&on as *const _ as isize), SMTO_ABORTIFHUNG, ANSWER_MS, Some(&mut out));
        if sent.0 != 0 {
            let answer = (sh.lock)(copy, explorer);
            if !answer.is_null() {
                std::ptr::copy_nonoverlapping(answer as *const u8, theirs as *mut u8, size_of::<AppBarData>());
                let _ = (sh.unlock)(answer);
            }
        }
        let _ = (sh.free)(copy, explorer);
        let _ = (sh.unlock)(theirs);
        Some(LRESULT(out as isize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> AppBarMsg {
        let data = AppBarData { size: 40, hwnd: 1, callback: 0, edge: 3, rect: RECT::default(), param: 0 };
        AppBarMsg { data, message: 2, _pad0: 0, shared: 0x1234, source_pid: 7, _pad1: 0 }
    }

    #[test]
    fn only_the_layout_we_know_is_laid_out_again() {
        assert_eq!((size_of::<AppBarData>(), size_of::<AppBarMsg>()), (40, 64));
        assert_eq!(std::mem::offset_of!(AppBarData, rect), 16);
        assert_eq!([std::mem::offset_of!(AppBarMsg, message), std::mem::offset_of!(AppBarMsg, shared), std::mem::offset_of!(AppBarMsg, source_pid)], [40, 48, 56]);
        let msg = message();
        assert!(is_known(64, &msg));
        assert!(!is_known(32, &msg), "another length");
        assert!(!is_known(64, &AppBarMsg { shared: 0, ..msg }), "nothing shared");
        assert!(!is_known(64, &AppBarMsg { source_pid: 0, ..msg }));
        assert!(!is_known(64, &AppBarMsg { data: AppBarData { size: 48, ..msg.data }, ..msg }), "another Windows");
    }

    #[test]
    fn what_a_program_shares_can_be_copied_for_another() {
        // With ourselves as both sides: nobody's taskbar is asked.
        let sh = shared().expect("Windows' functions");
        let me = std::process::id();
        let said = message().data;
        unsafe {
            let first = (sh.alloc)((&said as *const AppBarData).cast(), 40, me);
            let a = (sh.lock)(first, me);
            assert!(!first.is_null() && !a.is_null());
            let copy = (sh.alloc)(a, 40, me);
            let b = (sh.lock)(copy, me) as *mut AppBarData;
            assert_eq!(std::ptr::read_unaligned(b).edge, 3);
            // Its answer goes back.
            std::ptr::write_unaligned(b, AppBarData { edge: 1, ..said });
            std::ptr::copy_nonoverlapping(b as *const u8, a as *mut u8, 40);
            assert_eq!(std::ptr::read_unaligned(a as *const AppBarData).edge, 1);
            let _ = ((sh.unlock)(b.cast()), (sh.unlock)(a), (sh.free)(copy, me), (sh.free)(first, me));
        }
    }
}
