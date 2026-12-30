//! A low-level keyboard hook on a thread of its own, so a busy UI can't
//! delay typing or get the hook dropped by Windows.

use std::os::windows::io::AsRawHandle;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HANDLE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThreadId, INFINITE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, HHOOK, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_QUIT,
};

pub type HookProc = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

/// A low-level keyboard hook on this thread, whose messages must be read.
pub struct Placed {
    hook: Option<HHOOK>,
    proc: HookProc,
}

impl Placed {
    pub fn new(proc: HookProc) -> windows::core::Result<Placed> {
        Ok(Placed { hook: Some(put(proc)?), proc })
    }

    /// Not in place yet: `renew` tries.
    pub fn none(proc: HookProc) -> Placed {
        Placed { hook: None, proc }
    }

    /// Puts it in place once more, before all others. Windows takes a hook away
    /// that answered late a few times, and tells nobody; and another program's,
    /// put in place after ours, can keep the keys to itself.
    pub fn renew(&mut self) {
        match put(self.proc) {
            Ok(new) => take_away(self.hook.replace(new)),
            Err(e) => crate::log::debug(&format!("a keyboard hook couldn't be renewed: {e}")),
        }
    }

    /// As when Windows has taken it away: nothing here knows.
    #[cfg(test)]
    pub fn lose(&self) {
        take_away(self.hook);
    }
}

impl Drop for Placed {
    fn drop(&mut self) {
        take_away(self.hook.take());
    }
}

fn put(proc: HookProc) -> windows::core::Result<HHOOK> {
    unsafe { GetModuleHandleW(None).and_then(|m| SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), Some(m.into()), 0)) }
}

fn take_away(hook: Option<HHOOK>) {
    if let Some(h) = hook {
        unsafe {
            let _ = UnhookWindowsHookEx(h);
        }
    }
}

/// The hook and its thread; dropping it ends both.
pub struct KeyHook {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl KeyHook {
    pub fn start(name: &str, proc: HookProc) -> Result<KeyHook, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new().name(name.into()).spawn(move || run(proc, &tx)).map_err(|e| format!("{name}: {e}"))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(KeyHook { thread_id, handle: Some(handle) }),
            Ok(Err(e)) => Err(format!("{name}: {e}")),
            Err(_) => Err(format!("{name} ended early")),
        }
    }
}

impl Drop for KeyHook {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.handle.take() {
            finish(h);
        }
    }
}

fn run(proc: HookProc, ready: &Sender<windows::core::Result<u32>>) {
    let mut msg = MSG::default();
    let id = unsafe {
        // Give the thread its message queue before anyone posts to it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    let _hook = match Placed::new(proc) {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(id));
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {}
}

/// Waits until a thread that was told to stop has done so. Windows may have
/// ended it already, in the middle of things, as it does with every other
/// thread when the app ends: `join` alone would panic then.
pub fn finish(thread: JoinHandle<()>) {
    unsafe {
        WaitForSingleObject(HANDLE(thread.as_raw_handle()), INFINITE);
    }
    if thread.is_finished() {
        let _ = thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_windows_ended_is_not_waited_for_in_vain() {
        // As the app ends, Windows stops all other threads where they are.
        let gone = std::thread::spawn(|| unsafe { windows::Win32::System::Threading::ExitThread(0) });
        finish(gone);
        finish(std::thread::spawn(|| {}));
    }
}
