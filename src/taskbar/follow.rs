//! Following the windows of other programs. What Windows tells of them is taken in
//! whole, and then shown once: a window that comes to the front can be new, change which
//! button is lit and take a badge away, and each of these had the dock laid out and
//! painted by itself.
//!
//! Some windows say all the time that their title has changed. One that is known is read
//! at once when it says so, and then once more at the end of its turn (`Looks`), however
//! often it has said so meanwhile.
//!
//! The order of it is here, apart from Windows and the drawing, so that a test can count.

use std::time::{Duration, Instant};

use super::tasks::{ShellEvent, TaskList, TaskWindow};
use super::unheard_of;

/// How long a window's turn lasts. It ends when it was to end, whatever is said in it.
const TURN: Duration = Duration::from_millis(500);
/// A timer may be this much too early for what it was set to.
const EARLY: Duration = Duration::from_millis(20);

/// Something that is looked at again when its turn ends.
#[derive(Clone, Copy, Debug)]
struct Turn {
    ends: Instant,
    /// It was asked for since.
    again: bool,
}

impl Turn {
    fn new(now: Instant) -> Turn {
        Turn { ends: now + TURN, again: false }
    }

    /// Whether it has ended at `now`, or nearly.
    fn over(&self, now: Instant) -> bool {
        now + EARLY >= self.ends
    }
}

/// When windows are looked at again: known ones that say that they have changed, and all
/// of them, for those that come without a word. One timer is for both, and none runs
/// when nothing waits.
#[derive(Default)]
pub(super) struct Looks {
    said: Vec<(isize, Turn)>,
    around: Option<Turn>,
}

impl Looks {
    /// The known window `w` says that its title or icon is another. Whether it is read at
    /// once: else that is done at the end of its turn.
    pub fn says(&mut self, w: isize, now: Instant) -> bool {
        match self.said.iter_mut().find(|(h, _)| *h == w) {
            Some((_, t)) if !t.over(now) => {
                t.again = true;
                false
            }
            Some((_, t)) => {
                *t = Turn::new(now);
                true
            }
            None => {
                self.said.push((w, Turn::new(now)));
                true
            }
        }
    }

    /// Window `w` has just been read for something else, which is newer than what waits.
    pub fn was_read(&mut self, w: isize) {
        if let Some((_, t)) = self.said.iter_mut().find(|(h, _)| *h == w) {
            t.again = false;
        }
    }

    /// Window `w` has gone. Its number may be another one's soon.
    pub fn forget(&mut self, w: isize) {
        self.said.retain(|(h, _)| *h != w);
    }

    /// All windows are looked at when half a second has passed. Asked for all the time,
    /// that isn't put off all the time: there is one look after another.
    pub fn look_around(&mut self, now: Instant) {
        match &mut self.around {
            Some(t) => t.again = true,
            None => self.around = Some(Turn::new(now)),
        }
    }

    /// What is to be done at `now`: these windows are read, and whether all are looked at.
    /// Whoever said something in its turn has the next one from now on.
    pub fn due(&mut self, now: Instant) -> (Vec<isize>, bool) {
        let mut read = Vec::new();
        self.said.retain_mut(|(w, t)| {
            if !t.over(now) {
                return true;
            }
            if t.again {
                read.push(*w);
                *t = Turn::new(now);
                return true;
            }
            false
        });
        let around = self.around.is_some_and(|t| t.over(now));
        if around {
            self.around = self.around.filter(|t| t.again).map(|_| Turn::new(now));
        }
        (read, around)
    }

    /// When there is something to do next. A window that has said nothing since it was
    /// read waits for nothing.
    pub fn next(&self) -> Option<Instant> {
        self.said.iter().filter(|(_, t)| t.again).map(|(_, t)| t.ends).chain(self.around.map(|t| t.ends)).min()
    }
}

/// Whoever follows them: the dock (`Host`), or in tests something that counts.
pub(super) trait Follows {
    fn tasks(&mut self) -> &mut TaskList;
    /// Asks Windows about window `w`; `None`: it has no button.
    fn ask(&mut self, w: isize) -> Option<TaskWindow>;
    /// The app in front has nothing unread any more. True when it had.
    fn saw_active(&mut self) -> bool;
    /// Every dock is drawn, and what hangs on it follows: lists, previews, hiding.
    fn show(&mut self);
    fn looks(&mut self) -> &mut Looks;
    /// Somebody is looking at a list of windows with `w` in it.
    fn is_watched(&self, w: isize) -> bool;
    /// `w` is called something else, which only such a list says.
    fn renamed(&mut self);
}

/// Runs `f` on the list. True when the row of buttons is another one: a title alone
/// changes nothing on the dock.
pub(super) fn changes(tasks: &mut TaskList, f: impl FnOnce(&mut TaskList) -> bool) -> bool {
    let (groups, active) = (tasks.groups().to_vec(), tasks.active());
    f(tasks) && (tasks.groups() != groups.as_slice() || tasks.active() != active)
}

/// Asks about these windows, which gain, keep or lose their button. Whether the row is
/// another one, and which of them are new.
fn take_in(d: &mut impl Follows, windows: &[isize]) -> (bool, Vec<isize>) {
    let (mut row, mut new) = (false, Vec::new());
    for &w in windows {
        let task = d.ask(w);
        match task {
            Some(_) => d.looks().was_read(w),
            None => d.looks().forget(w),
        }
        if task.is_some() && d.tasks().window(w).is_none() {
            new.push(w);
        }
        row |= changes(d.tasks(), |t| match task {
            Some(tw) => t.upsert(tw),
            None => t.remove(w),
        });
    }
    (row, new)
}

/// The same, and shows what has come of all of them. Those that are new.
pub(super) fn read(d: &mut impl Follows, windows: &[isize]) -> Vec<isize> {
    let title = |t: &TaskList, w: isize| t.window(w).map(|w| w.title.clone());
    let watched: Vec<_> = windows.iter().filter(|w| d.is_watched(**w)).copied().collect();
    let before: Vec<_> = watched.iter().map(|w| title(d.tasks(), *w)).collect();
    let (row, new) = take_in(d, windows);
    if row {
        d.show();
    } else if watched.iter().zip(before).any(|(w, was)| title(d.tasks(), *w) != was) {
        d.renamed();
    }
    new
}

/// Window `w` says that its title or icon is another one. Those that are new.
pub(super) fn changed(d: &mut impl Follows, w: isize, now: Instant) -> Vec<isize> {
    // One without a button may get it now, and somebody looks at the other.
    let at_once = d.tasks().window(w).is_none() || d.is_watched(w);
    if at_once || d.looks().says(w, now) { read(d, &[w]) } else { Vec::new() }
}

/// Window `w` was closed.
pub(super) fn destroyed(d: &mut impl Follows, w: isize) {
    d.looks().forget(w);
    if changes(d.tasks(), |t| t.remove(w)) {
        d.show();
    }
}

/// Window `w` has come to the front; `None`: one without a button. It is returned when
/// it is new.
pub(super) fn activated(d: &mut impl Follows, w: Option<isize>) -> Option<isize> {
    let tasks = &*d.tasks();
    let unheard = unheard_of(&ShellEvent::Activated(w), |h| tasks.window(h).is_some());
    let (mut row, new) = take_in(d, unheard.as_slice());
    row |= changes(d.tasks(), |t| t.set_active(w));
    // The badge goes with that, not a moment later.
    row |= d.saw_active();
    if row {
        d.show();
    }
    new.first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::store::NotifItem;
    use crate::taskbar::badges::Badges;
    use std::collections::HashMap;

    /// Docks that only count.
    #[derive(Default)]
    struct Counts {
        tasks: TaskList,
        badges: Badges,
        /// What Windows would say of each window.
        windows: HashMap<isize, TaskWindow>,
        asked: usize,
        /// Of each time that every dock is drawn: the button that is lit, and all badges.
        drawn: Vec<(Option<String>, usize)>,
        looks: Looks,
        watched: Option<isize>,
        renamed: usize,
    }

    fn window(w: isize, app: &str) -> TaskWindow {
        TaskWindow { hwnd: w, title: format!("window {w}"), aumid: Some(app.into()), exe: String::new() }
    }

    impl Counts {
        /// With these windows open, all known, and one message unread for each app in
        /// `unread`.
        fn new(open: &[(isize, &str)], unread: &[&str]) -> Counts {
            let mut c = Counts::default();
            for (w, app) in open {
                c.windows.insert(*w, window(*w, app));
            }
            read(&mut c, &open.iter().map(|o| o.0).collect::<Vec<_>>());
            c.badges.update(&unread.iter().zip(1..).map(|(app, id)| NotifItem { id, aumid: app.to_string(), ..NotifItem::default() }).collect::<Vec<_>>());
            (c.asked, c.drawn) = (0, Vec::new());
            c
        }

        fn lit(&self) -> Option<String> {
            let active = self.tasks.active()?;
            self.tasks.group_of(active).map(|g| self.tasks.groups()[g].key.clone())
        }

        fn unread(&self) -> usize {
            self.tasks.groups().iter().map(|g| self.badges.count(&[g.key.clone()])).sum()
        }

        /// How often each dock was drawn: laid out once and painted once each time.
        fn passes(&self) -> usize {
            self.drawn.len()
        }
    }

    impl Follows for Counts {
        fn tasks(&mut self) -> &mut TaskList {
            &mut self.tasks
        }

        fn ask(&mut self, w: isize) -> Option<TaskWindow> {
            self.asked += 1;
            self.windows.get(&w).cloned()
        }

        fn saw_active(&mut self) -> bool {
            self.lit().is_some_and(|key| self.badges.saw(&[key]))
        }

        fn show(&mut self) {
            self.drawn.push((self.lit(), self.unread()));
        }

        fn looks(&mut self) -> &mut Looks {
            &mut self.looks
        }

        fn is_watched(&self, w: isize) -> bool {
            self.watched == Some(w)
        }

        fn renamed(&mut self) {
            self.renamed += 1;
        }
    }

    impl Counts {
        /// As `Host::on_look_timer`, but for the look at all windows.
        fn timer(&mut self, now: Instant) {
            let (due, _) = self.looks.due(now);
            read(self, &due);
        }

        fn title(&mut self, w: isize, app: &str, title: &str) {
            self.windows.insert(w, TaskWindow { title: title.into(), ..window(w, app) });
        }

        fn shown_title(&self, w: isize) -> String {
            self.tasks.window(w).map(|w| w.title.clone()).unwrap_or_default()
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn known_redraw_bursts_have_a_bounded_trailing_read() {
        let mut c = Counts::new(&[(1, "a")], &[]);
        let start = Instant::now();
        for i in 0..100 {
            c.title(1, "a", &format!("{i} %"));
            changed(&mut c, 1, start + ms(4 * i));
        }
        assert_eq!((c.asked, c.shown_title(1).as_str()), (1, "0 %"), "the first is read at once");
        // The end of the turn doesn't move, however late the last one was.
        assert_eq!(c.looks.next(), Some(start + TURN));
        c.timer(start + TURN);
        assert_eq!((c.asked, c.shown_title(1).as_str(), c.passes()), (2, "99 %", 0));
        assert_eq!(c.looks.next(), None, "and no timer is left");
        // Quiet since then: the next one counts at once again.
        assert_eq!(c.looks.due(start + TURN * 2), (vec![], false));
        changed(&mut c, 1, start + TURN * 3);
        assert_eq!(c.asked, 3);
    }

    #[test]
    fn a_window_that_never_stops_is_read_twice_a_second_and_another_one_is_not_held_up() {
        let mut c = Counts::new(&[(1, "a"), (2, "b")], &[]);
        let start = Instant::now();
        // Ten seconds, a hundred times a second.
        for i in 0..1000 {
            let now = start + ms(10 * i);
            if c.looks.next().is_some_and(|t| t <= now) {
                c.timer(now);
            }
            changed(&mut c, 1, now);
        }
        assert!((20..=21).contains(&c.asked), "{}", c.asked);
        changed(&mut c, 2, start + ms(9_991));
        assert!((21..=22).contains(&c.asked), "at once");
    }

    #[test]
    fn destroy_invalidates_a_queued_redraw() {
        let mut c = Counts::new(&[(1, "a")], &[]);
        let start = Instant::now();
        changed(&mut c, 1, start);
        changed(&mut c, 1, start + ms(10));
        c.windows.remove(&1);
        destroyed(&mut c, 1);
        assert_eq!((c.looks.next(), c.passes()), (None, 1));
        // Another program's window gets the number, and is read as what it is.
        c.windows.insert(1, window(1, "z"));
        assert_eq!(changed(&mut c, 1, start + ms(20)), [1]);
        let asked = c.asked;
        c.timer(start + TURN);
        assert_eq!((c.asked, c.tasks.groups()[0].key.as_str()), (asked, "z"), "nothing of the old one is left");
        // Read for another reason meanwhile, it isn't read once more.
        changed(&mut c, 1, start + ms(30));
        changed(&mut c, 1, start + ms(40));
        read(&mut c, &[1]);
        assert_eq!(c.looks.next(), None);
    }

    #[test]
    fn unknown_windows_skip_the_batch() {
        let mut c = Counts::new(&[(1, "a")], &[]);
        let start = Instant::now();
        // Without a button yet, each time it says something it may get it.
        assert!(changed(&mut c, 2, start).is_empty() && changed(&mut c, 2, start + ms(1)).is_empty());
        c.windows.insert(2, window(2, "b"));
        assert_eq!(changed(&mut c, 2, start + ms(2)), [2]);
        assert_eq!((c.asked, c.passes()), (3, 1));
        // One in the previews that are open is read each time, and they say what it is called.
        c.watched = Some(1);
        for i in 0..3 {
            c.title(1, "a", &format!("song {i}"));
            changed(&mut c, 1, start + ms(3 + i));
        }
        assert_eq!((c.asked, c.renamed, c.passes()), (6, 3, 1));
        changed(&mut c, 1, start + ms(9));
        assert_eq!(c.renamed, 3, "the same name again");
    }

    #[test]
    fn a_steady_stream_cannot_put_off_the_look_for_windows_without_a_word() {
        let (mut l, start) = (Looks::default(), Instant::now());
        // Something happens every 100 ms for two seconds.
        let mut looks = Vec::new();
        for i in 0..20 {
            let now = start + ms(100 * i);
            if l.next().is_some_and(|t| t <= now) && l.due(now).1 {
                looks.push(100 * i);
            }
            l.look_around(now);
        }
        assert_eq!(looks, [500, 1000, 1500]);
        // One more after the last, half a second later at least, and then none.
        assert!(l.due(start + ms(2000)).1);
        assert!(l.next().is_none() || l.due(start + ms(2500)).1);
        assert_eq!(l.next(), None);
    }

    #[test]
    fn activation_paints_the_final_badge_once() {
        let mut c = Counts::new(&[(1, "a"), (2, "b")], &["b"]);
        activated(&mut c, Some(1));
        assert_eq!((c.passes(), c.asked), (1, 0));
        c.drawn.clear();
        // B is lit and its badge gone in one and the same picture.
        assert_eq!(activated(&mut c, Some(2)), None);
        assert_eq!((c.drawn.as_slice(), c.asked), (&[(Some("b".to_string()), 0)][..], 0));
        // The same again is nothing new.
        c.drawn.clear();
        activated(&mut c, Some(2));
        assert_eq!(c.passes(), 0);
        // It is in front already as a message comes, and is told so once more.
        c.badges.update(&[NotifItem { id: 9, aumid: "b".into(), ..NotifItem::default() }]);
        activated(&mut c, Some(2));
        assert_eq!(c.drawn, [(Some("b".into()), 0)], "only the badge was new");
        // To the desktop, or to a window without a button.
        c.drawn.clear();
        activated(&mut c, None);
        assert_eq!(c.drawn, [(None, 0)]);
    }

    #[test]
    fn activation_still_discovers_unknown_windows() {
        let mut c = Counts::new(&[(1, "a")], &["b"]);
        activated(&mut c, Some(1));
        (c.asked, c.drawn) = (0, Vec::new());
        // It comes to the front before Windows says that it was made (#205).
        c.windows.insert(2, window(2, "b"));
        assert_eq!(activated(&mut c, Some(2)), Some(2), "it is new, and may get the keyboard");
        assert_eq!((c.asked, c.drawn.as_slice()), (1, &[(Some("b".to_string()), 0)][..]));
        assert_eq!(c.tasks.groups().len(), 2);
        // One that has no button is asked about, and nothing on the dock but the light changes.
        assert_eq!(activated(&mut c, Some(3)), None);
        assert_eq!((c.asked, c.passes(), c.tasks.groups().len()), (2, 2, 2));
    }

    #[test]
    fn several_windows_that_came_or_went_are_shown_at_once() {
        let mut c = Counts::new(&[(1, "a"), (2, "b")], &[]);
        c.windows.remove(&1);
        c.windows.insert(3, window(3, "c"));
        c.windows.insert(4, window(4, "d"));
        assert_eq!(read(&mut c, &[1, 3, 4]), [3, 4]);
        assert_eq!((c.asked, c.passes()), (3, 1));
        // Another title is nothing the dock shows.
        c.windows.insert(3, TaskWindow { title: "other".into(), ..window(3, "c") });
        assert!(read(&mut c, &[3]).is_empty());
        assert_eq!((c.passes(), c.tasks.window(3).map(|w| w.title.as_str())), (1, Some("other")));
    }
}
