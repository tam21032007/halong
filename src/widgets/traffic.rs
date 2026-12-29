//! How much goes through the network, both ways: a minute of it, read only while
//! something shows it. Whoever does looks each second (`look`): the panel above
//! the dock, or the dock's gauge.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::taskmgr::panel::fmt_rate;
use crate::taskmgr::sys::net_octets_each_way;

/// So many readings, a second apart.
pub const POINTS: usize = 60;
const EVERY: Duration = Duration::from_millis(900);
/// Nobody looked for longer: what was before says nothing any more.
const STALE: Duration = Duration::from_secs(10);
/// The line stays low while hardly anything moves (bytes a second).
const FLOOR: f32 = 64.0 * 1024.0;

/// Bytes a second down and up, the newest last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Traffic {
    pub points: VecDeque<(f32, f32)>,
}

struct Seen {
    all: Traffic,
    /// The counters when they were last read.
    last: Option<((u64, u64), Instant)>,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen { all: Traffic { points: VecDeque::new() }, last: None });

impl Seen {
    /// Another reading of the counters, unless the last one was only just now.
    fn read(&mut self, now: Instant, counters: impl FnOnce() -> (u64, u64)) {
        let since = self.last.map(|(was, at)| (was, now.saturating_duration_since(at)));
        if since.is_some_and(|(_, d)| d < EVERY) {
            return;
        }
        let new = counters();
        self.last = Some((new, now));
        let Some((was, d)) = since.filter(|(_, d)| *d <= STALE) else {
            self.all.points.clear();
            return;
        };
        // A counter that is smaller than it was: a network card has gone.
        let rate = |was: u64, new: u64| new.saturating_sub(was) as f32 / d.as_secs_f32();
        if self.all.points.len() >= POINTS {
            self.all.points.pop_front();
        }
        self.all.points.push_back((rate(was.0, new.0), rate(was.1, new.1)));
    }
}

/// Reads it again if it is time to, and says what there is.
pub fn look() -> Traffic {
    let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    s.read(Instant::now(), net_octets_each_way);
    s.all.clone()
}

impl Traffic {
    /// The latest, down and up.
    pub fn now(&self) -> (f32, f32) {
        self.points.back().copied().unwrap_or_default()
    }

    /// The most there was of either; the top of the chart.
    pub fn peak(&self) -> f32 {
        self.points.iter().flat_map(|(d, u)| [*d, *u]).fold(FLOOR, f32::max)
    }

    /// One of the two as a line from 0 to 1, flat where nothing is known yet.
    pub fn line(&self, up: bool) -> Vec<f32> {
        let peak = self.peak();
        let known = self.points.iter().map(|(d, u)| if up { *u } else { *d } / peak);
        std::iter::repeat_n(0.0, POINTS.saturating_sub(self.points.len())).chain(known).collect()
    }
}

/// "1.4 MB/s".
pub fn speed(bytes: f32) -> String {
    fmt_rate(bytes.max(0.0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen() -> Seen {
        Seen { all: Traffic::default(), last: None }
    }

    #[test]
    fn it_takes_two_readings_and_never_two_in_one_second() {
        let (mut s, t) = (seen(), Instant::now());
        s.read(t, || (1000, 500));
        assert!(s.all.points.is_empty());
        s.read(t + Duration::from_millis(300), || panic!("too soon"));
        s.read(t + Duration::from_secs(1), || (3000, 600));
        assert_eq!(s.all.now(), (2000.0, 100.0));
        // A card that has gone takes its count with it.
        s.read(t + Duration::from_secs(2), || (0, 700));
        assert_eq!(s.all.now(), (0.0, 100.0));
        // Looked at again after a while, it begins anew.
        s.read(t + Duration::from_secs(60), || (9000, 900));
        assert!(s.all.points.is_empty());
    }

    #[test]
    fn a_minute_is_kept_and_the_line_is_as_long_from_the_first() {
        let (mut s, t) = (seen(), Instant::now());
        for i in 0..90u64 {
            s.read(t + Duration::from_secs(i), || (i * 1_000_000, i * 10));
        }
        assert_eq!((s.all.points.len(), s.all.peak()), (POINTS, 1_000_000.0));
        assert!(s.all.line(false).iter().all(|v| *v == 1.0) && s.all.line(true).iter().all(|v| *v < 0.001));
        let few = Traffic { points: [(100.0, 0.0)].into() };
        assert_eq!((few.line(false).len(), few.line(false)[0]), (POINTS, 0.0));
        assert!(few.line(false)[POINTS - 1] < 0.01, "hardly anything stays low");
        assert_eq!((speed(1.4 * 1024.0 * 1024.0), speed(-1.0)), ("1.4 MB/s".into(), "0 KB/s".into()));
    }
}
