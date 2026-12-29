//! How loud the music is right now, in five bands: what the bars on the closed
//! island show. It listens to what the PC plays, on a thread of its own, about
//! 30 times a second, and only while somebody asks for it: the bars, while they
//! can be seen and something plays.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! Only the five numbers leave this file; the sound itself is thrown away.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed, Ordering::SeqCst};
use std::time::Duration;

use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioCaptureClient, IAudioClient, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::{Interface, PWSTR, Result};

use crate::events::{AppEvent, EventSender};

pub const BANDS: usize = 5;

/// Counts up whenever somebody else is listened to, or nobody: a thread whose
/// number has passed ends.
static LISTENING: AtomicU32 = AtomicU32::new(0);
/// The player listened to now, as Windows' media controls name it.
static PLAYER: Mutex<Option<String>> = Mutex::new(None);

/// Listens to what `player` plays from now on, or to nobody. Asked for the same
/// again, nothing changes. Whether anything did.
pub fn follow(player: Option<&str>, tx: &EventSender) -> bool {
    let Ok(mut now) = PLAYER.lock() else { return false };
    if now.as_deref() == player {
        return false;
    }
    *now = player.map(String::from);
    let me = LISTENING.fetch_add(1, Relaxed) + 1;
    if let Some(app) = player.map(String::from) {
        let tx = tx.clone();
        crate::net::spawn("levels", move || listen(me, &app, &tx));
    }
    true
}

/// Nobody is listened to any more.
pub fn stop() {
    if let Ok(mut now) = PLAYER.lock() {
        *now = None;
    }
    LISTENING.fetch_add(1, Relaxed);
}

/// What was heard last, and whether word of it is on its way already.
struct Heard {
    levels: Mutex<[f32; BANDS]>,
    told: AtomicBool,
}

static HEARD: Heard = Heard { levels: Mutex::new([0.0; BANDS]), told: AtomicBool::new(false) };

impl Heard {
    /// Whether to say that there is something new.
    fn put(&self, v: [f32; BANDS]) -> bool {
        if let Ok(mut l) = self.levels.lock() {
            *l = v;
        }
        !self.told.swap(true, SeqCst)
    }

    fn take(&self) -> [f32; BANDS] {
        self.told.store(false, SeqCst);
        self.levels.lock().map_or([0.0; BANDS], |l| *l)
    }
}

/// `AppEvent::Levels` has come: how loud it is now. While the island is busy (a
/// menu is open) no more than one of them waits, instead of 30 a second.
/// Nothing if nobody is listened to any more.
pub fn heard() -> Option<[f32; BANDS]> {
    let now = HEARD.take();
    PLAYER.lock().is_ok_and(|p| p.is_some()).then_some(now)
}

fn tell(tx: &EventSender, v: [f32; BANDS]) {
    if HEARD.put(v) {
        tx.send(AppEvent::Levels);
    }
}

/// The output may change or vanish: this long until it starts over with
/// whatever is there then, and after it couldn't listen at all.
const AGAIN: Duration = Duration::from_millis(500);
const AFTER_A_FAULT: Duration = Duration::from_secs(3);

fn listen(me: u32, app: &str, tx: &EventSender) {
    let mut flat = true;
    let mut faults = 0;
    while LISTENING.load(Relaxed) == me {
        let wait = match capture(me, app, tx, &mut flat) {
            Ok(true) => AGAIN,
            // Sound it doesn't understand, and won't the next time.
            Ok(false) => break,
            Err(e) => {
                if faults == 0 {
                    crate::log::debug(&format!("levels: {e}"));
                }
                faults += 1;
                AFTER_A_FAULT
            }
        };
        if LISTENING.load(Relaxed) != me {
            break;
        }
        if !flat {
            tell(tx, [0.0; BANDS]);
            flat = true;
        }
        std::thread::sleep(wait);
    }
}

/// Memory that Windows' sound gave us, as text.
fn text(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// The programs that play something on `d` just now.
fn playing_on(d: &IMMDevice) -> Vec<String> {
    let read = || -> Result<Vec<String>> {
        unsafe {
            let list = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?.GetSessionEnumerator()?;
            let program = |i: i32| {
                let s: IAudioSessionControl2 = list.GetSession(i).ok()?.cast().ok()?;
                if s.GetState().ok()? != AudioSessionStateActive {
                    return None;
                }
                crate::taskmgr::sys::exe_path(s.GetProcessId().ok()?)
            };
            Ok((0..list.GetCount()?).filter_map(program).collect())
        }
    };
    read().unwrap_or_default()
}

/// The output that `app` plays on. Many players hide behind a name that says
/// nothing, and then it is the usual output, or the loudest one if the usual
/// one is silent.
fn output_of(e: &IMMDeviceEnumerator, app: &str) -> Result<IMMDevice> {
    unsafe {
        let usual = e.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let all = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        if all.GetCount()? < 2 {
            return Ok(usual);
        }
        let mut best = (rank(app, &playing_on(&usual), peak(&usual), true), usual);
        for d in (0..all.GetCount()?).filter_map(|i| all.Item(i).ok()) {
            let r = rank(app, &playing_on(&d), peak(&d), false);
            if r > best.0 {
                best = (r, d);
            }
        }
        Ok(best.1)
    }
}

fn peak(d: &IMMDevice) -> f32 {
    unsafe { d.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).and_then(|m| m.GetPeakValue()).unwrap_or(0.0) }
}

/// The player itself, then the usual output with any sound at all, then the
/// loudest.
fn rank(app: &str, playing: &[String], peak: f32, usual: bool) -> (bool, bool, f32) {
    let app = app.to_lowercase();
    let its = |exe: &String| {
        let stem = std::path::Path::new(exe).file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        stem.len() > 2 && app.contains(&stem)
    };
    (playing.iter().any(its), usual && peak > 0.0, peak)
}

/// Samples looked at at once.
const N: usize = 1024;

/// Listens until somebody else is listened to, or the sound plays elsewhere.
/// False: there is no use in trying again.
fn capture(me: u32, app: &str, tx: &EventSender, flat: &mut bool) -> Result<bool> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = output_of(&e, app)?;
        let here = text(d.GetId()?);
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = c.GetMixFormat()?;
        let (channels, rate, bits) = ((*f).nChannels as usize, (*f).nSamplesPerSec as f32, (*f).wBitsPerSample);
        let r = c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, f, None);
        CoTaskMemFree(Some(f as _));
        r?;
        // What all programs together play is always 32-bit float.
        if bits != 32 || channels == 0 {
            return Ok(false);
        }
        let cap: IAudioCaptureClient = c.GetService()?;
        c.Start()?;
        let mut ring = vec![0f32; N];
        let mut at = 0;
        let mut dance = Dance::default();
        while LISTENING.load(Relaxed) == me {
            std::thread::sleep(Duration::from_millis(33));
            if LISTENING.load(Relaxed) != me {
                break;
            }
            let mut any = false;
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                cap.GetBuffer(&mut p, &mut n, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null();
                for i in 0..n as usize {
                    let s = if silent { 0.0 } else { (0..channels).map(|k| *(p as *const f32).add(i * channels + k)).sum::<f32>() / channels as f32 };
                    ring[at] = s;
                    at = (at + 1) % N;
                }
                any |= n > 0 && !silent;
                cap.ReleaseBuffer(n)?;
            }
            if let Some(levels) = dance.step(if any { bands(&ring, at, rate) } else { [SILENCE; BANDS] })
                && LISTENING.load(Relaxed) == me
            {
                *flat = levels == [0.0; BANDS];
                tell(tx, levels);
            }
            // Nothing to hear for two seconds: is it playing somewhere else by now?
            if dance.quiet > 0 && dance.quiet.is_multiple_of(60) && text(output_of(&e, app)?.GetId()?) != here {
                break;
            }
        }
        c.Stop().map(|()| true)
    }
}

/// In dB: nothing to hear.
const SILENCE: f32 = -120.0;
/// How far below its loudest moments a band can drop before its bar lies flat,
/// in dB. Music as it is sold today stays within a few dB, so measured against
/// the most there can be the bars would hardly move.
const SPAN: f32 = 22.0;
/// Anything whose peaks are lower than this is shown as quiet, not blown up.
const FAINT: f32 = -38.0;

/// Turns loudness into the height of the bars.
struct Dance {
    /// The loudest each band has been lately.
    top: [f32; BANDS],
    out: [f32; BANDS],
    /// How many steps nothing could be heard.
    quiet: u32,
}

impl Default for Dance {
    fn default() -> Dance {
        Dance { top: [FAINT; BANDS], out: [0.0; BANDS], quiet: 0 }
    }
}

impl Dance {
    /// Called about 30 times a second. `None`: still flat, nothing new to show.
    fn step(&mut self, db: [f32; BANDS]) -> Option<[f32; BANDS]> {
        for (t, db) in self.top.iter_mut().zip(db) {
            // It takes some ten seconds to get used to a quieter song.
            *t = (*t - 0.1).max(db).max(FAINT);
        }
        let loudest = self.top.iter().copied().fold(FAINT, f32::max);
        for ((o, db), t) in self.out.iter_mut().zip(db).zip(self.top) {
            // Mostly against its own peaks, and a little against the loudest
            // band, so that a deep voice still looks deep.
            let top = t * 0.8 + loudest * 0.2;
            let now = ((db - top) / SPAN + 1.0).clamp(0.0, 1.0);
            // Up at once, down gently.
            *o = if now > *o { *o + (now - *o) * 0.65 } else { *o * 0.7 + now * 0.3 };
        }
        if self.out.iter().all(|v| *v < 0.01) {
            self.out = [0.0; BANDS];
            self.quiet = self.quiet.saturating_add(1);
        } else {
            self.quiet = 0;
        }
        (self.quiet <= 1).then_some(self.out)
    }
}

/// Loudness of five bands in dB, from the last `N` samples.
fn bands(ring: &[f32], at: usize, rate: f32) -> [f32; BANDS] {
    let mut re: Vec<f32> = (0..N).map(|i| ring[(at + i) % N] * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())).collect();
    let mut im = vec![0f32; N];
    fft(&mut re, &mut im);
    const EDGES: [f32; BANDS + 1] = [50.0, 160.0, 400.0, 1000.0, 3000.0, 10000.0];
    std::array::from_fn(|b| {
        let i = |hz: f32| ((hz * N as f32 / rate) as usize).clamp(1, N / 2 - 1);
        let (lo, hi) = (i(EDGES[b]), i(EDGES[b + 1]).max(i(EDGES[b]) + 1));
        let peak = (lo..hi).map(|k| re[k].hypot(im[k])).fold(0.0, f32::max) / (N as f32 / 4.0);
        // Music gets quieter towards the treble; lifted so that all bars dance.
        20.0 * (peak * (1.0 + b as f32 * 0.9)).max(1e-6).log10()
    })
}

/// The Fourier transform of `re` + i `im`, in place; their length is a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (ws, wc) = (-std::f32::consts::TAU / len as f32).sin_cos();
        for s in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in s..s + len / 2 {
                let m = k + len / 2;
                let (tr, ti) = (re[m] * cr - im[m] * ci, re[m] * ci + im[m] * cr);
                (re[m], im[m]) = (re[k] - tr, im[k] - ti);
                re[k] += tr;
                im[k] += ti;
                (cr, ci) = (cr * wc - ci * ws, cr * ws + ci * wc);
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_lights_up_its_band() {
        for (hz, band) in [(90.0, 0), (250.0, 1), (700.0, 2), (2000.0, 3), (6000.0, 4)] {
            let ring: Vec<f32> = (0..N).map(|i| (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin() * 0.5).collect();
            let b = bands(&ring, 0, 48000.0);
            let top = (0..BANDS).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap();
            assert_eq!(top, band, "{hz} Hz: {b:?}");
        }
        assert!(bands(&vec![0.0; N], 0, 48000.0).iter().all(|db| *db < SILENCE + 1.0));
    }

    #[test]
    fn what_nobody_has_looked_at_is_not_told_twice_and_the_last_word_counts() {
        let h = Heard { levels: Mutex::new([0.0; BANDS]), told: AtomicBool::new(false) };
        assert!(h.put([0.5; BANDS]), "the first is told");
        assert!(!h.put([0.9; BANDS]) && !h.put([0.0; BANDS]), "the island is busy");
        assert_eq!(h.take(), [0.0; BANDS], "and then sees how it is now");
        assert!(h.put([0.2; BANDS]));
    }

    #[test]
    fn silence_settles_to_exact_zero_and_goes_idle() {
        let mut d = Dance { out: [0.8, 0.6, 0.9, 0.4, 0.5], ..Default::default() };
        let sent: Vec<_> = (0..40).filter_map(|_| d.step([SILENCE; BANDS])).collect();
        assert_eq!(sent.last().copied(), Some([0.0; BANDS]));
        assert_eq!(d.step([SILENCE; BANDS]), None);
    }

    #[test]
    fn the_bars_move_as_much_in_a_quiet_song_as_in_a_loud_one() {
        // A beat twice a second that falls by 12 dB in between, after the bars got used to a loud one.
        let swing = |level: f32| {
            let mut d = Dance { top: [0.0; BANDS], ..Default::default() };
            let heights: Vec<f32> = (0..900).filter_map(|i| d.step([level - (i % 15) as f32 * 0.8; BANDS])).skip(600).map(|v| v[0]).collect();
            heights.iter().copied().fold(0.0, f32::max) - heights.iter().copied().fold(1.0, f32::min)
        };
        let (loud, quiet) = (swing(-6.0), swing(-26.0));
        assert!(loud > 0.25 && (loud - quiet).abs() < 0.05, "{loud} {quiet}");
        // But a whisper stays a whisper.
        let mut d = Dance::default();
        let v = (0..90).filter_map(|_| d.step([-55.0; BANDS])).last().unwrap();
        assert!(v[0] < 0.3, "{v:?}");
    }

    #[test]
    fn the_player_decides_which_output() {
        let plays = |exe: &str| [exe.to_string()];
        let (player, game) = (plays(r"C:\Apps\Spotify\Spotify.exe"), plays(r"C:\Games\game.exe"));
        let app = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify";
        assert!(rank(app, &player, 0.1, false) > rank(app, &game, 0.9, true));
        // Paused there, or a name that says nothing.
        assert!(rank(app, &[], 0.0, false) < rank(app, &game, 0.9, true));
        assert!(rank("308046B0AF4A39CB", &player, 0.9, false) < rank("308046B0AF4A39CB", &game, 0.1, true));
        assert!(rank("308046B0AF4A39CB", &player, 0.9, false) > rank("308046B0AF4A39CB", &[], 0.0, true));
    }
}
