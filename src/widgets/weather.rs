//! Weather from Open-Meteo (free, no account). Asked only once the user has
//! typed a place, and only while somebody shows it: the open Widgets tab, the
//! dock or the closed island (`want`). One thread asks for all of them and
//! sleeps in between; without anybody it ends. The place's name and position
//! are all that is sent.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;

use super::sky::Sky;
use super::timer::now_ms;
use crate::calendar::dates::Day;
use crate::config::TempUnit;
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::net::{Net, url_encode};
use crate::panels::Glance;

/// Days shown after today.
pub const DAYS: usize = 4;
/// Hours read from now on.
pub const HOURS: usize = 24;

/// A report is asked for anew after this time.
const FRESH_MS: u64 = 30 * 60_000;
/// After a failure sooner; when somebody opens the tab to look, sooner still.
const AGAIN_MS: u64 = 5 * 60_000;
const RETRY_MS: u64 = 20_000;
/// An older one is shown nowhere: it would no longer be true.
const STALE_MS: u64 = 3 * 60 * 60_000;
/// After the start there may be no network yet, and more important things to do.
const START_MS: u64 = 10_000;
/// The waiting thread looks at the clock at least this often: a sleeping PC
/// stops its own waiting.
const LOOK_MS: u64 = 10 * 60_000;

/// Who shows the weather.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Panel,
    Dock,
    Island,
}

/// What there is to know about it, for everybody.
struct Service {
    /// By `Who`.
    who: [bool; 3],
    /// As in the settings.
    place: String,
    units: TempUnit,
    tx: Option<EventSender>,
    /// The last answer, and when it came.
    latest: Option<(u64, Report)>,
    trouble: Option<Trouble>,
    /// When it was last asked for, and not before when the first time.
    asked: Option<u64>,
    first: u64,
    /// An answer is due, and the thread runs.
    asking: bool,
    running: bool,
}

static SERVICE: Mutex<Service> =
    Mutex::new(Service { who: [false; 3], place: String::new(), units: TempUnit::Auto, tx: None, latest: None, trouble: None, asked: None, first: 0, asking: false, running: false });
static TURN: Condvar = Condvar::new();

fn service() -> MutexGuard<'static, Service> {
    SERVICE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Service {
    /// How long until it has to be asked for (ms); `None` when nobody wants it, or nobody has said where.
    fn due(&self, now: u64) -> Option<u64> {
        if !self.who.contains(&true) || self.place.is_empty() || self.tx.is_none() {
            return None;
        }
        // Somebody who looks at the tab waits for it.
        let first = if self.who[Who::Panel as usize] { 0 } else { self.first.saturating_sub(now) };
        let keep = match self.trouble {
            None => FRESH_MS,
            Some(Trouble::Offline) => AGAIN_MS,
            // Asking again finds none either.
            Some(Trouble::NoSuchPlace) => return self.asked.is_none().then_some(first),
        };
        Some(self.asked.map_or(first, |t| keep.saturating_sub(now.saturating_sub(t))))
    }

    /// Another place makes the old report worthless.
    fn go_to(&mut self, place: &str) {
        if self.place != place {
            (self.place, self.latest, self.trouble, self.asked) = (place.into(), None, None, None);
        }
    }

    fn set(&mut self, who: Who, on: bool, now: u64) {
        let before = std::mem::replace(&mut self.who[who as usize], on);
        // Opening the tab after a failure tries once more.
        if who == Who::Panel && on && !before && self.trouble.is_some() && self.asked.is_some_and(|t| now.saturating_sub(t) >= RETRY_MS) {
            self.asked = None;
        }
    }

    fn report(&self, now: u64) -> Option<&Report> {
        self.latest.as_ref().filter(|(at, _)| now.saturating_sub(*at) < STALE_MS).map(|(_, r)| r)
    }

    fn take(&mut self, answer: &Result<Report, Trouble>, now: u64) {
        match answer {
            Ok(r) => (self.latest, self.trouble) = (Some((now, r.clone())), None),
            Err(t) => self.trouble = Some(*t),
        }
    }
}

/// The last report, unless it is too old to be true.
pub fn latest() -> Option<Report> {
    service().report(now_ms()).cloned()
}

/// What the Widgets tab shows: the report, what went wrong, and whether an answer is due.
pub fn state() -> (Option<Report>, Option<Trouble>, bool) {
    let s = service();
    let due = s.who[Who::Panel as usize] && s.due(now_ms()) == Some(0);
    (s.report(now_ms()).cloned(), s.trouble, s.asking || due)
}

/// Where and in which unit, from the settings.
pub fn follow(place: &str, units: TempUnit, tx: &EventSender) {
    let mut s = service();
    if s.tx.is_none() {
        s.first = now_ms() + START_MS;
    }
    s.tx = Some(tx.clone());
    s.units = units;
    s.go_to(place.trim());
    wake(s);
}

/// `who` shows the weather from now on, or no more.
pub fn want(who: Who, on: bool) {
    let mut s = service();
    s.set(who, on, now_ms());
    wake(s);
}

/// In short, for the closed island, while it is wanted there.
pub fn glance() -> Option<Glance> {
    let s = service();
    let r = s.report(now_ms()).filter(|_| s.who[Who::Island as usize])?;
    Some(Glance { sky: r.sky, is_day: r.is_day, text: degrees(r.now, fahrenheit(s.units, &r.country)) })
}

/// The thread that asks begins, or looks again how long it has to wait.
fn wake(mut s: MutexGuard<Service>) {
    // A test never goes online.
    if !cfg!(test) && !s.running && s.due(now_ms()).is_some() {
        s.running = true;
        drop(s);
        crate::net::spawn("weather", ask_for_all);
    }
    TURN.notify_all();
}

/// Asks whenever it is time to, until nobody wants it any more.
fn ask_for_all() {
    let mut s = service();
    loop {
        let Some(wait) = s.due(now_ms()) else {
            s.running = false;
            return;
        };
        if wait > 0 {
            s = TURN.wait_timeout(s, Duration::from_millis(wait.min(LOOK_MS))).unwrap_or_else(|e| e.into_inner()).0;
            continue;
        }
        (s.asked, s.asking) = (Some(now_ms()), true);
        let place = s.place.clone();
        drop(s);
        let answer = look_up(&place).unwrap_or_else(|e| {
            log::debug(&format!("weather failed: {:#010x}", e.code().0));
            Err(Trouble::Offline)
        });
        s = service();
        s.asking = false;
        // Another town was typed meanwhile: that one is asked for next.
        if s.place != place {
            continue;
        }
        s.take(&answer, now_ms());
        let tx = s.tx.clone();
        drop(s);
        if let Some(tx) = tx {
            tx.send(AppEvent::Weather { answer });
        }
        s = service();
    }
}

/// One of the next hours.
#[derive(Clone, Debug, PartialEq)]
pub struct HourAhead {
    pub hour: u8,
    pub sky: Sky,
    pub is_day: bool,
    pub temp: f32,
    /// The chance of rain, in percent.
    pub rain: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DayAhead {
    pub day: Day,
    pub sky: Sky,
    pub high: f32,
    pub low: f32,
}

/// Temperatures are in °C.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The place's own name, as the service spells it.
    pub place: String,
    /// Its country's two letters.
    pub country: String,
    pub now: f32,
    pub feels: f32,
    pub sky: Sky,
    pub words: &'static str,
    pub is_day: bool,
    /// Today, then the next `DAYS`.
    pub days: Vec<DayAhead>,
    /// From this hour on, `HOURS` of them; may be empty.
    pub hours: Vec<HourAhead>,
    /// In km/h.
    pub wind: f32,
    /// In percent.
    pub humidity: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NoSuchPlace,
    Offline,
}

/// A WMO weather code's picture and words (in English: `tr` where shown).
pub fn describe(code: i64) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, k!("Clear sky")),
        1 => (Sky::Clear, k!("Mostly clear")),
        2 => (Sky::Partly, k!("Partly cloudy")),
        3 => (Sky::Cloudy, k!("Cloudy")),
        45 | 48 => (Sky::Fog, k!("Fog")),
        51..=57 => (Sky::Rain, k!("Drizzle")),
        61 | 63 | 66 => (Sky::Rain, k!("Rain")),
        65 | 67 => (Sky::Rain, k!("Heavy rain")),
        80..=82 => (Sky::Rain, k!("Showers")),
        71..=77 | 85 | 86 => (Sky::Snow, k!("Snow")),
        95..=99 => (Sky::Storm, k!("Thunderstorm")),
        _ => (Sky::Cloudy, k!("Cloudy")),
    }
}

/// "12°", in the user's unit.
pub fn degrees(celsius: f32, fahrenheit: bool) -> String {
    let t = if fahrenheit { celsius * 9.0 / 5.0 + 32.0 } else { celsius };
    // Never "-0°".
    format!("{}°", t.round() as i32)
}

/// "12°C": for the one that stands alone.
pub fn degrees_unit(celsius: f32, fahrenheit: bool) -> String {
    format!("{}{}", degrees(celsius, fahrenheit), if fahrenheit { 'F' } else { 'C' })
}

/// Where people read temperatures in °F.
const FAHRENHEIT: [&str; 12] = ["US", "PR", "GU", "VI", "AS", "MP", "BS", "KY", "LR", "PW", "FM", "MH"];

/// Whether to show °F: as chosen, or as they do in the place's country.
/// (Windows' region says little: many keep it American elsewhere.)
pub fn fahrenheit(unit: TempUnit, country: &str) -> bool {
    match unit {
        TempUnit::Celsius => false,
        TempUnit::Fahrenheit => true,
        TempUnit::Auto => FAHRENHEIT.contains(&country),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    name: String,
    country: String,
    at: (f64, f64),
}

fn parse_place(hit: &Value) -> Option<Place> {
    let text = |key| hit.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    Some(Place { name: hit.get("name")?.as_str()?.to_string(), country: text("country_code"), at: (hit.get("latitude")?.as_f64()?, hit.get("longitude")?.as_f64()?) })
}

/// How many places of one name are asked for.
const MOST_PLACES: usize = 20;

/// A place found, and where it is: its county, region and country, as far
/// as they are known.
#[derive(Clone, Debug, PartialEq)]
struct Hit {
    place: Place,
    county: String,
    region: String,
    country: String,
}

impl Hit {
    /// "Ontario, Canada", with the county too when `long`.
    fn whereabouts(&self, long: bool) -> String {
        let county = if long { self.county.as_str() } else { "" };
        [county, &self.region, &self.country].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
    }

    /// Whether `rest` ("Ontario, Canada", "texas", "US") says it is this one.
    fn is_in(&self, rest: &str) -> bool {
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        let names = [&self.county, &self.region, &self.country, &self.place.country];
        same(rest, &self.whereabouts(false)) || same(rest, &self.whereabouts(true)) || rest.split(',').all(|part| names.iter().any(|n| same(part, n)))
    }
}

/// The places in the service's answer, best match first.
fn parse_hits(v: &Value) -> Vec<Hit> {
    let hits = v.get("results").and_then(Value::as_array).into_iter().flatten();
    hits.filter_map(|h| {
        let text = |key| h.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        Some(Hit { place: parse_place(h)?, county: text("admin2"), region: text("admin1"), country: text("country") })
    })
    .collect()
}

/// What to call each of `hits` so that they can be told apart, starting with
/// `asked` as typed: it is looked up again by that name. One that can't be
/// told from another before it is left out.
fn labels(asked: &str, hits: &[Hit]) -> Vec<String> {
    let twice = |h: &Hit| hits.iter().filter(|o| o.whereabouts(false) == h.whereabouts(false)).count() > 1;
    let mut out: Vec<String> = Vec::new();
    for h in hits {
        let at = h.whereabouts(twice(h));
        let label = if at.is_empty() { asked.to_string() } else { format!("{asked}, {at}") };
        if !out.contains(&label) {
            out.push(label);
        }
    }
    out
}

/// "2026-12-07"
fn parse_day(s: &str) -> Option<Day> {
    let mut it = s.split('-');
    let day = Day { year: it.next()?.parse().ok()?, month: it.next()?.parse().ok()?, day: it.next()?.parse().ok()? };
    ((1..=12).contains(&day.month) && (1..=31).contains(&day.day)).then_some(day)
}

fn parse_report(place: Place, v: &Value) -> Option<Report> {
    let now = v.get("current")?;
    let num = |v: &Value, key: &str| v.get(key)?.as_f64().map(|n| n as f32);
    let (sky, words) = describe(now.get("weather_code")?.as_i64()?);
    let daily = v.get("daily")?;
    let col = |key: &str| daily.get(key).and_then(Value::as_array);
    let (dates, codes) = (col("time")?, col("weather_code")?);
    let (highs, lows) = (col("temperature_2m_max")?, col("temperature_2m_min")?);
    let days = (0..dates.len())
        .filter_map(|i| {
            Some(DayAhead {
                day: parse_day(dates[i].as_str()?)?,
                sky: describe(codes.get(i)?.as_i64()?).0,
                high: highs.get(i)?.as_f64()? as f32,
                low: lows.get(i)?.as_f64()? as f32,
            })
        })
        .collect();
    let is_day = now.get("is_day").and_then(Value::as_i64) != Some(0);
    // Without these there is still a report.
    let hours = now.get("time").and_then(Value::as_str).and_then(|t| parse_hours(v.get("hourly")?, t)).unwrap_or_default();
    Some(Report {
        place: place.name,
        country: place.country,
        now: num(now, "temperature_2m")?,
        feels: num(now, "apparent_temperature")?,
        sky,
        words,
        is_day,
        days,
        hours,
        wind: num(now, "wind_speed_10m").unwrap_or(0.0),
        humidity: percent(now.get("relative_humidity_2m")),
    })
}

fn percent(v: Option<&Value>) -> u8 {
    v.and_then(Value::as_f64).unwrap_or(0.0).round().clamp(0.0, 100.0) as u8
}

/// The hours from the one that `now` ("2026-12-06T21:15") is in.
fn parse_hours(hourly: &Value, now: &str) -> Option<Vec<HourAhead>> {
    let col = |key: &str| hourly.get(key).and_then(Value::as_array);
    let (times, temps, codes) = (col("time")?, col("temperature_2m")?, col("weather_code")?);
    let hour = now.get(..13)?;
    let one = |(i, t): (usize, &str)| {
        Some(HourAhead {
            hour: t.get(11..13)?.parse().ok().filter(|h| *h < 24)?,
            sky: describe(codes.get(i)?.as_i64()?).0,
            is_day: col("is_day").and_then(|d| d.get(i)?.as_i64()) != Some(0),
            temp: temps.get(i)?.as_f64()? as f32,
            rain: percent(col("precipitation_probability").and_then(|r| r.get(i))),
        })
    };
    // Written like this they sort by time.
    let ahead = times.iter().enumerate().filter_map(|(i, t)| Some((i, t.as_str()?))).filter(|(_, t)| *t >= hour);
    Some(ahead.take(HOURS).filter_map(one).collect())
}

/// How strong the wind is, in the unit that goes with the temperature's.
pub fn wind(km_h: f32, fahrenheit: bool) -> i32 {
    (if fahrenheit { km_h / 1.609_344 } else { km_h }).round() as i32
}

/// The places called `name`; `None` without an answer.
fn search(net: &Net, name: &str, most: usize) -> windows::core::Result<Option<Vec<Hit>>> {
    let find = format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count={most}&language=en&format=json", url_encode(name));
    Ok(net.json(&find)?.map(|v| parse_hits(&v)))
}

/// The one place `asked` means: "London", or "London, Ontario, Canada" as
/// chosen from `find`'s list.
fn locate(net: &Net, asked: &str) -> windows::core::Result<Result<Place, Trouble>> {
    if let Some((name, rest)) = asked.split_once(',').filter(|(n, r)| !n.trim().is_empty() && !r.trim().is_empty()) {
        let Some(hits) = search(net, name.trim(), MOST_PLACES)? else { return Ok(Err(Trouble::Offline)) };
        if let Some(h) = hits.into_iter().find(|h| h.is_in(rest)) {
            return Ok(Ok(h.place));
        }
    }
    let Some(hits) = search(net, asked, 1)? else { return Ok(Err(Trouble::Offline)) };
    Ok(hits.into_iter().next().map(|h| h.place).ok_or(Trouble::NoSuchPlace))
}

fn look_up(asked: &str) -> windows::core::Result<Result<Report, Trouble>> {
    let net = Net::new()?;
    let place = match locate(&net, asked)? {
        Ok(p) => p,
        Err(t) => return Ok(Err(t)),
    };
    let (lat, lon) = place.at;
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.2}&longitude={lon:.2}\
         &current=temperature_2m,apparent_temperature,weather_code,is_day,relative_humidity_2m,wind_speed_10m\
         &hourly=temperature_2m,weather_code,precipitation_probability,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days={}",
        DAYS + 1
    );
    Ok(net.json(&url)?.and_then(|v| parse_report(place, &v)).ok_or(Trouble::Offline))
}

/// Looks for the places called `asked` in the background; `AppEvent::Places`
/// brings what to call each (none when it couldn't be asked).
pub fn find(asked: String, tx: EventSender) {
    crate::net::spawn("places", move || {
        let found = Net::new().and_then(|net| search(&net, &asked, MOST_PLACES)).unwrap_or_else(|e| {
            log::debug(&format!("looking for a place failed: {:#010x}", e.code().0));
            None
        });
        let names = labels(&asked, &found.unwrap_or_default());
        tx.send(AppEvent::Places { asked, names });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"current":{"time":"2026-12-06T21:00","temperature_2m":9.0,"apparent_temperature":7.1,"weather_code":3,"is_day":0},
        "daily":{"time":["2026-12-06","2026-12-07"],"weather_code":[3,61],"temperature_2m_max":[9.4,8.9],"temperature_2m_min":[8.7,-7.4]}}"#;

    /// With what was asked for since: wind, humidity and the hours.
    const HOURLY: &str = r#"{"current":{"time":"2026-12-24T11:15","temperature_2m":5.1,"apparent_temperature":2.0,"wind_speed_10m":9.2,"relative_humidity_2m":80,"weather_code":61,"is_day":1},
        "hourly":{"time":["2026-12-24T10:00","2026-12-24T11:00","2026-12-24T12:00","2026-12-24T18:00"],"temperature_2m":[4,5,6,3],"weather_code":[3,61,0,95],"precipitation_probability":[1,72,3,null],"is_day":[1,1,1,0]},
        "daily":{"time":["2026-12-24"],"temperature_2m_min":[1],"temperature_2m_max":[7],"weather_code":[95]}}"#;

    fn london() -> Place {
        Place { name: "London".into(), country: "GB".into(), at: (51.5, -0.12) }
    }

    #[test]
    fn the_unit_is_the_places_own_unless_chosen() {
        assert!(!fahrenheit(TempUnit::Auto, "IN") && fahrenheit(TempUnit::Auto, "US") && !fahrenheit(TempUnit::Auto, ""));
        assert!(fahrenheit(TempUnit::Fahrenheit, "IN") && !fahrenheit(TempUnit::Celsius, "US"));
        assert_eq!((degrees_unit(19.4, false), degrees_unit(19.4, true)), ("19°C".into(), "67°F".into()));
    }

    #[test]
    fn reads_the_services_answer() {
        let r = parse_report(london(), &serde_json::from_str(ANSWER).unwrap()).unwrap();
        assert_eq!((r.place.as_str(), r.country.as_str()), ("London", "GB"));
        assert_eq!((r.now, r.feels, r.words, r.is_day), (9.0, 7.1, "Cloudy", false));
        assert_eq!((r.hours.len(), r.humidity), (0, 0), "an answer without them is one all the same");
        assert_eq!(r.days[1], DayAhead { day: Day { year: 2026, month: 12, day: 7 }, sky: Sky::Rain, high: 8.9, low: -7.4 });
    }

    #[test]
    fn the_hours_begin_with_this_one() {
        let r = parse_report(london(), &serde_json::from_str(HOURLY).unwrap()).unwrap();
        assert_eq!((r.wind, r.humidity), (9.2, 80));
        let hours: Vec<(u8, Sky, bool, f32, u8)> = r.hours.iter().map(|h| (h.hour, h.sky, h.is_day, h.temp, h.rain)).collect();
        assert_eq!(hours, [(11, Sky::Rain, true, 5.0, 72), (12, Sky::Clear, true, 6.0, 3), (18, Sky::Storm, false, 3.0, 0)]);
        // Damaged columns leave hours out, never the report.
        for broken in [r#""time":[3,"x","2026-12-24T99:00"]"#, r#""time":null"#, r#""time":["2026-12-24T11:00"]"#] {
            let text = HOURLY.replace(r#""time":["2026-12-24T10:00","2026-12-24T11:00","2026-12-24T12:00","2026-12-24T18:00"]"#, broken);
            assert!(parse_report(london(), &serde_json::from_str(&text).unwrap()).is_some_and(|r| r.hours.len() < 2), "{broken}");
        }
        assert_eq!((wind(16.1, false), wind(16.1, true)), (16, 10));
    }

    fn idle() -> Service {
        let (tx, _) = EventSender::new(windows::Win32::Foundation::HWND::default());
        Service { who: [false; 3], place: "London".into(), units: TempUnit::Auto, tx: Some(tx), latest: None, trouble: None, asked: None, first: 10_000, asking: false, running: false }
    }

    #[test]
    fn it_is_asked_for_only_while_somebody_shows_it() {
        let mut s = idle();
        assert_eq!(s.due(20_000), None, "nobody");
        s.set(Who::Island, true, 0);
        assert_eq!((s.due(0), s.due(20_000)), (Some(10_000), Some(0)), "not in the first moments after the start");
        s.set(Who::Dock, true, 0);
        s.set(Who::Island, false, 0);
        assert_eq!(s.due(20_000), Some(0));
        s.set(Who::Dock, false, 0);
        assert_eq!(s.due(20_000), None);
        // The tab is looked at now.
        s.set(Who::Panel, true, 0);
        assert_eq!(s.due(0), Some(0));
        s.place.clear();
        assert_eq!(s.due(20_000), None, "no town was typed");
    }

    #[test]
    fn it_is_asked_again_after_half_an_hour_or_sooner_after_a_failure() {
        let mut s = idle();
        s.set(Who::Dock, true, 0);
        s.asked = Some(1_000);
        assert_eq!((s.due(1_000), s.due(FRESH_MS), s.due(FRESH_MS + 1_000)), (Some(FRESH_MS), Some(1_000), Some(0)));
        s.take(&Err(Trouble::Offline), 1_000);
        assert_eq!((s.due(1_000), s.due(AGAIN_MS + 1_000)), (Some(AGAIN_MS), Some(0)));
        // Whoever opens the tab doesn't wait that long, but no faster either than every few seconds.
        s.set(Who::Panel, true, 1_000 + RETRY_MS - 1);
        assert_ne!(s.due(1_000 + RETRY_MS - 1), Some(0));
        s.set(Who::Panel, false, 0);
        s.set(Who::Panel, true, 1_000 + RETRY_MS);
        assert_eq!(s.due(1_000 + RETRY_MS), Some(0));
        // A town nobody knows is not looked for again and again.
        s.asked = Some(0);
        s.take(&Err(Trouble::NoSuchPlace), 0);
        assert_eq!(s.due(FRESH_MS * 9), None);
        s.go_to("Paris");
        assert_eq!((s.due(20_000), s.trouble), (Some(0), None));
    }

    #[test]
    fn an_old_report_is_shown_nowhere() {
        let mut s = idle();
        let r = parse_report(london(), &serde_json::from_str(ANSWER).unwrap()).unwrap();
        s.take(&Ok(r.clone()), 5_000);
        assert_eq!(s.report(5_000 + STALE_MS - 1), Some(&r));
        assert_eq!(s.report(5_000 + STALE_MS), None);
        s.take(&Err(Trouble::Offline), 6_000);
        assert_eq!((s.report(6_000), s.trouble), (Some(&r), Some(Trouble::Offline)), "one failure takes nothing away");
        s.go_to("Paris");
        assert_eq!(s.report(6_000), None, "that was London's");
    }

    #[test]
    fn an_answer_without_a_place_or_weather_is_no_answer() {
        assert_eq!(parse_hits(&serde_json::json!({ "generationtime_ms": 0.1 })), vec![]);
        assert_eq!(parse_report(london(), &serde_json::json!({ "error": true })), None);
        let hit = serde_json::json!({ "results": [{ "name": "London", "country_code": "GB", "latitude": 51.5, "longitude": -0.12 }] });
        assert_eq!(parse_hits(&hit).into_iter().map(|h| h.place).collect::<Vec<_>>(), vec![london()]);
    }

    fn hit(county: &str, region: &str, country: &str, code: &str) -> Hit {
        Hit { place: Place { country: code.into(), ..london() }, county: county.into(), region: region.into(), country: country.into() }
    }

    #[test]
    fn places_of_one_name_are_told_apart_and_found_again_by_what_they_were_called() {
        let hits = [
            hit("Greater London", "England", "United Kingdom", "GB"),
            hit("", "Ontario", "Canada", "CA"),
            hit("Laurel", "Kentucky", "United States", "US"),
            hit("Pope", "Kentucky", "United States", "US"),
            hit("Pope", "Kentucky", "United States", "US"),
        ];
        let names = labels("London", &hits);
        assert_eq!(
            names,
            ["London, England, United Kingdom", "London, Ontario, Canada", "London, Laurel, Kentucky, United States", "London, Pope, Kentucky, United States"]
        );
        for (i, name) in names.iter().enumerate() {
            let rest = name.split_once(',').unwrap().1;
            assert_eq!(hits.iter().position(|h| h.is_in(rest)), Some(i), "{name}");
        }
        // By hand, in fewer words.
        assert!(hits[1].is_in("ontario") && hits[1].is_in(" CA") && !hits[0].is_in("Ontario"));
        // Known by its name only.
        assert_eq!(labels("Atlantis", &[hit("", "", "", "")]), ["Atlantis"]);
    }

    #[test]
    fn degrees_round_in_either_unit() {
        assert_eq!(degrees(9.4, false), "9°");
        assert_eq!(degrees(-0.4, false), "0°");
        assert_eq!(degrees(0.0, true), "32°");
        assert_eq!(degrees(37.0, true), "99°");
    }

    #[test]
    fn unknown_codes_still_have_a_picture() {
        assert_eq!(describe(95).0, Sky::Storm);
        assert_eq!(describe(1234).0, Sky::Cloudy);
    }

    /// Network check, run by hand: `cargo test weather_for_a_big_city -- --ignored`.
    #[test]
    #[ignore]
    fn weather_for_a_big_city() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let r = look_up("London").unwrap().unwrap();
        assert_eq!((r.place.as_str(), r.country.as_str(), r.days.len(), r.hours.len()), ("London", "GB", DAYS + 1, HOURS));
        assert_eq!(look_up("Qqzzxxyyvv").unwrap(), Err(Trouble::NoSuchPlace));
        let canada = look_up("London, Ontario, Canada").unwrap().unwrap();
        assert_eq!((canada.place.as_str(), canada.country.as_str()), ("London", "CA"));
        // A name that many Chinese towns have.
        let net = Net::new().unwrap();
        let hits = search(&net, "Chaoyang", MOST_PLACES).unwrap().unwrap();
        let names = labels("Chaoyang", &hits);
        assert!(names.len() > 1, "{} places", names.len());
        for name in names.iter().take(4) {
            assert!(look_up(name).unwrap().is_ok());
        }
    }
}
