//! Which apps use the microphone and the camera, for the island's and the
//! dock's signs. A thread sleeps until Windows says that something has changed,
//! so it costs nothing in between; it runs only while something shows it.
//!
//! The camera is written down in the registry. The microphone isn't in every
//! version of Windows, or under the names of programs long gone, so for it the
//! sound system is asked who records.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::RefCell;
use std::os::windows::io::AsRawHandle;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, PROPERTYKEY, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole, IAudioSessionControl, IAudioSessionControl2,
    IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2, IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
    MMDeviceEnumerator, eCapture,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, RRF_RT_REG_QWORD, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
};
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject};
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, PWSTR, Ref, Result, implement, w};

use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::notifications::senders;
use crate::taskmgr::sys::{exe_path, file_description};

/// Where Windows notes who used the camera, and when.
const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
/// One app that starts makes several changes at once: they are looked at together.
const SETTLE_MS: u32 = 150;

/// The apps' names; empty: none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InUse {
    pub microphone: Vec<String>,
    pub camera: Vec<String>,
}

static NOW: Mutex<InUse> = Mutex::new(InUse { microphone: Vec::new(), camera: Vec::new() });

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// As last seen. `AppEvent::InUse` says when it has changed.
pub fn now() -> InUse {
    NOW.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn note(now: InUse) {
    *NOW.lock().unwrap_or_else(|e| e.into_inner()) = now;
}

/// Watches from now on, or stops (on the UI thread; asked again after every
/// change of the settings). Who is at it already is told at once.
pub fn watch(on: bool, tx: &EventSender) {
    if on == WATCH.with_borrow(Option::is_some) {
        return;
    }
    if on {
        match Watch::start(tx.clone()) {
            Ok(w) => WATCH.set(Some(w)),
            Err(e) => log::debug(&format!("watching microphone and camera failed: {e}")),
        }
    } else {
        stop();
        note(InUse::default());
        tx.send(AppEvent::InUse(InUse::default()));
    }
}

/// Ends the thread, before the app does.
pub fn stop() {
    drop(WATCH.take());
}

struct Watch {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    fn start(tx: EventSender) -> std::result::Result<Watch, String> {
        let stop = Arc::new(Event::new().map_err(|e| e.to_string())?);
        let ends = stop.clone();
        let thread = std::thread::Builder::new().name("in-use".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Err(e) = run(&ends, &tx) {
                log::debug(&format!("watching microphone and camera stopped: {e}"));
            }
        });
        Ok(Watch { stop, thread: Some(thread.map_err(|e| e.to_string())?) })
    }
}

/// How long its end is waited for, in ms.
const END_MS: u32 = 200;

impl Drop for Watch {
    /// Not for as long as it takes: the thread asks the sound service, which may
    /// not answer, and Windows' taskbar comes back after this. Nothing hangs on
    /// it (no hook, no window), so it may also end on its own later.
    fn drop(&mut self) {
        self.stop.set();
        if let Some(t) = self.thread.take() {
            unsafe { WaitForSingleObject(HANDLE(t.as_raw_handle()), END_MS) };
        }
    }
}

/// One of Windows' events, which goes off by itself once it was waited for.
struct Event(HANDLE);

// SAFETY: a handle may be used from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Event> {
        Ok(Event(unsafe { CreateEventW(None, false, false, None)? }))
    }

    fn set(&self) {
        unsafe {
            let _ = SetEvent(self.0);
        }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn run(stop: &Event, tx: &EventSender) -> Result<()> {
    let (written, heard) = (Event::new()?, Arc::new(Event::new()?));
    // Either may be missing on a PC without a camera or without sound.
    let store = Key::open(STORE);
    let mut ears = Ears::new(heard.clone()).inspect_err(|e| log::debug(&format!("no word about the microphone: {e}"))).ok();
    let mut last = None;
    let mut ask = true;
    loop {
        // Asked for before looking, so that nothing is missed in between.
        if ask && let Some(k) = &store {
            unsafe { RegNotifyChangeKeyValue(k.0, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, Some(written.0), true) }.ok()?;
        }
        let who = |all: Vec<String>| {
            let mut names: Vec<String> = all.iter().filter(|p| !is_windows_own(p)).map(|p| name_of(p)).collect();
            names.sort();
            names.dedup();
            names
        };
        let now = InUse { microphone: who(ears.as_mut().map(Ears::recording).unwrap_or_default()), camera: who(using("webcam")) };
        if last.as_ref() != Some(&now) {
            note(now.clone());
            tx.send(AppEvent::InUse(now.clone()));
            last = Some(now);
        }
        let woke = unsafe { WaitForMultipleObjects(&[stop.0, written.0, heard.0], false, INFINITE) };
        if woke == WAIT_FAILED {
            return Err(windows::core::Error::from_thread());
        }
        if woke == WAIT_OBJECT_0 || unsafe { WaitForSingleObject(stop.0, SETTLE_MS) } != WAIT_TIMEOUT {
            return Ok(());
        }
        ask = woke.0 == WAIT_OBJECT_0.0 + 1;
    }
}

// --------------------------------------------------------------- the camera

struct Key(HKEY);

impl Key {
    fn open(path: &str) -> Option<Key> {
        let mut k = HKEY::default();
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_NOTIFY | KEY_READ, &mut k) };
        (r == ERROR_SUCCESS).then_some(Key(k))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// The keys below `path`.
fn children(path: &str) -> Vec<String> {
    let Some(k) = Key::open(path) else { return Vec::new() };
    let mut out = Vec::new();
    for i in 0.. {
        let (mut name, mut n) = ([0u16; 256], 256u32);
        if unsafe { RegEnumKeyExW(k.0, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None) } != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&name[..n as usize]));
    }
    out
}

fn time(path: &str, value: PCWSTR) -> Option<u64> {
    let (mut v, mut len) = (0u64, 8u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(path), value, RRF_RT_REG_QWORD, None, Some((&mut v as *mut u64).cast()), Some(&mut len)) };
    (r == ERROR_SUCCESS).then_some(v)
}

/// When Windows was started, as a file time.
fn boot() -> u64 {
    let now = unsafe { GetSystemTimeAsFileTime() };
    (u64::from(now.dwHighDateTime) << 32 | u64::from(now.dwLowDateTime)).saturating_sub(unsafe { GetTickCount64() } * 10_000)
}

/// Begun and not ended. When a PC goes down meanwhile the end is never
/// written, so what began before the last start doesn't count.
fn open(start: Option<u64>, stop: Option<u64>, boot: u64) -> bool {
    start.is_some_and(|v| v > boot) && stop == Some(0)
}

/// Who uses `what` now, by the notes in the registry: paths of programs, and
/// the names of packages.
fn using(what: &str) -> Vec<String> {
    let boot = boot();
    let base = format!(r"{STORE}\{what}");
    let active = |path: String| open(time(&path, w!("LastUsedTimeStart")), time(&path, w!("LastUsedTimeStop")), boot);
    let mut out: Vec<String> = children(&base).into_iter().filter(|c| c != "NonPackaged" && active(format!(r"{base}\{c}"))).collect();
    let desktop = format!(r"{base}\NonPackaged");
    out.extend(children(&desktop).into_iter().filter(|c| active(format!(r"{desktop}\{c}"))).map(|c| c.replace('#', r"\")));
    out
}

/// Windows' own parts are no news.
fn is_windows_own(path: &str) -> bool {
    path.to_lowercase().contains(r"\windows\system32\")
}

/// What to call a program (by its path) or a package.
fn name_of(who: &str) -> String {
    if who.contains('\\') {
        return file_description(who).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| senders::plain_name(who));
    }
    // Most packages have one app, which goes by this name. The shell knows
    // what it is called; for the others the package's name has to do.
    let id = format!("{who}!App");
    match senders::name(&id) {
        n if n.is_empty() || n == senders::plain_name(&id) => senders::family_name(who),
        n => n,
    }
}

// ----------------------------------------------------------- the microphone

/// Told by the sound system, on threads of its own: something has changed.
#[implement(IMMNotificationClient, IAudioSessionNotification, IAudioSessionEvents)]
struct Listener(Arc<Event>);

impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.0.set();
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.0.set();
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

impl IAudioSessionNotification_Impl for Listener_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.0.set();
        Ok(())
    }
}

impl IAudioSessionEvents_Impl for Listener_Impl {
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        self.0.set();
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.0.set();
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
}

/// Knows which programs record.
struct Ears {
    all: IMMDeviceEnumerator,
    devices: IMMNotificationClient,
    created: IAudioSessionNotification,
    states: IAudioSessionEvents,
    /// What news is asked for. It has to be kept, and is asked for anew with
    /// each call of `recording`.
    held: Vec<(IAudioSessionManager2, Vec<IAudioSessionControl2>)>,
}

impl Ears {
    fn new(heard: Arc<Event>) -> Result<Ears> {
        let devices: IMMNotificationClient = Listener(heard).into();
        let (created, states) = (devices.cast()?, devices.cast()?);
        let all: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        unsafe { all.RegisterEndpointNotificationCallback(&devices)? };
        Ok(Ears { all, devices, created, states, held: Vec::new() })
    }

    fn let_go(&mut self) {
        for (manager, sessions) in self.held.drain(..) {
            unsafe {
                let _ = manager.UnregisterSessionNotification(&self.created);
                for s in &sessions {
                    let _ = s.UnregisterAudioSessionNotification(&self.states);
                }
            }
        }
    }

    /// The paths of the programs that record now, from any microphone. News is
    /// asked for before looking, so that nothing is missed.
    fn recording(&mut self) -> Vec<String> {
        self.let_go();
        let mut out = Vec::new();
        unsafe {
            let Ok(all) = self.all.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else { return out };
            for d in (0..all.GetCount().unwrap_or(0)).filter_map(|i| all.Item(i).ok()) {
                let Ok(manager) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let _ = manager.RegisterSessionNotification(&self.created);
                // Windows tells about new ones only after the others were counted,
                // which `sessions` does.
                let sessions = sessions(&manager);
                for s in &sessions {
                    let _ = s.RegisterAudioSessionNotification(&self.states);
                }
                out.extend(sessions.iter().filter(|s| s.GetState().is_ok_and(|s| s == AudioSessionStateActive)).filter_map(|s| exe_path(s.GetProcessId().ok()?)));
                self.held.push((manager, sessions));
            }
        }
        out
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        self.let_go();
        unsafe {
            let _ = self.all.UnregisterEndpointNotificationCallback(&self.devices);
        }
    }
}

/// Those of a microphone that aren't over.
fn sessions(manager: &IAudioSessionManager2) -> Vec<IAudioSessionControl2> {
    unsafe {
        let Ok(list) = manager.GetSessionEnumerator() else { return Vec::new() };
        let one = |i| -> Option<IAudioSessionControl2> {
            let s: IAudioSessionControl2 = list.GetSession(i).ok()?.cast().ok()?;
            (s.GetState().ok()? != AudioSessionStateExpired).then_some(s)
        };
        (0..list.GetCount().unwrap_or(0)).filter_map(one).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_open_before_the_start_is_not_in_use() {
        assert!(open(Some(200), Some(0), 100));
        assert!(!open(Some(200), Some(300), 100), "ended");
        assert!(!open(Some(50), Some(0), 100), "from before the start");
        assert!(!open(None, Some(0), 100));
        assert!(!open(Some(200), None, 100));
    }

    #[test]
    fn windows_own_parts_are_left_out() {
        assert!(is_windows_own(r"C:\Windows\System32\svchost.exe"));
        assert!(!is_windows_own(r"C:\Program Files\Chat\chat.exe") && !is_windows_own("Maker.Camera_8wekyb3d8bbwe"));
    }

    #[test]
    fn a_program_without_a_description_is_called_like_its_file() {
        assert_eq!(name_of(r"C:\no\such\Recorder.exe"), "Recorder");
        assert_eq!(name_of("Nobody.HasThis_8wekyb3d8bbwe"), "HasThis");
    }

    #[test]
    fn an_event_that_was_set_ends_the_wait_once() {
        let e = Event::new().unwrap();
        e.set();
        assert_eq!(unsafe { WaitForSingleObject(e.0, 0) }, WAIT_OBJECT_0);
        assert_eq!(unsafe { WaitForSingleObject(e.0, 0) }, WAIT_TIMEOUT);
    }

    #[test]
    #[ignore = "asks this PC who uses microphone and camera; prints only how many"]
    fn live_watching_starts_tells_and_ends() {
        let (tx, rx) = EventSender::new(Default::default());
        watch(true, &tx);
        let first = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the first answer");
        let AppEvent::InUse(n) = first else { panic!("something else") };
        println!("microphone: {}, camera: {}", n.microphone.len(), n.camera.len());
        assert_eq!(n, now());
        watch(false, &tx);
        assert_eq!(now(), InUse::default());
    }
}
