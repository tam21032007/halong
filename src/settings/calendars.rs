//! Settings' "Your calendars": following a calendar by its secret link, with
//! the steps to find that link at Google Calendar, Outlook and Todoist.

use crate::calendar::feeds::{self, Check, Feed};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use super::widgets::{self, How};
use crate::ui::painter::{Align, Painter, TextStyle};

/// Where the link is found: the name, the settings page, and the steps.
pub struct Provider {
    pub name: &'static str,
    pub page: &'static str,
    pub steps: [&'static str; 3],
}

pub const PROVIDERS: [Provider; 3] = [
    Provider {
        name: "Google",
        page: "https://calendar.google.com/calendar/r/settings",
        steps: [
            k!("Open Google Calendar's settings with the button below."),
            k!("On the left, under \u{201C}Settings for my calendars\u{201D}, pick a calendar."),
            k!("Copy \u{201C}Secret address in iCal format\u{201D}, then press Paste link."),
        ],
    },
    Provider {
        name: "Outlook",
        page: "https://outlook.live.com/calendar/0/options/calendar/SharedCalendars",
        steps: [
            k!("Open Outlook's shared calendar settings with the button below."),
            k!("Under \u{201C}Publish a calendar\u{201D}, pick a calendar and \u{201C}Can view all details\u{201D}, then Publish."),
            k!("Copy the ICS link, then press Paste link."),
        ],
    },
    Provider {
        name: "Todoist",
        page: "https://app.todoist.com/app/settings/integrations",
        steps: [
            k!("Open Todoist's integration settings with the button below."),
            k!("Find \u{201C}Calendar Subscription URL\u{201D} (or a project's \u{201C}Project calendar feed\u{201D})."),
            k!("Copy the link, then press Paste link."),
        ],
    },
];

const LINE_H: f32 = 20.0;
const FEED_H: f32 = 30.0;
/// From the row's top to the provider choice.
const FIRST: f32 = 60.0;
/// The part above the list of calendars.
const ABOVE_LIST: f32 = 240.0;

/// What a press does here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CalHit {
    Provider(usize),
    Open(usize),
    Paste,
    Remove(usize),
}

/// The row's height with `feeds` calendars followed.
pub fn height(feeds: usize) -> f32 {
    ABOVE_LIST + feeds as f32 * FEED_H + 12.0
}

/// What the last link added came to, and how that is.
pub fn words(c: &Check) -> (String, How) {
    match c {
        Check::Idle => (tr("Only read: your calendar is never changed.").into(), How::Plain),
        Check::Checking => (tr("Checking the link\u{2026}").into(), How::Plain),
        Check::Found { name, events } => (if *events == 1 { trf("Found 1 event in {} \u{2713}", &[name]) } else { trf("Found {} events in {} \u{2713}", &[events, name]) }, How::Good),
        Check::NotALink => (tr("That isn't a calendar link: copy the link first, then press Paste link.").into(), How::Trouble),
        Check::NotCalendar => (tr("That link gives a web page, not a calendar: copy the secret (iCal) address.").into(), How::Trouble),
        Check::NoAnswer => (tr("The link didn't answer: check the internet connection, or copy it again.").into(), How::Trouble),
        Check::Already => (tr("That calendar is here already.").into(), How::Plain),
        Check::TooMany => (tr("Up to 8 calendars can be followed.").into(), How::Trouble),
    }
}

/// How a followed calendar is doing.
fn state_of(f: &Feed) -> String {
    match f.count {
        Some(1) => tr("1 event").into(),
        Some(n) => trf("{} events", &[&n]),
        None => tr("Not read yet").into(),
    }
}

/// Draws the part below the row's label; `chosen` is the provider shown.
pub fn draw(p: &mut Painter, r: RectF, chosen: usize, hits: &mut Vec<(RectF, CalHit)>) {
    let x0 = r.x + widgets::INSET;
    let y = r.y + FIRST;
    let names = PROVIDERS.map(|pr| pr.name);
    let segs = widgets::segments(p, x0, y + 14.0, &names, Some(chosen));
    hits.extend(segs.into_iter().enumerate().map(|(i, s)| (s, CalHit::Provider(i))));
    let pr = &PROVIDERS[chosen.min(PROVIDERS.len() - 1)];
    let step = widgets::said(p);
    for (k, s) in pr.steps.iter().enumerate() {
        p.text(&format!("{}.  {}", k + 1, tr(s)), RectF { x: x0, y: y + 40.0 + k as f32 * LINE_H, w: r.w - 2.0 * widgets::INSET, h: LINE_H }, &step);
    }
    let by = y + 40.0 + 3.0 * LINE_H + 8.0;
    let open = widgets::button(p, x0, by, &trf("Open {}", &[&pr.name]));
    hits.push((open, CalHit::Open(chosen)));
    let paste = widgets::button(p, open.x + open.w + 10.0, by, tr("Paste link"));
    hits.push((paste, CalHit::Paste));
    let (said, how) = words(&feeds::check());
    let st = how.style(p);
    p.text(&said, RectF { x: x0, y: by + 40.0, w: r.w - 2.0 * widgets::INSET, h: LINE_H }, &st);
    let mut fy = r.y + ABOVE_LIST;
    for (i, f) in feeds::feeds().iter().enumerate() {
        let line = RectF { x: x0, y: fy, w: r.w - 2.0 * widgets::INSET, h: FEED_H };
        p.circle(line.x + 5.0, line.y + FEED_H / 2.0, 4.0, f.colour);
        let name = widgets::style(12.5, 600, p.theme.text);
        p.text(&f.name, RectF { x: line.x + 18.0, w: line.w * 0.5, ..line }, &name);
        let soft = TextStyle { align: Align::Right, ..widgets::hint(p) };
        p.text(&state_of(f), RectF { x: line.x + line.w * 0.5, w: line.w * 0.5 - 36.0, ..line }, &soft);
        let x = RectF { x: line.x + line.w - 28.0, w: 28.0, ..line };
        widgets::cross(p, x, 10.0);
        hits.push((x, CalHit::Remove(i)));
        fy += FEED_H;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendars() {
        let ev = |start: i64| crate::calendar::ics::Event { title: "".into(), start, end: start, all_day: false, place: None };
        feeds::pretend(&["Work", "Todoist"], vec![(0, ev(0)), (0, ev(1)), (1, ev(2))]);
        crate::ui::painter::shot::take("settings-calendars", 640, height(2) as u32, |p| {
            let mut hits = Vec::new();
            draw(p, RectF { x: 0.0, y: 0.0, w: 640.0, h: height(2) }, 0, &mut hits);
        });
    }

    #[test]
    fn each_provider_opens_its_own_settings_over_https() {
        for p in &PROVIDERS {
            assert!(p.page.starts_with("https://"), "{}", p.name);
            assert!(p.steps.iter().all(|s| !s.is_empty()));
        }
        assert!(PROVIDERS[2].steps[1].contains("Calendar Subscription URL"));
    }

    #[test]
    fn what_a_link_came_to_is_said_plainly() {
        assert_eq!(words(&Check::Found { name: "Work".into(), events: 12 }), ("Found 12 events in Work \u{2713}".to_string(), How::Good));
        assert!(words(&Check::Found { name: "W".into(), events: 1 }).0.contains("1 event in"));
        assert_eq!((words(&Check::NotCalendar).1, words(&Check::Idle).1), (How::Trouble, How::Plain));
        assert_eq!(height(0) + 2.0 * FEED_H, height(2));
    }
}
