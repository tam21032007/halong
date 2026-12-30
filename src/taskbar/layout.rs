//! Pure layout of one dock: Start and the app icons, a divider, then the
//! status items in the chosen order and the Show desktop strip.
//!
//! A dock lays out along its length: left to right on a bottom or top
//! dock, top to bottom on a left or right one. Below, "along" sizes are
//! measured that way; every cell spans the dock's full thickness, and
//! positions are relative to the dock's own corner.
//!
//! As islands (`layout_islands`) the same cells stand in groups, each on a
//! piece of glass of its own with a gap to the next: the apps, each gauge, the
//! tray, Windows' signs with the clock.

use crate::config::{DEFAULT_STATUS_ORDER, STATUS_ITEMS, StatusItem};
use crate::layout::RectF;

/// Space before the first cell and after the last.
pub const DOCK_PAD: f32 = 6.0;
pub const BUTTON_W: f32 = 36.0;
/// The slot holding the thin line between the apps and the rest.
pub const DIVIDER: f32 = 13.0;
pub const CHEVRON_W: f32 = 26.0;
pub const TRAY_W: f32 = 30.0;
const COMPACT_CHEVRON_W: f32 = 20.0;
const COMPACT_TRAY_W: f32 = 24.0;
/// Battery icon and percentage, side by side (stacked on a vertical dock).
pub const BATTERY_LEN: f32 = 62.0;
pub const BATTERY_LEN_V: f32 = 40.0;
// Keep room for the percentage (including 100%) and both lines on a side dock.
const COMPACT_BATTERY_LEN: f32 = 58.0;
const COMPACT_BATTERY_LEN_V: f32 = 36.0;
/// Time over date (the short two-line clock on a vertical dock).
pub const CLOCK_LEN: f32 = 74.0;
pub const CLOCK_LEN_V: f32 = 40.0;
/// The keyboard language: three letters over two (one line down a side).
pub const LANG_LEN: f32 = 48.0;
pub const LANG_LEN_V: f32 = 36.0;
/// The network's speed beside its icon (under it down a side), when it
/// always shows.
pub const SPEED_LEN: f32 = 46.0;
pub const SPEED_LEN_V: f32 = 34.0;
/// The speed on its own, with the network icon turned off.
pub const SPEED_ALONE_LEN: f32 = 52.0;
/// The strip that shows the desktop, at the very end.
pub const DESKTOP_W: f32 = 22.0;

/// Between two islands.
pub const ISLAND_GAP: f32 = 8.0;
/// Before the first app and after the last, and the same for Windows' signs and
/// the tray icons: enough for the round end.
const APPS_PAD: f32 = 5.0;
const SIGNS_PAD: f32 = 9.0;
const TRAY_PAD: f32 = 5.0;
/// One of those icons on an island, and the "+n" after them.
pub const ISLAND_TRAY_W: f32 = 32.0;
const TRAY_MORE_W: f32 = 36.0;
/// Windows' signs stand closer together there than in one long dock.
pub const SIGN_W: f32 = 26.0;
const COMPACT_SIGN_W: f32 = 22.0;
/// This many apps count for more than any gauge.
const APPS_FIRST: usize = 4;

/// What the dock measures: each a picture with a word or two.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Gauge {
    Cpu,
    Memory,
    Disk,
    Weather,
    /// What is left of the AI plans.
    Limits,
    /// How long the PC was used today.
    Screentime,
    /// What goes through the network, both ways.
    Traffic,
    /// What was done there in the last seven days.
    GitHub,
    /// The desktop's picture.
    Wallpaper,
}

pub const GAUGES: usize = 9;

impl Gauge {
    /// Its place among the items beside the apps.
    pub fn item(self) -> StatusItem {
        match self {
            Gauge::Cpu => StatusItem::Cpu,
            Gauge::Memory => StatusItem::Memory,
            Gauge::Disk => StatusItem::Disk,
            Gauge::Weather => StatusItem::Weather,
            Gauge::Limits => StatusItem::Limits,
            Gauge::Screentime => StatusItem::Screentime,
            Gauge::Traffic => StatusItem::Traffic,
            Gauge::GitHub => StatusItem::GitHub,
            Gauge::Wallpaper => StatusItem::Wallpaper,
        }
    }

    pub fn of(item: StatusItem) -> Option<Gauge> {
        [Gauge::Cpu, Gauge::Memory, Gauge::Disk, Gauge::Weather, Gauge::Limits, Gauge::Screentime, Gauge::Traffic, Gauge::GitHub, Gauge::Wallpaper].into_iter().find(|g| g.item() == item)
    }
}

/// What shares a piece of glass when the dock is islands.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    /// Start, Search, the apps and the Recycle Bin.
    Apps,
    Gauge(Gauge),
    /// The processor and the memory, side by side.
    Load,
    Tray,
    /// The weather, Windows' signs and the clock.
    Signs,
    /// The way to the desktop.
    Desktop,
}

/// One island. An order of one's own can part the signs: `nth` counts the
/// islands of a kind.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Group {
    pub kind: Kind,
    pub nth: u8,
    pub rect: RectF,
}

/// Where everything on one dock goes (DIPs, from the dock's corner).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DockParts {
    /// The dock's length.
    pub len: f32,
    pub start: RectF,
    /// None when it's switched off.
    pub search: Option<RectF>,
    pub tasks: Vec<RectF>,
    /// Shown when not every app fits; lists the rest.
    pub more: Option<RectF>,
    /// The Recycle Bin, between two lines after the apps, when it's switched
    /// on (#364): the slot of the line before it, and its own.
    pub bin_divider: Option<RectF>,
    pub bin: Option<RectF>,
    pub divider: RectF,
    /// The "^" button for tray icons kept off the dock.
    pub chevron: Option<RectF>,
    pub tray: Vec<RectF>,
    /// "+n" for those there is no room for (islands without "^").
    pub tray_more: Option<RectF>,
    /// None on a PC without a microphone, or when it's switched off.
    pub mic: Option<RectF>,
    /// Only with more than one keyboard language.
    pub lang: Option<RectF>,
    /// The network: its speed on a click.
    pub net: Option<RectF>,
    /// The speaker: its level, the volume on a click (#37).
    pub sound: Option<RectF>,
    /// Quick settings, on a PC without a battery.
    pub quick: Option<RectF>,
    /// None on a PC without a battery.
    pub battery: Option<RectF>,
    /// Only when it's switched on (the notch shows the time too).
    pub clock: Option<RectF>,
    /// The "Show desktop" strip, when it's switched on.
    pub desktop: Option<RectF>,
    /// Those that are switched on and have something to show.
    pub gauges: Vec<(Gauge, RectF)>,
    /// Only while an app uses it.
    pub camera: Option<RectF>,
}

/// What a dock holds besides Start.
#[derive(Clone, Copy, Debug)]
pub struct Contents {
    /// Start's button switched off: it takes no room (#40).
    pub no_start: bool,
    pub search: bool,
    pub tasks: usize,
    pub bin: bool,
    pub tray: usize,
    pub chevron: bool,
    /// More of them than the row has room for (islands only).
    pub tray_more: bool,
    pub mic: bool,
    pub lang: bool,
    /// The network's icon.
    pub net: bool,
    /// The network's speed always shows: beside its icon, or alone.
    pub net_speed: bool,
    pub sound: bool,
    pub quick: bool,
    pub battery: bool,
    pub clock: bool,
    pub desktop: bool,
    pub status_order: [StatusItem; STATUS_ITEMS],
    pub compact_status_icons: bool,
    pub camera: bool,
    /// How long each gauge is with what it shows (`gauges.rs`); 0: not there.
    pub gauges: [f32; GAUGES],
    /// As islands, the processor and the memory share one.
    pub load_together: bool,
    /// How long the keyboard language, the battery and the clock are as islands
    /// show them, on one line: that depends on the words.
    pub lang_len: f32,
    pub battery_len: f32,
    pub clock_len: f32,
}

impl Contents {
    const EMPTY: Self = Self {
        no_start: false, search: false, tasks: 0, bin: false, tray: 0, chevron: false, tray_more: false,
        mic: false, lang: false, net: false, net_speed: false, sound: false,
        quick: false, battery: false, clock: false, desktop: false,
        status_order: DEFAULT_STATUS_ORDER,
        compact_status_icons: false,
        camera: false, gauges: [0.0; GAUGES], load_together: false, lang_len: 0.0, battery_len: 0.0, clock_len: 0.0,
    };
}

impl Default for Contents {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Lays out a dock `thick` DIPs thick that may be at most `max_len` long,
/// with Start's and the apps' buttons `button` long.
pub fn layout_dock(thick: f32, max_len: f32, vertical: bool, contents: Contents, button: f32) -> DockParts {
    let Contents { no_start, search, tasks, bin, tray, chevron, mic, lang, net, net_speed, sound, quick, battery, clock, desktop, status_order, compact_status_icons, camera, gauges, .. } = contents;
    // The status area grows with the apps' icons, so the tray and the rest
    // stay in the same proportion to them.
    let k = button / BUTTON_W;
    let (chevron_w, tray_w) = if compact_status_icons { (COMPACT_CHEVRON_W, COMPACT_TRAY_W) } else { (CHEVRON_W, TRAY_W) };
    let (chevron_w, tray_w) = (chevron_w * k, tray_w * k);
    let cell = |at: f32, size: f32| {
        if vertical { RectF { x: 0.0, y: at, w: thick, h: size } } else { RectF { x: at, y: 0.0, w: size, h: thick } }
    };
    let battery_len = match (compact_status_icons, vertical) {
        (true, true) => COMPACT_BATTERY_LEN_V,
        (true, false) => COMPACT_BATTERY_LEN,
        (false, true) => BATTERY_LEN_V,
        (false, false) => BATTERY_LEN,
    };
    let clock_len = if vertical { CLOCK_LEN_V } else { CLOCK_LEN };
    let (battery_len, clock_len) = (battery_len * k, clock_len * k);
    let battery_len = if battery { battery_len } else { 0.0 };
    let clock_len = if clock { clock_len } else { 0.0 };
    // With nothing after it, there is nothing to divide; the bin has a line
    // on both sides.
    let gauges_len: f32 = gauges.iter().sum();
    let divider_len = if bin || tray > 0 || chevron || mic || lang || net || sound || quick || battery || clock || desktop || camera || gauges_len > 0.0 { DIVIDER } else { 0.0 };
    let desktop_len = if desktop { DESKTOP_W } else { 0.0 };
    let mic_len = if mic { tray_w } else { 0.0 };
    let camera_len = if camera { tray_w } else { 0.0 };
    let net_len = match (net, net_speed, vertical) {
        (_, false, _) => tray_w,
        (true, true, false) => tray_w + SPEED_LEN * k,
        (true, true, true) => tray_w + SPEED_LEN_V * k,
        (false, true, false) => SPEED_ALONE_LEN * k,
        (false, true, true) => SPEED_LEN_V * k,
    };
    let net = net || net_speed;
    let icons_len = if net { net_len } else { 0.0 } + tray_w * (usize::from(sound) + usize::from(quick)) as f32;
    let lang_len = match (lang, vertical) {
        (false, _) => 0.0,
        (true, false) => LANG_LEN * k,
        (true, true) => LANG_LEN_V * k,
    };
    let tail = divider_len + if chevron { chevron_w } else { 0.0 } + tray_w * tray as f32 + mic_len + lang_len + icons_len + battery_len + clock_len + desktop_len + camera_len + gauges_len;
    let search_len = if search { button } else { 0.0 };
    let start_len = if no_start { 0.0 } else { button };
    let bin_len = if bin { DIVIDER + button } else { 0.0 };
    let fixed = DOCK_PAD + start_len + search_len + bin_len + tail + DOCK_PAD;

    // When the apps don't fit, keep a slot for "more".
    let (shown, more) = if fixed + button * tasks as f32 <= max_len {
        (tasks, false)
    } else {
        ((((max_len - fixed - button) / button).floor().max(0.0) as usize).min(tasks), true)
    };
    // A few apps count for more than any gauge (see `layout_islands`).
    if shown < tasks.min(APPS_FIRST)
        && let Some(last) = status_order.iter().rev().filter_map(|i| Gauge::of(*i)).find(|g| gauges[*g as usize] > 0.0)
    {
        let mut fewer = contents;
        fewer.gauges[last as usize] = 0.0;
        return layout_dock(thick, max_len, vertical, fewer, button);
    }

    let mut at = DOCK_PAD;
    let mut take = |size: f32| {
        let r = cell(at, size);
        at += size;
        r
    };
    let start = take(start_len);
    let search = search.then(|| take(search_len));
    let task_cells = (0..shown).map(|_| take(button)).collect();
    let more = more.then(|| take(button));
    let bin_divider = bin.then(|| take(DIVIDER));
    let bin = bin.then(|| take(button));
    let divider = take(divider_len);
    let mut parts = DockParts { start, search, tasks: task_cells, more, bin_divider, bin, divider, ..DockParts::default() };
    for item in status_order {
        match item {
            StatusItem::Tray => {
                parts.chevron = chevron.then(|| take(chevron_w));
                parts.tray = (0..tray).map(|_| take(tray_w)).collect();
            }
            StatusItem::Mic => parts.mic = mic.then(|| take(mic_len)),
            StatusItem::Language => parts.lang = lang.then(|| take(lang_len)),
            StatusItem::Network => parts.net = net.then(|| take(net_len)),
            StatusItem::Sound => parts.sound = sound.then(|| take(tray_w)),
            StatusItem::Quick => parts.quick = quick.then(|| take(tray_w)),
            StatusItem::Battery => parts.battery = battery.then(|| take(battery_len)),
            StatusItem::Clock => parts.clock = clock.then(|| take(clock_len)),
            StatusItem::Camera => parts.camera = camera.then(|| take(camera_len)),
            StatusItem::Cpu
            | StatusItem::Memory
            | StatusItem::Disk
            | StatusItem::Weather
            | StatusItem::Limits
            | StatusItem::Screentime
            | StatusItem::Traffic
            | StatusItem::GitHub
            | StatusItem::Wallpaper => {
                if let Some(g) = Gauge::of(item).filter(|g| gauges[*g as usize] > 0.0) {
                    parts.gauges.push((g, take(gauges[g as usize])));
                }
            }
            // On one long dock they are always the first.
            StatusItem::Apps => {}
        }
    }
    parts.desktop = desktop.then(|| take(desktop_len));
    parts.len = at + DOCK_PAD;
    parts
}

/// The same dock stretched to `span` (DIP): Start and the apps
/// centred on it, and from the Recycle Bin or the divider on at its far end, as Windows'
/// taskbar has them. Apps that can't be centred stop before the divider.
/// Down a side dock with `top`, Start and the apps stay at the top instead,
/// and new apps are added below the last one, so no gap opens above them.
pub fn stretch(parts: &DockParts, span: f32, vertical: bool, top: bool) -> DockParts {
    let room = span - parts.len;
    if room <= 0.0 {
        return parts.clone();
    }
    let along = |r: &RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
    let last = parts.more.or(parts.tasks.last().copied()).unwrap_or(parts.start);
    let (from, _) = along(&parts.start);
    let (at, len) = along(&last);
    let head = if vertical && top { 0.0 } else { ((span - from - (at + len)) / 2.0).clamp(0.0, room) };
    let shift = |by: f32| move |r: RectF| if vertical { RectF { y: r.y + by, ..r } } else { RectF { x: r.x + by, ..r } };
    let (h, t) = (shift(head), shift(room));
    parts.mapped(span, h, t, t)
}

/// One cell, for `layout_islands`: what it is, and which field it goes to.
#[derive(Clone, Copy)]
enum Cell {
    Start,
    Search,
    Task,
    More,
    BinDivider,
    Bin,
    Chevron,
    Tray,
    TrayMore,
    Mic,
    Camera,
    Lang,
    Net,
    Sound,
    Quick,
    Battery,
    Clock,
    Desktop,
    Gauge(Gauge),
}

/// One island before it has a place.
struct Planned {
    kind: Kind,
    cells: Vec<(Cell, f32)>,
}

impl Planned {
    /// Its cells and its two ends; at least as long as it is thick, so that it
    /// is never less than round.
    fn len(&self, thick: f32) -> f32 {
        let pad = match self.kind {
            Kind::Apps => APPS_PAD,
            Kind::Signs => SIGNS_PAD,
            Kind::Tray => TRAY_PAD,
            Kind::Gauge(_) | Kind::Load | Kind::Desktop => 0.0,
        };
        (self.filled() + 2.0 * pad).max(thick)
    }

    /// The gauge that goes first when there is no room.
    fn last_gauge(&self) -> Option<Gauge> {
        self.cells.iter().rev().find_map(|(c, _)| if let Cell::Gauge(g) = c { Some(*g) } else { None })
    }

    fn filled(&self) -> f32 {
        self.cells.iter().map(|(_, len)| len).sum()
    }
}

/// What stands beside the apps, in its order: neighbours of a kind share an
/// island. A gauge has its own, but the processor and the memory can share one,
/// which stands where the first of them would, and the weather is the first of
/// the signs. Behind so many of them the apps stand.
fn beside_the_apps(thick: f32, c: &Contents, k: f32) -> (Vec<Planned>, usize) {
    let sign = if c.compact_status_icons { COMPACT_SIGN_W } else { SIGN_W } * k;
    let (chevron_w, tray_w) = if c.compact_status_icons { (COMPACT_CHEVRON_W, COMPACT_TRAY_W) } else { (CHEVRON_W, ISLAND_TRAY_W) };
    let net_len = match (c.net, c.net_speed) {
        (_, false) => sign,
        (true, true) => sign + SPEED_LEN * k,
        (false, true) => SPEED_ALONE_LEN * k,
    };
    let mut out: Vec<Planned> = Vec::new();
    let mut apps = 0;
    let add = |out: &mut Vec<Planned>, apps: usize, kind: Kind, cells: Vec<(Cell, f32)>| {
        if cells.is_empty() {
            return;
        }
        // Not with those on the other side of the apps.
        let n = out.len();
        let same = if kind == Kind::Load { out.iter_mut().find(|g| g.kind == kind) } else { out.last_mut().filter(|last| last.kind == kind && n > apps) };
        match same {
            Some(last) => last.cells.extend(cells),
            None => out.push(Planned { kind, cells }),
        }
    };
    let one = |on: bool, cell: Cell, len: f32| if on { vec![(cell, len)] } else { Vec::new() };
    let pair = [Gauge::Cpu, Gauge::Memory];
    let share = c.load_together && pair.iter().all(|g| c.gauges[*g as usize] > 0.0);
    let mut weather = None;
    let mut live_signs: Vec<(usize, Cell, f32)> = Vec::new();
    for item in c.status_order {
        if let Some(g) = Gauge::of(item) {
            let len = c.gauges[g as usize];
            if g == Gauge::Weather {
                weather = (len > 0.0).then_some((out.len(), len));
                continue;
            }
            let kind = if share && pair.contains(&g) { Kind::Load } else { Kind::Gauge(g) };
            add(&mut out, apps, kind, one(len > 0.0, Cell::Gauge(g), len.max(thick)));
            continue;
        }
        let (kind, cells) = match item {
            StatusItem::Apps => {
                apps = out.len();
                continue;
            }
            StatusItem::Tray => {
                let icons = std::iter::repeat_n((Cell::Tray, tray_w * k), c.tray);
                (Kind::Tray, one(c.chevron, Cell::Chevron, chevron_w * k).into_iter().chain(icons).chain(one(c.tray_more, Cell::TrayMore, TRAY_MORE_W * k)).collect())
            }
            StatusItem::Camera => {
                if c.camera {
                    if out.len() > apps && out.last().is_some_and(|g| g.kind == Kind::Signs) {
                        add(&mut out, apps, Kind::Signs, vec![(Cell::Camera, sign)]);
                    } else {
                        live_signs.push((out.len(), Cell::Camera, sign));
                    }
                }
                continue;
            }
            StatusItem::Mic => {
                if c.mic {
                    if out.len() > apps && out.last().is_some_and(|g| g.kind == Kind::Signs) {
                        add(&mut out, apps, Kind::Signs, vec![(Cell::Mic, sign)]);
                    } else {
                        live_signs.push((out.len(), Cell::Mic, sign));
                    }
                }
                continue;
            }
            StatusItem::Language => (Kind::Signs, one(c.lang, Cell::Lang, if c.lang_len > 0.0 { c.lang_len } else { LANG_LEN * k })),
            StatusItem::Network => (Kind::Signs, one(c.net || c.net_speed, Cell::Net, net_len)),
            StatusItem::Sound => (Kind::Signs, one(c.sound, Cell::Sound, sign)),
            StatusItem::Quick => (Kind::Signs, one(c.quick, Cell::Quick, sign)),
            StatusItem::Battery => (Kind::Signs, one(c.battery, Cell::Battery, if c.battery_len > 0.0 { c.battery_len } else { BATTERY_LEN * k })),
            StatusItem::Clock => (Kind::Signs, one(c.clock, Cell::Clock, if c.clock_len > 0.0 { c.clock_len } else { CLOCK_LEN * k })),
            _ => continue,
        };
        add(&mut out, apps, kind, cells);
    }
    if !live_signs.is_empty() {
        let is_quick_island = |g: &Planned| {
            g.kind == Kind::Signs
                && g.cells.iter().any(|(cell, _)| matches!(cell, Cell::Net | Cell::Sound | Cell::Quick | Cell::Battery))
        };
        let target = out.iter().position(is_quick_island).or_else(|| out.iter().position(|g| g.kind == Kind::Signs));
        match target {
            Some(i) => {
                for (_, cell, len) in live_signs.into_iter().rev() {
                    out[i].cells.insert(0, (cell, len));
                }
            }
            None => {
                let at = live_signs[0].0;
                let cells = live_signs.into_iter().map(|(_, cell, len)| (cell, len)).collect();
                out.insert(at, Planned { kind: Kind::Signs, cells });
                apps += usize::from(at < apps);
            }
        }
    }
    if let Some((at, len)) = weather {
        let cell = (Cell::Gauge(Gauge::Weather), len);
        match out.iter_mut().find(|g| g.kind == Kind::Signs) {
            Some(signs) => signs.cells.insert(0, cell),
            None => {
                out.insert(at, Planned { kind: Kind::Signs, cells: vec![cell] });
                apps += usize::from(at < apps);
            }
        }
    }
    add(&mut out, apps, Kind::Desktop, one(c.desktop, Cell::Desktop, thick));
    (out, apps)
}

/// Start, Search, `shown` apps (and "more" for the rest) and the bin.
fn the_apps(c: &Contents, slot: f32, shown: usize) -> Planned {
    let mut cells = Vec::new();
    let mut add = |on: bool, cell: Cell, len: f32| {
        if on {
            cells.push((cell, len));
        }
    };
    add(!c.no_start, Cell::Start, slot);
    add(c.search, Cell::Search, slot);
    for _ in 0..shown {
        add(true, Cell::Task, slot);
    }
    add(shown < c.tasks, Cell::More, slot);
    // With nothing before it there is nothing to divide.
    add(c.bin && (!c.no_start || c.search || c.tasks > 0), Cell::BinDivider, DIVIDER);
    add(c.bin, Cell::Bin, slot);
    Planned { kind: Kind::Apps, cells }
}

/// Lays out a dock of islands `thick` DIPs thick, at most `max_len` long, with
/// buttons `slot` long; the rest grows by `k`. When room is short the gauges go
/// first, those furthest from the apps before the others, until a few apps
/// fit; then apps go under "more".
pub fn layout_islands(thick: f32, max_len: f32, contents: Contents, slot: f32, k: f32) -> (DockParts, Vec<Group>) {
    let mut c = contents;
    let (mut beside, apps_at, shown) = loop {
        let (beside, apps_at) = beside_the_apps(thick, &c, k);
        let room = max_len - beside.iter().map(|g| ISLAND_GAP + g.len(thick)).sum::<f32>();
        let fits = |shown: usize| the_apps(&c, slot, shown).len(thick) <= room;
        let shown = if fits(c.tasks) { c.tasks } else { (0..c.tasks).rev().find(|n| fits(*n)).unwrap_or(0) };
        let far = |i: usize| if i < apps_at { apps_at - i } else { i - apps_at + 1 };
        let last = beside.iter().enumerate().filter_map(|(i, g)| Some((far(i), g.last_gauge()?))).max_by_key(|(far, _)| *far);
        match last {
            Some((_, g)) if !fits(shown) || shown < c.tasks.min(APPS_FIRST) => c.gauges[g as usize] = 0.0,
            _ => break (beside, apps_at, shown),
        }
    };
    let mut parts = DockParts::default();
    let mut groups: Vec<Group> = Vec::new();
    let mut at = 0.0;
    beside.insert(apps_at, the_apps(&c, slot, shown));
    for g in beside.into_iter().filter(|g| !g.cells.is_empty()) {
        if !groups.is_empty() {
            at += ISLAND_GAP;
        }
        let len = g.len(thick);
        let mut x = at + (len - g.filled()) / 2.0;
        for (cell, w) in &g.cells {
            parts.put(*cell, RectF { x, y: 0.0, w: *w, h: thick });
            x += w;
        }
        let nth = groups.iter().filter(|o| o.kind == g.kind).count() as u8;
        groups.push(Group { kind: g.kind, nth, rect: RectF { x: at, y: 0.0, w: len, h: thick } });
        at += len;
    }
    parts.len = at;
    (parts, groups)
}

/// Who takes more room than it has in a row of islands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who {
    /// This one turns into a panel.
    Island(Kind, u8),
    /// A panel that is no island of its own: its place is right before the apps.
    Guest,
}

/// A row in which something has made itself wider.
#[derive(Clone, PartialEq, Debug)]
pub struct Room {
    /// Where that begins, and how wide it is.
    pub x: f32,
    pub w: f32,
    /// How far each island goes for it, in the order of the row; `None`: there is
    /// no room left for it. The one that turns into the panel stays.
    pub moves: Vec<Option<f32>>,
}

/// `who` takes `w` in a row on a screen `span` long, and the others make room.
/// `hold` says which point of it stays where it was: 0 is its start, 1 its end.
/// Neither it nor what it pushes comes nearer than `margin` to the ends. From
/// Smooth (`grow` in its core/src/layout.rs), but for the guest.
pub fn make_room(groups: &[Group], who: Who, w: f32, hold: f32, span: f32, margin: f32) -> Option<Room> {
    let within = |x: f32, w: f32| x.round().clamp(margin, (span - margin - w).max(margin));
    let rect = groups[place_in(groups, who)?].rect;
    let x = match who {
        Who::Island(..) => within(rect.x + (rect.w - w) * hold, w),
        // The apps stay where they are if they can, and on the screen in any case.
        Who::Guest => within(rect.x - ISLAND_GAP - w, w + ISLAND_GAP + rect.w),
    };
    make_way(groups, who, (x, w), span, margin)
}

/// Where in the row `who` is, or for the guest the island it stands before.
fn place_in(groups: &[Group], who: Who) -> Option<usize> {
    groups.iter().position(|g| match who {
        Who::Island(kind, nth) => (g.kind, g.nth) == (kind, nth),
        Who::Guest => g.kind == Kind::Apps,
    })
}

/// The same around one that has its place (`x`, `w`) and keeps it, whatever the
/// row is now.
pub fn make_way(groups: &[Group], who: Who, (x, w): (f32, f32), span: f32, margin: f32) -> Option<Room> {
    let gap = ISLAND_GAP;
    // Those before it and those behind it.
    let before = place_in(groups, who)?;
    let after = if who == Who::Guest { before } else { before + 1 };
    let mut moves = vec![None; groups.len()];
    if before != after {
        moves[before] = Some(0.0);
    }
    let mut left = x;
    for i in (0..before).rev() {
        left -= gap + groups[i].rect.w;
        if left < margin {
            break;
        }
        moves[i] = Some(left - groups[i].rect.x);
    }
    let mut right = x + w + gap;
    for i in after..groups.len() {
        if right + groups[i].rect.w > span - margin {
            break;
        }
        moves[i] = Some(right - groups[i].rect.x);
        right += groups[i].rect.w + gap;
    }
    Some(Room { x, w, moves })
}

/// Where the round button for the desktop goes instead of the end of the row: the
/// corner of the screen, where Windows has its own. `None`: the row, which ends
/// at `end`, leaves no room for one `w` wide there.
pub fn corner(end: f32, w: f32, span: f32, margin: f32) -> Option<f32> {
    let x = span - margin - w;
    (end + ISLAND_GAP <= x).then_some(x)
}

/// The same islands along a whole edge `span` long: the apps in its middle and
/// the rest at its far end, as Windows' taskbar has them. What stands before the
/// apps begins at the near one.
pub fn spread(parts: &DockParts, groups: &[Group], span: f32) -> (DockParts, Vec<Group>) {
    let room = span - parts.len;
    if room <= 0.0 {
        return (parts.clone(), groups.to_vec());
    }
    let apps = groups.iter().position(|g| g.kind == Kind::Apps);
    let shift = |i: usize| match apps {
        Some(a) if i < a => 0.0,
        Some(a) if i == a => ((span - groups[a].rect.w) / 2.0 - groups[a].rect.x).clamp(0.0, room),
        _ => room,
    };
    let on = |r: RectF| groups.iter().position(|g| (g.rect.x..g.rect.x + g.rect.w).contains(&(r.x + r.w / 2.0)));
    let moved = |r: RectF| RectF { x: r.x + on(r).map_or(0.0, shift), ..r };
    let out = groups.iter().enumerate().map(|(i, g)| Group { rect: RectF { x: g.rect.x + shift(i), ..g.rect }, ..*g }).collect();
    (parts.mapped(span, moved, moved, moved), out)
}

impl DockParts {
    /// The same parts with every cell moved by (`dx`, `dy`): from the dock's
    /// corner to its place in a larger window.
    pub fn moved(&self, dx: f32, dy: f32) -> DockParts {
        let m = |r: RectF| RectF { x: r.x + dx, y: r.y + dy, ..r };
        self.mapped(self.len, m, m, m)
    }

    /// The same parts elsewhere: Start and the apps, the bin with its line, and
    /// what stands beside them.
    fn mapped(&self, len: f32, apps: impl Fn(RectF) -> RectF, bin: impl Fn(RectF) -> RectF, rest: impl Fn(RectF) -> RectF) -> DockParts {
        DockParts {
            len,
            start: apps(self.start),
            search: self.search.map(&apps),
            tasks: self.tasks.iter().copied().map(&apps).collect(),
            more: self.more.map(&apps),
            bin_divider: self.bin_divider.map(&bin),
            bin: self.bin.map(&bin),
            divider: rest(self.divider),
            chevron: self.chevron.map(&rest),
            tray: self.tray.iter().copied().map(&rest).collect(),
            tray_more: self.tray_more.map(&rest),
            mic: self.mic.map(&rest),
            lang: self.lang.map(&rest),
            net: self.net.map(&rest),
            sound: self.sound.map(&rest),
            quick: self.quick.map(&rest),
            battery: self.battery.map(&rest),
            clock: self.clock.map(&rest),
            desktop: self.desktop.map(&rest),
            gauges: self.gauges.iter().map(|(g, r)| (*g, rest(*r))).collect(),
            camera: self.camera.map(&rest),
        }
    }

    fn put(&mut self, cell: Cell, r: RectF) {
        match cell {
            Cell::Start => self.start = r,
            Cell::Search => self.search = Some(r),
            Cell::Task => self.tasks.push(r),
            Cell::More => self.more = Some(r),
            Cell::BinDivider => self.bin_divider = Some(r),
            Cell::Bin => self.bin = Some(r),
            Cell::Chevron => self.chevron = Some(r),
            Cell::Tray => self.tray.push(r),
            Cell::TrayMore => self.tray_more = Some(r),
            Cell::Mic => self.mic = Some(r),
            Cell::Camera => self.camera = Some(r),
            Cell::Lang => self.lang = Some(r),
            Cell::Net => self.net = Some(r),
            Cell::Sound => self.sound = Some(r),
            Cell::Quick => self.quick = Some(r),
            Cell::Battery => self.battery = Some(r),
            Cell::Clock => self.clock = Some(r),
            Cell::Desktop => self.desktop = Some(r),
            Cell::Gauge(g) => self.gauges.push((g, r)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskbar::bar::{BarHit, hit_at, hits_of};

    /// Just the battery and the clock.
    const ENDS: Contents = Contents { battery: true, clock: true, ..Contents::EMPTY };

    fn all_status_items() -> Contents {
        Contents {
            tray: 2, chevron: true, mic: true, lang: true, net: true, net_speed: true,
            sound: true, quick: true, battery: true, clock: true, desktop: true, ..Contents::default()
        }
    }

    #[test]
    fn the_default_order_keeps_every_status_item_in_its_old_place() {
        let all = all_status_items();
        for vertical in [false, true] {
            let p = layout_dock(48.0, 900.0, vertical, all, BUTTON_W);
            let empty = Contents { status_order: crate::config::resolved_status_order(&[]), ..all };
            assert_eq!(layout_dock(48.0, 900.0, vertical, empty, BUTTON_W), p);
            let cells = [
                p.start, p.divider, p.chevron.unwrap(), p.tray[0], p.tray[1], p.mic.unwrap(),
                p.lang.unwrap(), p.net.unwrap(), p.sound.unwrap(), p.quick.unwrap(),
                p.battery.unwrap(), p.clock.unwrap(), p.desktop.unwrap(),
            ];
            if vertical {
                assert_eq!(cells.map(|r| r.y), [6.0, 42.0, 55.0, 81.0, 111.0, 141.0, 171.0, 207.0, 271.0, 301.0, 331.0, 371.0, 411.0]);
                assert_eq!(p.len, 439.0);
            } else {
                assert_eq!(cells.map(|r| r.x), [6.0, 42.0, 55.0, 81.0, 111.0, 141.0, 171.0, 219.0, 295.0, 325.0, 355.0, 417.0, 491.0]);
                assert_eq!(p.len, 519.0);
            }
        }
    }

    /// Smooth's usual row in the middle of a screen `span` long: apps, processor
    /// with memory, signs, plans.
    fn row(apps: f32, span: f32) -> Vec<Group> {
        let all = [(Kind::Apps, apps), (Kind::Load, 262.0), (Kind::Signs, 236.0), (Kind::Gauge(Gauge::Limits), 40.0)];
        let mut x = ((span - all.iter().map(|g| g.1 + ISLAND_GAP).sum::<f32>() + ISLAND_GAP) / 2.0).round();
        all.into_iter()
            .map(|(kind, w)| {
                let g = Group { kind, nth: 0, rect: RectF { x, y: 10.0, w, h: 40.0 } };
                x += w + ISLAND_GAP;
                g
            })
            .collect()
    }

    /// Where everything stands once there is room, each as (x, w).
    fn stands(groups: &[Group], r: &Room, who: Who) -> Vec<(f32, f32)> {
        let turned = |g: &Group| who == Who::Island(g.kind, g.nth);
        let mut v: Vec<(f32, f32)> = groups.iter().zip(&r.moves).filter(|(g, _)| !turned(g)).filter_map(|(g, m)| Some((g.rect.x + (*m)?, g.rect.w))).collect();
        v.push((r.x, r.w));
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }

    #[test]
    fn neighbours_make_room_for_a_panel_that_grows_out_of_the_signs() {
        let signs = Who::Island(Kind::Signs, 0);
        for span in [1280.0, 1536.0, 1920.0, 2560.0] {
            let g = row(346.0, span);
            for w in [384.0, 456.0] {
                let r = make_room(&g, signs, w, 0.0, span, 8.0).unwrap();
                let v = stands(&g, &r, signs);
                assert!(v.windows(2).all(|p| (p[1].0 - p[0].0 - p[0].1 - ISLAND_GAP).abs() < 0.51), "{span} {v:?}");
                assert!(v[0].0 >= 8.0 && v.last().is_some_and(|l| l.0 + l.1 <= span - 8.0), "{span} {v:?}");
                // With room to its right it stays on its left side, and so does what is there.
                if g[2].rect.x + w + 56.0 <= span {
                    assert_eq!((r.x, r.moves[0], r.moves[1]), (g[2].rect.x, Some(0.0), Some(0.0)), "{span}");
                    assert_eq!(r.moves[3], Some(w - 236.0));
                }
            }
        }
    }

    #[test]
    fn who_no_longer_fits_beside_a_panel_is_left_out() {
        // A narrow screen: the plans go over the end of the row, and the apps stay.
        let g = row(346.0, 960.0);
        let r = make_room(&g, Who::Island(Kind::Signs, 0), 384.0, 0.0, 960.0, 8.0).unwrap();
        assert_eq!((r.x, r.moves[3]), (568.0, None));
        assert_eq!((r.moves[1], r.moves[0]), (Some(568.0 - 270.0 - g[1].rect.x), None), "and those before it from the far end");
        assert_eq!(make_room(&g, Who::Island(Kind::Tray, 0), 384.0, 0.0, 960.0, 8.0), None, "nobody is there");
        // Once it is there, it keeps its place whatever comes and goes beside it.
        let less = row(262.0, 960.0);
        assert_eq!(make_way(&less, Who::Island(Kind::Signs, 0), (r.x, r.w), 960.0, 8.0).map(|n| n.x), Some(568.0));
        // What is as wide as the screen stands there alone.
        let r = make_room(&g, Who::Island(Kind::Signs, 0), 2000.0, 0.0, 960.0, 8.0).unwrap();
        assert_eq!((r.x, r.moves), (8.0, vec![None, None, Some(0.0), None]));
    }

    #[test]
    fn a_guest_stands_before_the_apps_which_stay_if_they_can() {
        for (span, stay) in [(1280.0, false), (1536.0, false), (2560.0, true)] {
            let g = row(346.0, span);
            let r = make_room(&g, Who::Guest, 620.0, 1.0, span, 8.0).unwrap();
            let v = stands(&g, &r, Who::Guest);
            assert!(v.windows(2).all(|p| (p[1].0 - p[0].0 - p[0].1 - ISLAND_GAP).abs() < 0.51), "{span} {v:?}");
            assert!(v[0].0 >= 8.0 && v.last().is_some_and(|l| l.0 + l.1 <= span - 8.0), "{span} {v:?}");
            assert_eq!(v[0], (r.x, 620.0), "{span}: it comes first");
            assert_eq!(r.moves[0].map(|m| m.abs() < 0.51), Some(stay), "{span}: {r:?}");
        }
        // No room for both: whoever asks sees that the apps would have to go.
        let g = row(346.0, 960.0);
        assert_eq!(make_room(&g, Who::Guest, 620.0, 1.0, 960.0, 8.0).unwrap().moves[0], None);
    }

    #[test]
    fn the_recycle_bin_stands_between_two_lines_after_the_apps_and_never_makes_way_for_them() {
        for vertical in [false, true] {
            let at = |r: RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
            let with = |tasks, max| layout_dock(48.0, max, vertical, Contents { tasks, bin: true, clock: true, ..Contents::default() }, BUTTON_W);
            let p = with(3, 2000.0);
            let (last, line, bin, divider) = (at(p.tasks[2]), at(p.bin_divider.unwrap()), at(p.bin.unwrap()), at(p.divider));
            assert_eq!(line, (last.0 + last.1, DIVIDER));
            assert_eq!(bin, (line.0 + line.1, BUTTON_W));
            assert_eq!(divider, (bin.0 + bin.1, DIVIDER));
            let alone = layout_dock(48.0, 2000.0, vertical, Contents { tasks: 3, bin: true, ..Contents::default() }, BUTTON_W);
            assert_eq!(at(alone.divider).1, DIVIDER, "with nothing after it too");
            let without = layout_dock(48.0, 2000.0, vertical, Contents { tasks: 3, clock: true, ..Contents::default() }, BUTTON_W);
            assert_eq!((p.len, without.bin, without.bin_divider), (without.len + DIVIDER + BUTTON_W, None, None));
            // Too many apps: "more", then the bin, still within the screen.
            let full = with(30, 500.0);
            let (more, line) = (at(full.more.unwrap()), at(full.bin_divider.unwrap()));
            assert_eq!(line.0, more.0 + more.1);
            assert!(full.len <= 500.0 && !full.tasks.is_empty());
        }
    }

    #[test]
    fn on_a_full_width_dock_the_recycle_bin_keeps_both_its_lines() {
        for vertical in [false, true] {
            let at = |r: RectF| if vertical { r.y } else { r.x };
            let fit = layout_dock(48.0, 2000.0, vertical, Contents { tasks: 3, bin: true, clock: true, ..Contents::default() }, BUTTON_W);
            let full = stretch(&fit, 1500.0, vertical, false);
            let bin = at(full.bin.unwrap());
            assert_eq!((at(full.bin_divider.unwrap()), at(full.divider)), (bin - DIVIDER, bin + BUTTON_W));
            let (start, end) = (at(full.start), at(full.tasks[2]) + BUTTON_W);
            assert!((start + end - 1500.0).abs() < 0.01, "the apps alone are centred: {start} {end}");
        }
    }

    #[test]
    fn status_items_grow_with_the_icon_size() {
        for vertical in [false, true] {
            let normal = layout_dock(48.0, 2000.0, vertical, all_status_items(), BUTTON_W);
            let bigger = layout_dock(48.0, 2000.0, vertical, all_status_items(), BUTTON_W * 1.5);
            let lengths = |p: &DockParts| {
                let len = |r: RectF| if vertical { r.h } else { r.w };
                [
                    len(p.chevron.unwrap()), len(p.tray[0]), len(p.mic.unwrap()),
                    len(p.lang.unwrap()), len(p.net.unwrap()), len(p.sound.unwrap()),
                    len(p.quick.unwrap()), len(p.battery.unwrap()), len(p.clock.unwrap()),
                ]
            };
            assert_eq!(lengths(&bigger), lengths(&normal).map(|l| l * 1.5), "vertical={vertical}");
            let len = |r: RectF| if vertical { r.h } else { r.w };
            assert_eq!(len(bigger.desktop.unwrap()), len(normal.desktop.unwrap()));
        }
    }
    #[test]
    fn compact_status_slots_shrink_without_changing_other_buttons() {
        for vertical in [false, true] {
            for percent in (100..=150).step_by(10) {
                let k = percent as f32 / 100.0;
                let contents = Contents { tasks: 3, search: true, bin: true, ..all_status_items() };
                for net_speed in [false, true] {
                    let contents = Contents { net_speed, ..contents };
                    let normal = layout_dock(72.0, 2000.0, vertical, contents, BUTTON_W * k);
                    let compact = layout_dock(72.0, 2000.0, vertical, Contents { compact_status_icons: true, ..contents }, BUTTON_W * k);
                    let len = |r: RectF| if vertical { r.h } else { r.w };
                    assert_eq!((normal.start, normal.search, &normal.tasks, normal.bin, normal.divider),
                               (compact.start, compact.search, &compact.tasks, compact.bin, compact.divider));
                    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} != {b}");
                    for r in compact.tray.iter().copied().chain([compact.mic.unwrap(), compact.sound.unwrap(), compact.quick.unwrap()]) {
                        near(len(r), COMPACT_TRAY_W * k);
                    }
                    near(len(compact.chevron.unwrap()), COMPACT_CHEVRON_W * k);
                    let speed = if net_speed { if vertical { SPEED_LEN_V } else { SPEED_LEN } } else { 0.0 };
                    near(len(compact.net.unwrap()), (COMPACT_TRAY_W + speed) * k);
                    near(len(compact.battery.unwrap()), (if vertical { COMPACT_BATTERY_LEN_V } else { COMPACT_BATTERY_LEN }) * k);
                    for (a, b) in [(normal.clock, compact.clock), (normal.lang, compact.lang), (normal.desktop, compact.desktop)] {
                        near(len(a.unwrap()), len(b.unwrap()));
                    }
                    near(normal.len - compact.len, 46.0 * k);
                }
            }
        }
    }

    #[test]
    fn compact_status_icons_leave_speed_without_an_icon_unchanged() {
        for vertical in [false, true] {
            let contents = Contents { net_speed: true, ..Contents::default() };
            for percent in (100..=150).step_by(10) {
                let button = BUTTON_W * percent as f32 / 100.0;
                let normal = layout_dock(72.0, 2000.0, vertical, contents, button);
                let compact = layout_dock(72.0, 2000.0, vertical, Contents { compact_status_icons: true, ..contents }, button);
                assert_eq!(normal, compact);
            }
        }
    }

    #[test]
    fn every_compact_status_slot_remains_clickable_on_both_axes() {
        use StatusItem::*;
        for vertical in [false, true] {
            for percent in (100..=150).step_by(10) {
                let contents = Contents {
                    status_order: crate::config::resolved_status_order(&[Clock, Quick, Battery, Sound, Tray, Network, Language, Mic]),
                    compact_status_icons: true, ..all_status_items()
                };
                let p = layout_dock(72.0, 2000.0, vertical, contents, BUTTON_W * percent as f32 / 100.0);
                for p in [p.clone(), stretch(&p, 2000.0, vertical, false)] {
                    let hits = hits_of(&p);
                    let cells = reordered_cells(&p);
                    for (r, hit) in cells {
                        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
                            // Corners just inside the slot, converted to physical pixels.
                            for x in [r.x + 1.0, r.x + r.w - 2.0] {
                                for y in [r.y + 1.0, r.y + r.h - 2.0] {
                                    assert_eq!(hit_at(&hits, (x * scale).round() / scale, (y * scale).round() / scale), Some(hit));
                                }
                            }
                        }
                    }
                    for pair in cells.windows(2) {
                        let (a, b) = (pair[0].0, pair[1].0);
                        let gap = if vertical { b.y - a.y - a.h } else { b.x - a.x - a.w };
                        assert!(gap.abs() < 0.01, "gap or overlap between status slots: {gap}");
                    }
                }
            }
        }
    }

    fn reordered_dock(vertical: bool) -> DockParts {
        use StatusItem::*;
        let status_order = crate::config::resolved_status_order(&[Clock, Quick, Battery, Sound, Tray, Network, Language, Mic]);
        layout_dock(48.0, 900.0, vertical, Contents { status_order, ..all_status_items() }, BUTTON_W)
    }

    fn reordered_cells(p: &DockParts) -> [(RectF, BarHit); 11] {
        [
            (p.clock.unwrap(), BarHit::Clock),
            (p.quick.unwrap(), BarHit::Quick),
            (p.battery.unwrap(), BarHit::Battery),
            (p.sound.unwrap(), BarHit::Sound),
            (p.chevron.unwrap(), BarHit::Chevron),
            (p.tray[0], BarHit::Tray(0)),
            (p.tray[1], BarHit::Tray(1)),
            (p.net.unwrap(), BarHit::Net),
            (p.lang.unwrap(), BarHit::Lang),
            (p.mic.unwrap(), BarHit::Mic),
            (p.desktop.unwrap(), BarHit::Desktop),
        ]
    }

    #[test]
    fn reordered_cells_fit_together_from_the_divider_to_the_desktop_strip() {
        for vertical in [false, true] {
            let p = reordered_dock(vertical);
            let lengths = if vertical {
                [40.0, 30.0, 40.0, 30.0, 26.0, 30.0, 30.0, 64.0, 36.0, 30.0, 22.0]
            } else {
                [74.0, 30.0, 62.0, 30.0, 26.0, 30.0, 30.0, 76.0, 48.0, 30.0, 22.0]
            };
            let mut at = if vertical { p.divider.y + p.divider.h } else { p.divider.x + p.divider.w };
            for ((r, hit), len) in reordered_cells(&p).into_iter().zip(lengths) {
                let expected = if vertical {
                    RectF { x: 0.0, y: at, w: 48.0, h: len }
                } else {
                    RectF { x: at, y: 0.0, w: len, h: 48.0 }
                };
                assert_eq!(r, expected, "{hit:?}");
                at += len;
            }
            assert_eq!(p.len, at + DOCK_PAD);
            assert_eq!(p.len, if vertical { 439.0 } else { 519.0 });
        }
    }

    #[test]
    fn stretching_moves_every_reordered_cell_with_the_divider() {
        for vertical in [false, true] {
            let fit = reordered_dock(vertical);
            let full = stretch(&fit, fit.len + 100.0, vertical, false);
            let shifted = if vertical { fit.moved(0.0, 100.0) } else { fit.moved(100.0, 0.0) };
            assert_eq!(full.len, fit.len + 100.0);
            assert_eq!(full.divider, shifted.divider);
            assert_eq!(reordered_cells(&full), reordered_cells(&shifted));
        }
    }

    #[test]
    fn clicks_follow_each_reordered_status_item_on_either_axis() {
        for vertical in [false, true] {
            let p = reordered_dock(vertical);
            let hits = hits_of(&p);
            for (r, hit) in reordered_cells(&p) {
                assert_eq!(hit_at(&hits, r.x, r.y), Some(hit));
                assert_eq!(hit_at(&hits, r.x + r.w / 2.0, r.y + r.h / 2.0), Some(hit));
            }
            let end = p.len - 0.5;
            let (x, y) = if vertical { (24.0, end) } else { (end, 24.0) };
            assert_eq!(hit_at(&hits, x, y), Some(BarHit::Desktop));
        }
    }

    #[test]
    fn the_show_desktop_strip_ends_the_dock() {
        let all = Contents { tasks: 3, tray: 1, chevron: true, mic: true, ..ENDS };
        let without = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let with = layout_dock(48.0, 1536.0, false, Contents { desktop: true, ..all }, BUTTON_W);
        let d = with.desktop.expect("the strip");
        assert_eq!(with.len, without.len + DESKTOP_W);
        assert_eq!((d.x, d.w, d.h), (with.len - DOCK_PAD - DESKTOP_W, DESKTOP_W, 48.0));
        assert_eq!(without.desktop, None);
        // On its own it still has a divider before it.
        let alone = layout_dock(48.0, 1536.0, false, Contents { desktop: true, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
        // Down a side dock it ends the column.
        let v = layout_dock(48.0, 900.0, true, Contents { desktop: true, ..all }, BUTTON_W).desktop.unwrap();
        assert_eq!((v.w, v.h), (48.0, DESKTOP_W));
    }

    #[test]
    fn the_keyboard_language_sits_between_the_microphone_and_the_battery() {
        let all = Contents { tasks: 3, tray: 1, chevron: true, mic: true, ..ENDS };
        let without = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let with = layout_dock(48.0, 1536.0, false, Contents { lang: true, ..all }, BUTTON_W);
        let l = with.lang.expect("the language");
        assert_eq!(with.len, without.len + LANG_LEN);
        assert_eq!((l.x, l.w), (219.0 + TRAY_W, LANG_LEN));
        assert_eq!(with.battery.map(|b| b.x), without.battery.map(|b| b.x + LANG_LEN));
        assert_eq!(without.lang, None);
        assert_eq!(with.moved(10.0, 0.0).lang.map(|m| m.x), Some(l.x + 10.0));
        let v = layout_dock(48.0, 900.0, true, Contents { lang: true, ..all }, BUTTON_W).lang.unwrap();
        assert_eq!((v.w, v.h), (48.0, LANG_LEN_V));
    }

    #[test]
    fn a_full_width_dock_keeps_its_apps_centred_and_the_rest_at_the_end() {
        let all = Contents { tasks: 3, tray: 1, chevron: true, mic: true, lang: true, desktop: true, ..ENDS };
        let fit = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let full = stretch(&fit, 1536.0, false, true);
        assert_eq!(full.len, 1536.0);
        // Start and the apps, centred on the dock.
        let (head_start, head_end) = (full.start.x, full.tasks[2].x + full.tasks[2].w);
        assert!(((head_start + head_end) / 2.0 - 768.0).abs() < 0.01);
        assert_eq!(full.tasks[0].x - full.start.x, fit.tasks[0].x - fit.start.x);
        // The tray and the rest, at the end, as they were laid out.
        let end = full.desktop.unwrap();
        assert_eq!(end.x + end.w, 1536.0 - DOCK_PAD);
        assert_eq!(full.clock.unwrap().x - full.divider.x, fit.clock.unwrap().x - fit.divider.x);
        // Down a side, the same along its length, with Start at the top.
        let fit_v = layout_dock(48.0, 900.0, true, all, BUTTON_W);
        let v = stretch(&fit_v, 900.0, true, true);
        assert_eq!(v.desktop.map(|d| d.y + d.h), Some(900.0 - DOCK_PAD));
        assert_eq!(v.start.x, 0.0);
        assert_eq!(v.start.y, DOCK_PAD);
        assert_eq!(v.tasks[2].y, fit_v.tasks[2].y);
        // Centred instead, when asked: the same block, moved to the middle.
        let c = stretch(&fit_v, 900.0, true, false);
        assert!(c.start.y > DOCK_PAD);
        assert_eq!(c.desktop.map(|d| d.y + d.h), Some(900.0 - DOCK_PAD));
    }

    #[test]
    fn centred_down_a_side_the_block_stays_in_the_middle_as_apps_are_added() {
        for tasks in 1..=12 {
            let fit = layout_dock(48.0, 900.0, true, Contents { tasks, ..ENDS }, BUTTON_W);
            let full = stretch(&fit, 900.0, true, false);
            let last = full.more.or(full.tasks.last().copied()).unwrap();
            let centre = (full.start.y + last.y + last.h) / 2.0;
            assert!((centre - 450.0).abs() < 0.01, "{tasks} apps: centre at {centre}");
        }
    }

    #[test]
    fn a_dock_with_no_room_to_stretch_stays_as_it_is() {
        let fit = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 30, ..ENDS }, BUTTON_W);
        assert_eq!(stretch(&fit, fit.len, false, true), fit);
        assert_eq!(stretch(&fit, fit.len - 50.0, false, true), fit);
        // Apps too many to centre: they stop before the tray, never on it.
        let crowded = layout_dock(48.0, 400.0, false, Contents { search: false, tasks: 7, ..ENDS }, BUTTON_W);
        let full = stretch(&crowded, crowded.len + 10.0, false, true);
        let last = full.tasks.last().unwrap();
        assert!(last.x + last.w <= full.divider.x + 0.01);
    }

    #[test]
    fn the_network_and_quick_settings_buttons_sit_before_the_battery() {
        let p = layout_dock(48.0, 1536.0, false, Contents { net: true, sound: false, net_speed: false, quick: true, ..ENDS }, BUTTON_W);
        let (net, quick, battery) = (p.net.unwrap(), p.quick.unwrap(), p.battery.unwrap());
        assert_eq!((net.w, quick.w), (TRAY_W, TRAY_W));
        assert_eq!((net.x + net.w, quick.x + quick.w), (quick.x, battery.x));
        assert_eq!(p.len, layout_dock(48.0, 1536.0, false, ENDS, BUTTON_W).len + 2.0 * TRAY_W);
        let moved = stretch(&p, p.len + 100.0, false, true);
        assert_eq!(moved.net.map(|r| r.x), Some(net.x + 100.0));
    }

    #[test]
    fn the_network_widens_for_its_speed_only_when_that_is_on() {
        let off = layout_dock(48.0, 1536.0, false, Contents { net: true, ..ENDS }, BUTTON_W);
        let on = layout_dock(48.0, 1536.0, false, Contents { net: true, net_speed: true, ..ENDS }, BUTTON_W);
        assert_eq!(off.net.unwrap().w, TRAY_W);
        assert_eq!(on.net.unwrap().w, TRAY_W + SPEED_LEN);
        assert_eq!(on.len, off.len + SPEED_LEN);
        assert_eq!(on.net.map(|n| n.x + n.w), on.battery.map(|b| b.x));
        let v = layout_dock(48.0, 900.0, true, Contents { net: true, net_speed: true, ..ENDS }, BUTTON_W).net.unwrap();
        assert_eq!((v.w, v.h), (48.0, TRAY_W + SPEED_LEN_V), "down a side, the speed goes under the icon");
        // Without the network icon the speed shows alone.
        let alone = layout_dock(48.0, 1536.0, false, Contents { net_speed: true, ..ENDS }, BUTTON_W);
        assert_eq!(alone.net.unwrap().w, SPEED_ALONE_LEN);
        assert_eq!(alone.len, off.len - TRAY_W + SPEED_ALONE_LEN);
        let v = layout_dock(48.0, 900.0, true, Contents { net_speed: true, ..ENDS }, BUTTON_W).net.unwrap();
        assert_eq!(v.h, SPEED_LEN_V);
    }

    #[test]
    fn the_sound_button_sits_right_after_the_network() {
        let p = layout_dock(48.0, 1536.0, false, Contents { net: true, sound: true, quick: true, ..ENDS }, BUTTON_W);
        let (net, sound, quick) = (p.net.unwrap(), p.sound.unwrap(), p.quick.unwrap());
        assert_eq!(sound.w, TRAY_W);
        assert_eq!((net.x + net.w, sound.x + sound.w), (sound.x, quick.x), "Wi-Fi, sound, then the rest, as Windows has them (#37)");
        let without = layout_dock(48.0, 1536.0, false, Contents { net: true, sound: false, net_speed: false, quick: true, ..ENDS }, BUTTON_W);
        assert_eq!((without.sound, without.len), (None, p.len - TRAY_W));
        let alone = layout_dock(48.0, 1536.0, false, Contents { sound: true, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER, "it needs the divider before it");
        assert_eq!(stretch(&p, p.len + 100.0, false, true).sound.map(|r| r.x), Some(sound.x + 100.0));
        assert_eq!(p.moved(5.0, 0.0).sound.map(|r| r.x), Some(sound.x + 5.0));
    }

    #[test]
    fn dock_is_as_long_as_its_contents() {
        let all = Contents { tasks: 3, tray: 1, chevron: true, mic: true, ..ENDS };
        let p = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        assert_eq!(p.len, 391.0);
        assert_eq!((p.start.x, p.tasks[2].x, p.divider.x, p.clock.map(|c| c.x)), (6.0, 114.0, 150.0, Some(311.0)));
        // The microphone sits between the tray icons and the battery.
        assert_eq!(p.mic.map(|m| (m.x, m.w)), Some((219.0, TRAY_W)));
        // Without the clock it ends after the battery.
        let p = layout_dock(48.0, 1536.0, false, Contents { clock: false, ..all }, BUTTON_W);
        assert_eq!((p.len, p.clock), (317.0, None));
        let p = layout_dock(48.0, 1536.0, false, Contents { mic: false, ..all }, BUTTON_W);
        assert_eq!((p.len, p.mic), (361.0, None));
    }

    #[test]
    fn without_start_the_apps_begin_at_the_edge() {
        let with = layout_dock(48.0, 1536.0, false, Contents { tasks: 2, ..ENDS }, BUTTON_W);
        let without = layout_dock(48.0, 1536.0, false, Contents { tasks: 2, no_start: true, ..ENDS }, BUTTON_W);
        assert_eq!(without.start.w, 0.0, "no room for it (#40)");
        assert_eq!(without.tasks[0].x, DOCK_PAD);
        assert_eq!(without.len, with.len - BUTTON_W);
    }

    #[test]
    fn search_comes_right_after_start_and_the_apps_make_room() {
        let p = layout_dock(48.0, 1536.0, false, Contents { search: true, tasks: 2, ..ENDS }, BUTTON_W);
        let without = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 2, ..ENDS }, BUTTON_W);
        assert_eq!((p.search.map(|s| s.x), p.tasks[0].x, p.len), (Some(42.0), 78.0, without.len + BUTTON_W));
        assert_eq!(p.moved(10.0, 0.0).search.map(|s| s.x), Some(52.0));
        // A full dock still ends at the side.
        let p = layout_dock(48.0, 600.0, false, Contents { search: true, tasks: 30, ..ENDS }, BUTTON_W);
        assert!(p.len <= 600.0 && p.more.is_some());
    }

    #[test]
    fn with_only_apps_there_is_no_divider() {
        let p = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 1, ..Contents::default() }, BUTTON_W);
        assert_eq!((p.divider.w, p.len), (0.0, 84.0));
    }

    #[test]
    fn crowded_dock_stops_at_the_side_and_shows_more() {
        let p = layout_dock(48.0, 600.0, false, Contents { search: false, tasks: 30, ..ENDS }, BUTTON_W);
        assert!(p.len <= 600.0 && p.more.is_some() && p.tasks.len() < 30);
    }

    #[test]
    fn vertical_dock_runs_top_to_bottom() {
        let p = layout_dock(48.0, 864.0, true, Contents { search: false, tasks: 2, ..ENDS }, BUTTON_W);
        assert_eq!(p.start, RectF { x: 0.0, y: 6.0, w: 48.0, h: 36.0 });
        assert_eq!((p.battery.map(|b| b.h), p.clock.map(|c| c.h), p.len), (Some(40.0), Some(40.0), 213.0));
    }

    #[test]
    fn no_battery_means_no_battery_cell() {
        assert!(layout_dock(48.0, 1536.0, false, Contents::default(), BUTTON_W).battery.is_none());
    }

    #[test]
    fn moved_parts_keep_their_sizes() {
        let p = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 1, ..ENDS }, BUTTON_W);
        let m = p.moved(10.0, 2.0);
        assert_eq!(m.start, RectF { x: 16.0, y: 2.0, w: 36.0, h: 48.0 });
        assert_eq!((m.tasks[0].x, m.len), (52.0, p.len));
        assert_eq!((m.battery.map(|b| b.x), m.clock.map(|c| c.x)), (p.battery.map(|b| b.x + 10.0), p.clock.map(|c| c.x + 10.0)));
    }

    #[test]
    fn zero_tasks_still_place_the_start_button() {
        assert_eq!(layout_dock(48.0, 1536.0, false, ENDS, BUTTON_W).start.w, 36.0);
    }

    /// Processor, memory and AI plans, as long as they usually are.
    const MEASURED: [f32; GAUGES] = [134.0, 132.0, 0.0, 0.0, 40.0, 0.0, 0.0, 0.0, 0.0];
    const THICK: f32 = 40.0;
    const SLOT: f32 = 42.0;

    fn as_in_smooth() -> Contents {
        Contents { tasks: 4, net: true, sound: true, gauges: MEASURED, battery_len: 70.0, clock_len: 120.0, ..ENDS }
    }

    fn islands(max: f32, c: Contents) -> (DockParts, Vec<Group>) {
        layout_islands(THICK, max, c, SLOT, 1.0)
    }

    #[test]
    fn the_islands_stand_as_in_smooth_with_the_same_gap_between_them() {
        let (p, g) = islands(1500.0, as_in_smooth());
        assert_eq!(g.iter().map(|g| g.kind).collect::<Vec<_>>(), [Kind::Apps, Kind::Gauge(Gauge::Cpu), Kind::Gauge(Gauge::Memory), Kind::Signs, Kind::Gauge(Gauge::Limits)]);
        for pair in g.windows(2) {
            assert_eq!(pair[1].rect.x - pair[0].rect.x - pair[0].rect.w, ISLAND_GAP);
        }
        assert_eq!((g[0].rect.x, p.len), (0.0, g[4].rect.x + g[4].rect.w));
        assert_eq!(g[4].rect.w, THICK, "the rings alone are on a round one");
        assert_eq!(g[0].rect.w, 2.0 * APPS_PAD + 5.0 * SLOT, "Start and four apps");
        assert_eq!(p.divider.w, 0.0, "no lines: the gaps divide");
    }

    #[test]
    fn every_cell_lies_on_exactly_one_island() {
        let c = Contents { search: true, bin: true, gauges: [134.0, 132.0, 120.0, 70.0, 40.0, 90.0, 170.0, 160.0, 84.0], tray_more: true, camera: true, tasks: 4, ..all_status_items() };
        for k in [0.9, 1.0, 1.25] {
            let (p, groups) = layout_islands(THICK, 3000.0, c, SLOT * k, k);
            let hits = hits_of(&p);
            assert_eq!(hits.len(), 2 + 4 + 1 + 1 + 3 + 8 + 1 + GAUGES, "each has its button");
            for (r, hit) in hits.iter().filter(|(_, h)| *h != BarHit::Desktop) {
                let on = groups.iter().filter(|g| r.x >= g.rect.x - 0.01 && r.x + r.w <= g.rect.x + g.rect.w + 0.01).count();
                assert_eq!(on, 1, "{hit:?} {r:?}");
            }
            for g in &groups {
                assert!(g.rect.w >= THICK, "{g:?}: never less than round");
            }
        }
    }

    #[test]
    fn one_part_alone_stands_in_the_middle_of_a_round_island() {
        let (p, g) = islands(900.0, Contents { chevron: true, ..Contents::default() });
        let (island, arrow) = (g[1].rect, p.chevron.unwrap());
        assert_eq!((g[1].kind, island.w), (Kind::Tray, THICK));
        assert!((arrow.x + arrow.w / 2.0 - island.x - island.w / 2.0).abs() < 0.01);
        let (p, g) = islands(900.0, Contents { desktop: true, ..Contents::default() });
        assert_eq!((g[1].kind, g[1].rect), (Kind::Desktop, p.desktop.unwrap()));
    }

    #[test]
    fn processor_and_memory_can_share_an_island_wherever_they_stand() {
        let kinds = |g: &[Group]| g.iter().map(|g| g.kind).collect::<Vec<_>>();
        let limits = Kind::Gauge(Gauge::Limits);
        let (p, g) = islands(1500.0, Contents { load_together: true, ..as_in_smooth() });
        assert_eq!(kinds(&g), [Kind::Apps, Kind::Load, Kind::Signs, limits]);
        let at = |of: Gauge| p.gauges.iter().find(|(g, _)| *g == of).unwrap().1;
        assert_eq!(at(Gauge::Cpu).x + at(Gauge::Cpu).w, at(Gauge::Memory).x, "side by side");
        assert_eq!((g[1].rect.x, g[1].rect.w), (at(Gauge::Cpu).x, at(Gauge::Cpu).w + at(Gauge::Memory).w));
        assert!(p.len < islands(1500.0, as_in_smooth()).0.len, "it takes less room");
        // Dragged apart, they stay together where the first of them is.
        let mut order = DEFAULT_STATUS_ORDER.to_vec();
        order.retain(|i| *i != StatusItem::Cpu);
        order.push(StatusItem::Cpu);
        let apart = Contents { load_together: true, status_order: order.try_into().unwrap(), ..as_in_smooth() };
        assert_eq!(kinds(&islands(1500.0, apart).1), [Kind::Apps, Kind::Load, Kind::Signs, limits]);
        // One of them alone is a gauge as ever.
        let mut gauges = MEASURED;
        gauges[Gauge::Memory as usize] = 0.0;
        assert_eq!(kinds(&islands(1500.0, Contents { load_together: true, gauges, ..as_in_smooth() }).1)[1], Kind::Gauge(Gauge::Cpu));
        // Short of room, one goes after the other.
        let (p, _) = islands(420.0, Contents { load_together: true, tasks: 9, ..as_in_smooth() });
        assert!(p.len <= 420.0 && p.clock.is_some());
    }

    #[test]
    fn short_of_room_the_gauges_go_first_from_the_far_end_and_apps_only_then() {
        let kinds = |max| {
            let (p, g) = islands(max, Contents { tasks: 9, ..as_in_smooth() });
            assert!(p.len <= max, "{} on {max}", p.len);
            (g.iter().filter(|g| matches!(g.kind, Kind::Gauge(_))).map(|g| g.kind).collect::<Vec<_>>(), p.tasks.len(), p.more.is_some())
        };
        let all = islands(3000.0, Contents { tasks: 9, ..as_in_smooth() }).0.len;
        let (cpu, memory, limits) = (Kind::Gauge(Gauge::Cpu), Kind::Gauge(Gauge::Memory), Kind::Gauge(Gauge::Limits));
        assert_eq!(kinds(all), (vec![cpu, memory, limits], 9, false));
        // A little less: some of nine apps go under "more", the gauges stay.
        assert_eq!(kinds(all - 10.0), (vec![cpu, memory, limits], 7, true));
        let four = all - 4.0 * SLOT;
        assert_eq!(kinds(four), (vec![cpu, memory, limits], 4, true));
        // Fewer than four: now the gauges make room.
        assert_eq!(kinds(four - 1.0).0, [cpu, memory]);
        assert_eq!(kinds(four - 60.0).0, [cpu]);
        assert_eq!(kinds(four - 300.0).0, []);
        // And in the end the apps too, but never the clock.
        let (p, _) = islands(400.0, Contents { tasks: 9, ..as_in_smooth() });
        assert!(p.clock.is_some() && p.tasks.len() < 4 && p.more.is_some() && p.len <= 400.0);
    }

    #[test]
    fn an_order_of_ones_own_can_part_the_signs() {
        use StatusItem::*;
        let status_order = crate::config::resolved_status_order(&[Limits, Clock, Memory, Battery, Network, Sound]);
        let (p, g) = islands(1500.0, Contents { status_order, ..as_in_smooth() });
        assert_eq!(
            g.iter().map(|g| (g.kind, g.nth)).collect::<Vec<_>>(),
            [(Kind::Apps, 0), (Kind::Gauge(Gauge::Limits), 0), (Kind::Signs, 0), (Kind::Gauge(Gauge::Memory), 0), (Kind::Signs, 1), (Kind::Gauge(Gauge::Cpu), 0)]
        );
        assert!(p.clock.unwrap().x < p.battery.unwrap().x);
    }

    #[test]
    fn the_weather_is_the_first_of_windows_signs_and_the_first_thing_to_go() {
        let mut gauges = MEASURED;
        gauges[Gauge::Weather as usize] = 58.0;
        let c = Contents { load_together: true, gauges, ..as_in_smooth() };
        let (p, g) = islands(1500.0, c);
        assert_eq!(g.iter().map(|g| g.kind).collect::<Vec<_>>(), [Kind::Apps, Kind::Load, Kind::Signs, Kind::Gauge(Gauge::Limits)]);
        let at = p.gauges.iter().find(|(g, _)| *g == Gauge::Weather).unwrap().1;
        assert_eq!((at.x, at.x + at.w), (g[2].rect.x + SIGNS_PAD, p.net.unwrap().x));
        // Before the processor's, which stands nearer to the apps.
        let less = islands(p.len - 300.0, Contents { tasks: 4, ..c }).0;
        assert!(less.gauges.iter().all(|(g, _)| *g != Gauge::Weather) && less.clock.is_some());
        // Without any sign it has the island to itself.
        let (_, g) = islands(1500.0, Contents { tasks: 1, gauges, ..Contents::default() });
        assert_eq!(g.iter().map(|g| g.kind).collect::<Vec<_>>(), [Kind::Apps, Kind::Gauge(Gauge::Cpu), Kind::Gauge(Gauge::Memory), Kind::Signs, Kind::Gauge(Gauge::Limits)]);
    }

    #[test]
    fn muted_mic_joins_the_signs_island_even_when_stranded_in_status_order() {
        use StatusItem::*;
        // Mic stranded right after Apps (e.g. after dragging another island while mic was hidden).
        let status_order = crate::config::resolved_status_order(&[Apps, Mic, Cpu, Memory, Tray, Network, Sound, Battery, Clock, Limits]);
        let (p, g) = islands(1500.0, Contents { load_together: true, mic: true, tray: 2, status_order, ..as_in_smooth() });
        assert_eq!(
            g.iter().map(|g| (g.kind, g.nth)).collect::<Vec<_>>(),
            [(Kind::Apps, 0), (Kind::Load, 0), (Kind::Tray, 0), (Kind::Signs, 0), (Kind::Gauge(Gauge::Limits), 0)],
            "mic must not spawn a separate Signs(0) island ahead of Load"
        );
        let mic = p.mic.expect("mic shown");
        let signs = g[3].rect;
        assert!(mic.x >= signs.x && mic.x + mic.w <= signs.x + signs.w && mic.x < p.net.unwrap().x);
    }

    #[test]
    fn the_apps_can_stand_anywhere_in_the_row() {
        use StatusItem::*;
        let order = |first: &[StatusItem]| Contents { status_order: crate::config::resolved_status_order(first), ..as_in_smooth() };
        let c = order(&[Cpu, Network, Apps, Sound, Battery, Clock]);
        let (p, g) = islands(1500.0, c);
        let kinds = |g: &[Group]| g.iter().map(|g| (g.kind, g.nth)).collect::<Vec<_>>();
        let of = |g: Gauge| Kind::Gauge(g);
        assert_eq!(kinds(&g), [(of(Gauge::Cpu), 0), (Kind::Signs, 0), (Kind::Apps, 0), (Kind::Signs, 1), (of(Gauge::Memory), 0), (of(Gauge::Limits), 0)], "no sign goes round them");
        assert!(p.start.x > p.net.unwrap().x && p.start.x < p.sound.unwrap().x && p.len == islands(1500.0, as_in_smooth()).0.len + ISLAND_GAP + 2.0 * SIGNS_PAD);
        // Short of room, what is furthest from them goes first.
        let (_, g) = islands(p.len - 1.0, Contents { status_order: crate::config::resolved_status_order(&[Limits, Memory, Cpu, Apps, Clock]), ..as_in_smooth() });
        assert!(!kinds(&g).contains(&(of(Gauge::Limits), 0)) || g.len() == 5, "{:?}", kinds(&g));
        // Along a whole edge they are in the middle, and each side has its end.
        let (fit, groups) = islands(1500.0, c);
        let (wide, g) = spread(&fit, &groups, 1500.0);
        assert!((g[2].rect.x + g[2].rect.w / 2.0 - 750.0).abs() < 0.01);
        assert_eq!((g[0].rect.x, g[5].rect.x + g[5].rect.w), (0.0, 1500.0));
        assert_eq!((wide.net, wide.clock.unwrap().x - fit.clock.unwrap().x), (fit.net, 1500.0 - fit.len));
    }

    #[test]
    fn the_button_for_the_desktop_goes_to_the_corner_when_there_is_room() {
        assert_eq!(corner(1200.0, 40.0, 1536.0, 8.0), Some(1488.0));
        assert_eq!((corner(1480.0, 40.0, 1536.0, 8.0), corner(1481.0, 40.0, 1536.0, 8.0)), (Some(1488.0), None));
    }

    #[test]
    fn along_the_whole_edge_the_apps_are_in_the_middle_with_their_bin() {
        let c = Contents { bin: true, ..as_in_smooth() };
        let (fit, groups) = islands(1500.0, c);
        let (p, g) = spread(&fit, &groups, 1500.0);
        assert_eq!((p.len, g.last().unwrap().rect.x + g.last().unwrap().rect.w), (1500.0, 1500.0));
        assert!((g[0].rect.x + g[0].rect.w / 2.0 - 750.0).abs() < 0.01);
        assert_eq!(p.bin.unwrap().x - p.start.x, fit.bin.unwrap().x - fit.start.x);
        assert_eq!(p.clock.unwrap().x - g[1].rect.x, fit.clock.unwrap().x - groups[1].rect.x);
        // No room to spread: as it was.
        assert_eq!(spread(&fit, &groups, fit.len), (fit.clone(), groups.clone()));
        // Too long for the middle: the apps stop before the rest.
        let (p, g) = spread(&fit, &groups, fit.len + 20.0);
        assert_eq!(g[1].rect.x - g[0].rect.x - g[0].rect.w, ISLAND_GAP);
        assert_eq!(p.start.x, fit.start.x + 20.0);
    }

    #[test]
    fn in_one_long_dock_gauges_stand_before_the_tray_and_the_plans_after_the_clock() {
        for vertical in [false, true] {
            let at = |r: RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
            let c = Contents { tasks: 2, tray: 1, gauges: [96.0, 58.0, 0.0, 0.0, 30.0, 0.0, 0.0, 0.0, 0.0], ..ENDS };
            let p = layout_dock(48.0, 1536.0, vertical, c, BUTTON_W);
            let without = layout_dock(48.0, 1536.0, vertical, Contents { gauges: [0.0; GAUGES], ..c }, BUTTON_W);
            assert_eq!(p.len, without.len + 96.0 + 58.0 + 30.0);
            assert_eq!(p.gauges.iter().map(|g| g.0).collect::<Vec<_>>(), [Gauge::Cpu, Gauge::Memory, Gauge::Limits]);
            let (cpu, memory, limits) = (at(p.gauges[0].1), at(p.gauges[1].1), at(p.gauges[2].1));
            assert_eq!((cpu.0 + cpu.1, memory.0 + memory.1), (memory.0, at(p.tray[0]).0));
            assert_eq!(limits.0, at(p.clock.unwrap()).0 + at(p.clock.unwrap()).1);
            // Short of room they go before apps do, the last one first.
            let crowded = |max| {
                let p = layout_dock(48.0, max, vertical, Contents { tasks: 9, ..c }, BUTTON_W);
                assert!(p.len <= max);
                (p.gauges.iter().map(|g| g.0).collect::<Vec<_>>(), p.tasks.len())
            };
            let four = layout_dock(48.0, 3000.0, vertical, Contents { tasks: 5, ..c }, BUTTON_W).len;
            assert_eq!(crowded(four), (vec![Gauge::Cpu, Gauge::Memory, Gauge::Limits], 4));
            assert_eq!(crowded(four - 1.0).0, [Gauge::Cpu, Gauge::Memory]);
            assert_eq!(crowded(four - 190.0).0, []);
            // A gauge alone has the line before it too.
            let alone = layout_dock(48.0, 1536.0, vertical, Contents { gauges: std::array::from_fn(|i| if i == 0 { 96.0 } else { 0.0 }), ..Contents::default() }, BUTTON_W);
            assert_eq!(at(alone.divider).1, DIVIDER);
        }
    }
}
