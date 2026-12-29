//! Tray icons on the dock: the ones the person keeps there, the "^"
//! flyout with the rest, clicks passed to their apps, and the tips that
//! name what the pointer rests on. The same flyout lists all of them for the
//! keyboard (Win+B).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Foundation::{HWND, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_APPS, VK_DOWN, VK_END, VK_F10, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetWindowRect, IsWindow, KillTimer, SetTimer, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP};

use super::bar::{BarHit, TRAY_ICON, centred};
use super::buttons::OpenFlyout;
use super::flyout::{self, Flyout, FlyoutKind, RowHit, Step};
use super::hide::Place;
use super::tray::click::{TrayClick, post_click};
use super::tip::Named;
use super::tray::host::{Icon, OwnedIcon};
use super::tray::parse::TrayId;
use super::tray::settings::{self, IconSetting};
use super::tray::{choice_key, chosen, in_order, is_mic_sign, on_dock, order_key, sign_page, split_icons, wide_handle};
use super::tuck::{menu_against, rect_of};
use super::{Host, TIMER_TRAY_MENU, clock, icons, passing, winwatch};
use crate::config::BarMonitors;
use crate::layout::RectI;
use crate::log;
use crate::render::image::sign_bitmap;
use crate::panels::{DockShows, QuickPage, Tall};
use crate::window::tray::wants_dark_menu;
use crate::i18n::tr;

/// What the dock knows of the tray between redraws.
#[derive(Default)]
pub(super) struct TrayView {
    /// On the dock, and under "^", in the order apps added them.
    pub shown: Vec<Icon>,
    pub more: Vec<Icon>,
    /// An app is using the microphone: what Windows says about it.
    pub mic_use: Option<String>,
    /// Windows' choices, read again when the set of icons changes (`None` when
    /// Windows has no `NotifyIconSettings` key, as on Windows 10).
    settings: Option<Vec<IconSetting>>,
    ids: Vec<TrayId>,
    /// Pictures by icon, picture, size and whether the dock is dark (a
    /// failed one is remembered).
    bitmaps: HashMap<(TrayId, isize, i32, bool), Option<ID2D1Bitmap1>>,
}

fn guid_of(id: TrayId) -> Option<u128> {
    match id {
        TrayId::Guid(g) => Some(g),
        TrayId::Window(..) => None,
    }
}

/// The icons by the clock whose clicks can be passed on, to go to an app that
/// has no window open (#284).
pub struct TrayApps(Vec<Icon>);

impl TrayApps {
    pub(super) fn new(all: Vec<Icon>) -> TrayApps {
        TrayApps(all.into_iter().filter(|i| i.callback != 0 && !i.hidden && !i.exe.is_empty()).collect())
    }

    /// Clicks the icon of the program `exe`, once or twice; false without one.
    pub fn click(&self, exe: &str, double: bool) -> bool {
        let kind = if double { TrayClick::Double } else { TrayClick::Left };
        // The very file first: two programs can have one name.
        let exact = self.0.iter().filter(|i| i.exe.eq_ignore_ascii_case(exe));
        let named = self.0.iter().filter(|i| !i.exe.eq_ignore_ascii_case(exe) && same_program(&i.exe, exe));
        exact.chain(named).any(|i| post_click(i, kind, cursor()))
    }
}

/// An icon that Settings lists to be kept on the dock or under "^" (#399).
pub struct TrayChoice {
    /// What the choice is kept by.
    pub key: String,
    pub exe: String,
    pub tip: String,
    /// Where Windows has it: on the dock, or not.
    pub windows: bool,
    pub picture: Option<Arc<OwnedIcon>>,
}

/// The same program file, by its name: a tray icon's path can begin with a
/// folder's GUID.
pub fn same_program(a: &str, b: &str) -> bool {
    let name = |p: &str| p.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    !name(a).is_empty() && name(a) == name(b)
}

/// The list of icons, used with the keyboard.
#[derive(Clone, Copy, Default)]
pub(super) struct ByKeys {
    /// Where the pointer lay as the list came up under it: until it moves, it
    /// points at nothing.
    still: Option<(i32, i32)>,
    /// The window of the icon whose menu was asked for last.
    asked: Option<u32>,
}

/// What a key does in the list of icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKey {
    Go(Step),
    Click,
    /// Its app's own menu.
    Menu,
}

fn list_key(vk: VIRTUAL_KEY, shift: bool, rtl: bool) -> Option<ListKey> {
    let (back, on) = if rtl { (Step::Right, Step::Left) } else { (Step::Left, Step::Right) };
    Some(match vk {
        VK_LEFT => ListKey::Go(back),
        VK_RIGHT => ListKey::Go(on),
        VK_UP => ListKey::Go(Step::Up),
        VK_DOWN => ListKey::Go(Step::Down),
        VK_HOME => ListKey::Go(Step::First),
        VK_END => ListKey::Go(Step::Last),
        VK_TAB => ListKey::Go(if shift { Step::Previous } else { Step::Next }),
        VK_RETURN | VK_SPACE => ListKey::Click,
        VK_APPS => ListKey::Menu,
        VK_F10 if shift => ListKey::Menu,
        _ => return None,
    })
}

/// Whether the keyboard goes back to the list of icons once the menu of one has
/// closed. `keys`: it was asked for with the keyboard. `app_in_front`: an app's
/// window is in front now, the one the menu opened or any other. `there`: the
/// icon's program still is; when it was the menu that ended it, Windows puts
/// anybody in front.
fn back_to_the_list(keys: bool, app_in_front: bool, there: bool) -> bool {
    keys && (!app_in_front || !there)
}

/// What an icon is called: one that says nothing goes by its program.
fn icon_words(icon: &Icon) -> String {
    if icon.tip.trim().is_empty() { crate::music::panel::app_name(&icon.exe) } else { icon.tip.clone() }
}

pub(super) fn shift_held() -> bool {
    unsafe { GetKeyState(i32::from(VK_SHIFT.0)) < 0 }
}

fn middle(r: RectI) -> (i32, i32) {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

fn point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

impl Host {
    /// Tray icon `from`, on the dock or (`in_more`) in the "^" flyout,
    /// dragged to where icon `to` is.
    pub(super) fn move_tray_icon(&mut self, in_more: bool, from: usize, to: usize) {
        let keys = |v: &[Icon]| v.iter().map(order_key).collect::<Vec<String>>();
        let (dock, more) = (keys(&self.tray_view.shown), keys(&self.tray_view.more));
        let len = if in_more { more.len() } else { dock.len() };
        if from == to || from >= len || to >= len {
            return;
        }
        self.cfg.tray_order = super::drag::tray_order_after(&dock, &more, &self.cfg.tray_order, in_more, from, to);
        self.refresh_tray();
        self.refresh_overflow();
    }

    /// Windows' choice of icons may have changed (the person was just in
    /// Settings): read it again, and redraw if the dock's icons change.
    pub(super) fn recheck_tray_settings(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let before: Vec<TrayId> = self.tray_view.shown.iter().map(|i| i.id).collect();
        self.tray_view.ids.clear();
        self.refresh_tray();
        let after: Vec<TrayId> = self.tray_view.shown.iter().map(|i| i.id).collect();
        if before != after {
            self.refresh_overflow();
            self.redraw_tray_bars();
        }
    }

    /// The icons there are now, less Windows' own signs, which aren't chosen.
    pub(super) fn tray_choices(&self) -> Vec<TrayChoice> {
        let view = &self.tray_view;
        let s = view.settings.as_deref();
        let apps = view.shown.iter().chain(&view.more).filter(|i| sign_page(i.id).is_none());
        apps.map(|i| TrayChoice { key: choice_key(i), exe: i.exe.clone(), tip: i.tip.clone(), windows: settings::is_promoted(s, guid_of(i.id), i.uid, &i.exe), picture: i.icon.clone() }).collect()
    }

    /// Drops the icons of apps that are gone, and shows the rest.
    pub(super) fn sweep_tray(&mut self) {
        if self.tray.as_ref().is_some_and(|t| t.remove_dead()) {
            self.on_tray_changed();
        }
    }

    /// Reads the icons again from the receiver.
    pub(super) fn refresh_tray(&mut self) {
        let Some(t) = &self.tray else {
            self.tray_view = TrayView::default();
            return;
        };
        let all = t.snapshot();
        let view = &mut self.tray_view;
        let ids: Vec<TrayId> = all.iter().map(|i| i.id).collect();
        if ids != view.ids {
            view.settings = settings::read_settings();
            view.ids = ids;
        }
        let s = view.settings.as_deref();
        let cfg = &self.cfg;
        let (shown, more) = split_icons(&all, |i| on_dock(&choice_key(i), &cfg.tray_shown, &cfg.tray_hidden, settings::is_promoted(s, guid_of(i.id), i.uid, &i.exe)));
        let shown = in_order(shown, &self.cfg.tray_order);
        let more = in_order(more, &self.cfg.tray_order);
        view.mic_use = shown.iter().find(|i| is_mic_sign(i.id)).map(|i| i.tip.clone());
        view.shown = shown;
        view.more = more;
        if hides_windows_mic(self.cfg.mic, self.mic_button().is_some()) {
            self.tray_view.shown.retain(|i| !is_mic_sign(i.id));
        }
        let view = &mut self.tray_view;
        // Pictures of icons that changed or went are forgotten.
        let live: HashSet<(TrayId, isize)> = all.iter().filter_map(|i| Some((i.id, i.icon.as_ref()?.handle().0 as isize))).collect();
        view.bitmaps.retain(|(id, h, ..), _| live.contains(&(*id, *h)));
    }

    fn tray_bitmap(&mut self, icon: &Icon, scale: f32) -> Option<ID2D1Bitmap1> {
        let h = icon.icon.as_ref()?.handle();
        let px = icons::native_icon_px(TRAY_ICON, scale);
        let dark = wants_dark_menu(&self.theme);
        let key = (icon.id, h.0 as isize, px, dark);
        if let Some(b) = self.tray_view.bitmaps.get(&key) {
            return b.clone();
        }
        let b = sign_bitmap(&self.dev, h, px.max(1) as u32, dark).map_err(|e| log::debug(&format!("tray icon picture failed: {e}"))).ok();
        self.tray_view.bitmaps.insert(key, b.clone());
        b
    }

    /// The main dock: the primary monitor's (or the first when none is marked).
    pub(super) fn main_bar(&self) -> Option<usize> {
        self.bars.iter().position(|b| b.monitor.primary).or((!self.bars.is_empty()).then_some(0))
    }

    /// Whether dock `i` shows the tray icons and "^" button.
    pub(super) fn bar_has_tray(&self, i: usize) -> bool {
        bar_shows_tray(self.cfg.tray, self.main_bar(), i)
    }

    /// Redraws every dock that shows the tray.
    pub(super) fn redraw_tray_bars(&mut self) {
        for i in 0..self.bars.len() {
            if self.bar_has_tray(i) {
                self.redraw(i);
            }
        }
    }

    /// What dock `i` shows of the tray: its icons' pictures, the "^" button
    /// (whether its flyout is open on this dock) when some are kept off it, and how
    /// many have no room. Without "^" all of them are in quick settings.
    pub(super) fn tray_scene(&mut self, i: usize) -> (Vec<Option<ID2D1Bitmap1>>, Option<bool>, usize) {
        if !self.bar_has_tray(i) {
            return (Vec::new(), None, 0);
        }
        let scale = self.bars[i].monitor.scale;
        let mut shown = self.tray_view.shown.clone();
        let all = shown.len();
        if self.bars[i].is_islands() && !self.cfg.tray_arrow {
            shown.truncate(with_room(all, self.bars[i].monitor.rect.width() as f32 / scale));
        }
        let left_out = all - shown.len();
        let cells = shown.iter().map(|ic| self.tray_bitmap(ic, scale)).collect();
        let open = self.flyout.as_ref().is_some_and(|f| f.flyout.kind == FlyoutKind::TrayOverflow && f.bar == i);
        let arrow = !self.tray_view.more.is_empty() && (self.cfg.tray_arrow || !self.bars[i].is_islands());
        (cells, arrow.then_some(open), left_out)
    }

    /// Tells the receiver where the shown icons are, for apps that ask.
    /// When `bar` is given (e.g. a click or hover on another screen), its
    /// rects are reported so apps open their popups on that screen.
    pub(super) fn publish_tray_rects_for(&self, bar: Option<usize>) {
        let Some(t) = &self.tray else { return };
        let mut rects = Vec::new();
        let target = bar.filter(|&i| i < self.bars.len() && self.bar_has_tray(i)).or_else(|| self.main_bar());
        if let Some(i) = target {
            for (k, ic) in self.tray_view.shown.iter().enumerate() {
                rects.extend(self.bars[i].part_on_screen(BarHit::Tray(k)).map(|r| (ic.id, r)));
            }
        }
        if let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == FlyoutKind::TrayOverflow) {
            rects.extend(f.tray.iter().map(|ic| ic.id).zip(overflow_on_screen(f)));
        }
        t.set_rects(rects);
    }

    /// A click on dock `i`'s tray icon `k`. With Shift the right button opens a
    /// menu of ours, which moves the icon.
    pub(super) fn click_tray(&mut self, i: usize, k: usize, msg: u32) {
        let Some(icon) = self.tray_view.shown.get(k).cloned() else { return };
        if msg == WM_RBUTTONUP && shift_held() && sign_page(icon.id).is_none() {
            self.tip.hide();
            let anchor = self.bars[i].part_on_screen(BarHit::Tray(k));
            return self.icon_menu(i, &icon, false, anchor);
        }
        self.tray_click(i, &icon, msg, cursor());
    }

    /// The icon with this key was clicked in quick settings.
    pub(super) fn press_tray(&mut self, key: &str, right: bool) {
        let icon = self.tray_view.shown.iter().chain(&self.tray_view.more).find(|i| choice_key(i) == key).cloned();
        let (Some(icon), Some(i)) = (icon, self.main_bar()) else { return };
        // What it hangs from stays open while its menu is.
        self.tray_menu = right.then(super::buttons::now_ms);
        self.tray_click(i, &icon, if right { WM_RBUTTONUP } else { WM_LBUTTONUP }, cursor());
    }

    /// Passes a button message on an icon on dock `i` to its app as Windows does,
    /// as if the pointer were `at` (screen px).
    fn tray_click(&mut self, i: usize, icon: &Icon, msg: u32, at: (i32, i32)) {
        let click = match msg {
            WM_LBUTTONDBLCLK => TrayClick::Double,
            WM_LBUTTONUP => TrayClick::Left,
            WM_RBUTTONUP => TrayClick::Right,
            _ => return,
        };
        self.tip.hide();
        if let Some(page) = sign_page(icon.id) {
            if click != TrayClick::Double {
                crate::controls::system::open(page);
            }
            return;
        }
        self.publish_tray_rects_for(Some(i));
        let silent = self.tray.as_ref().is_some_and(|t| t.is_silent(icon.id));
        if click != TrayClick::Right {
            winwatch::expect_app(wide_handle(icon.hwnd));
        }
        if !post_click(icon, click, at) {
            // Its app is gone without saying so.
            if let Some(t) = &self.tray {
                t.remove_window(icon.hwnd);
            }
            self.on_tray_changed();
        } else if silent {
            self.click_silent(i, icon, click);
        }
    }

    /// A click whose app hasn't said where clicks go: it is asked once more,
    /// and meanwhile its program can be opened.
    fn click_silent(&mut self, bar: usize, icon: &Icon, click: TrayClick) {
        if let Some(t) = &self.tray {
            t.ask_silent();
        }
        let Some(i) = (bar < self.bars.len()).then_some(bar).or_else(|| self.main_bar()) else { return };
        if click == TrayClick::Right {
            let on_dock = self.tray_view.shown.iter().position(|s| s.id == icon.id);
            let anchor = self.bars[i].part_on_screen(on_dock.map_or(BarHit::Chevron, BarHit::Tray));
            self.icon_menu(i, icon, true, anchor);
        } else if click == TrayClick::Left {
            crate::controls::system::open(&icon.exe);
        }
    }

    /// "^": opens the flyout with the icons kept off the dock, or closes it.
    pub(super) fn toggle_overflow(&mut self, i: usize) {
        let kind = FlyoutKind::TrayOverflow;
        if let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == kind) {
            let same = f.bar == i;
            self.close_flyout();
            if same {
                return;
            }
        }
        self.sweep_tray();
        let last = self.last_close.as_ref().filter(|(_, b, _)| *b == i).map(|(k, _, t)| (k, *t));
        if flyout::should_reopen(last, &kind, super::buttons::now_ms()) {
            self.open_overflow(i, false);
        }
    }

    /// The icons the "^" flyout lists: those kept off the dock, or for the
    /// keyboard `all` of them, those on the dock first.
    fn listed(&self, all: bool) -> Vec<Icon> {
        let view = &self.tray_view;
        if all { view.shown.iter().chain(&view.more).cloned().collect() } else { view.more.clone() }
    }

    fn open_overflow(&mut self, i: usize, all: bool) {
        let icons = self.listed(all);
        if icons.is_empty() {
            return;
        }
        let b = &self.bars[i];
        let anchor = b.part_on_screen(BarHit::Chevron).or_else(|| b.part_on_screen(BarHit::Tray(0)).filter(|_| all));
        let Some(anchor) = anchor.or_else(|| all.then(|| b.body())) else { return };
        self.tip.hide();
        let size = flyout::overflow_size(icons.len());
        match Flyout::open(&self.dev, &self.theme, FlyoutKind::TrayOverflow, anchor, &self.bars[i].monitor, self.side, size) {
            Ok(f) => {
                let open = OpenFlyout { all, ..OpenFlyout::tray(f, i, anchor, icons) };
                self.draw_overflow(&open);
                open.flyout.show();
                self.replace_flyout(open);
                self.redraw(i);
                self.publish_tray_rects_for(Some(i));
            }
            Err(e) => log::debug(&format!("taskbar tray flyout failed: {e}")),
        }
    }

    fn draw_overflow(&mut self, f: &OpenFlyout) {
        let scale = f.flyout.scale();
        let pictures: Vec<Option<ID2D1Bitmap1>> = f.tray.iter().map(|ic| self.tray_bitmap(ic, scale)).collect();
        let cells = flyout::overflow_cells(f.tray.len());
        let res = f.flyout.draw(&self.dev, &self.text, &self.theme, |p| {
            for (c, bmp) in cells.iter().zip(&pictures) {
                if let Some(bmp) = bmp {
                    p.crisp_image(bmp, centred(*c, TRAY_ICON));
                }
            }
        });
        if let Err(e) = res {
            log::debug(&format!("taskbar tray flyout draw failed: {e}"));
        }
    }

    /// Keeps an open "^" flyout in step with the icons.
    pub(super) fn refresh_overflow(&mut self) {
        let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == FlyoutKind::TrayOverflow) else { return };
        // The same icons, in any order: drawn again in place (a drag in it
        // goes on).
        let ids = |v: &[Icon]| v.iter().map(|i| i.id).collect::<HashSet<_>>();
        let now = self.listed(f.all);
        if now.is_empty() {
            self.close_flyout();
        } else if f.tray.len() == now.len() && ids(&f.tray) == ids(&now) {
            let mut open = self.flyout.take();
            if let Some(o) = open.as_mut() {
                o.tray = now;
                self.draw_overflow(o);
            }
            self.flyout = open;
        } else {
            // Icons came or went: the flyout takes its new size.
            let (bar, all, keys) = (f.bar, f.all, f.keys);
            let at = f.hover.and_then(|h| if let RowHit::Open(k) = h { Some(k) } else { None });
            self.close_flyout();
            self.last_close = None;
            self.open_overflow(bar, all);
            if let (Some(f), true) = (&mut self.flyout, keys.is_some()) {
                f.keys = keys;
                let last = f.tray.len().saturating_sub(1);
                self.pick_icon(at.unwrap_or_default().min(last));
            }
        }
    }

    /// Win+B: all icons, those on the dock first, with the keyboard among them. The
    /// second time it closes.
    pub(super) fn on_tray_key(&mut self) {
        super::ring::on(self, super::ring::Event::Used);
        let Some(i) = self.main_bar() else { return };
        self.close_peek();
        if let Some(f) = self.flyout.as_ref().filter(|f| f.is_overflow()) {
            let again = f.all;
            self.close_flyout();
            if again {
                return;
            }
        }
        // One that hides comes out: the list hangs from it. Never over a
        // fullscreen app.
        self.call_out(i);
        if self.bars[i].hiding.place() != Place::Out {
            return;
        }
        self.sweep_tray();
        // Without "^" all of them are in quick settings.
        if self.bars[i].is_islands() && !self.cfg.tray_arrow {
            return self.ask_panel_by_key(i, DockShows::Tall(Tall::Quick(QuickPage::Tray)));
        }
        self.open_overflow(i, true);
        let Some(f) = self.flyout.as_mut().filter(|f| f.is_overflow()) else { return };
        f.keys = Some(ByKeys { still: Some(cursor()), asked: None });
        // The key went to another program: Windows asks for input of our own.
        winwatch::come_to_front(f.flyout.hwnd);
        self.pick_icon(0);
    }

    /// Icon `k` of the open list is the one the next key is for.
    fn pick_icon(&mut self, k: usize) {
        let Some(f) = self.flyout.as_mut().filter(|f| f.is_overflow() && k < f.tray.len()) else { return };
        f.hover = Some(RowHit::Open(k));
        f.flyout.show_hover(flyout::overflow_cells(f.tray.len()).get(k).copied(), &self.theme);
        // Nothing of the list itself is told to screen readers.
        crate::access::announce(f.flyout.hwnd, || f.tray.get(k).map(icon_words).unwrap_or_default());
        self.name_icon(k);
    }

    /// A key in the open list. Whether it means something there.
    pub(super) fn on_overflow_key(&mut self, wp: WPARAM, lp: LPARAM) -> bool {
        let Some(f) = self.flyout.as_mut().filter(|f| f.is_overflow()) else { return false };
        let Some(key) = list_key(VIRTUAL_KEY(wp.0 as u16), shift_held(), crate::i18n::rtl()) else { return false };
        f.keys.get_or_insert_with(|| ByKeys { still: Some(cursor()), asked: None });
        let at = f.hover.and_then(|h| if let RowHit::Open(k) = h { Some(k) } else { None });
        if let ListKey::Go(step) = key {
            let to = flyout::overflow_step(f.tray.len(), at, step);
            self.pick_icon(to);
            return true;
        }
        // Held down, a key clicks once.
        const REPEATS: isize = 1 << 30;
        if lp.0 & REPEATS != 0 {
            return true;
        }
        let place = at.and_then(|k| Some((f.tray.get(k)?.clone(), overflow_on_screen(f).get(k).copied()?)));
        let Some((icon, r)) = place else { return true };
        let bar = f.bar;
        if key == ListKey::Menu {
            f.keys = f.keys.map(|k| ByKeys { asked: Some(icon.hwnd), ..k });
            self.tray_menu = Some(super::buttons::now_ms());
            self.tray_click(bar, &icon, WM_RBUTTONUP, middle(r));
        } else {
            self.tray_menu = None;
            // Letting go of the key is input again, and takes back Windows' leave
            // to come forward.
            self.expect(passing::FROM_DOCK_MS);
            self.tray_click(bar, &icon, WM_LBUTTONUP, middle(r));
        }
        true
    }

    /// Whether the pointer still lies where it was as the list came up for the
    /// keyboard.
    pub(super) fn pointer_rests(&mut self) -> bool {
        let Some(keys) = self.flyout.as_mut().and_then(|f| f.keys.as_mut()) else { return false };
        let rests = keys.still == Some(cursor());
        if !rests {
            keys.still = None;
        }
        rests
    }

    /// Puts the icon `key` (`choice_key`) on the dock, or under "^", as Settings can.
    pub(super) fn place_tray_icon(&mut self, key: &str, show: bool) {
        use crate::settings::edit::{save_keys, toml_array};
        let Some(windows) = self.tray_choices().into_iter().find(|c| c.key == key).map(|c| c.windows) else { return };
        let (shown, hidden) = chosen(key, show, windows, &self.cfg.tray_shown, &self.cfg.tray_hidden);
        if let Err(e) = save_keys("taskbar", &[("tray_shown", &toml_array(&shown)), ("tray_hidden", &toml_array(&hidden))]) {
            log::debug(&format!("taskbar: {e}"));
        }
        (self.cfg.tray_shown, self.cfg.tray_hidden) = (shown, hidden);
        self.refresh_tray();
        self.refresh_overflow();
        self.redraw_tray_bars();
    }

    /// The open flyout lost the focus, or Esc was pressed: it closes. The "^"
    /// flyout stays while the menu of an icon in it is open, as Windows'
    /// does, and the dock with it (#142).
    pub(super) fn on_flyout_left(&mut self) {
        let Some(f) = self.flyout.as_ref() else { return };
        let hwnd = f.flyout.hwnd;
        if self.tray_menu_open() && unsafe { SetTimer(Some(hwnd), TIMER_TRAY_MENU, TRAY_MENU_MS, None) } != 0 {
            return;
        }
        self.close_flyout();
    }

    /// Looks whether that menu has gone.
    pub(super) fn on_tray_menu_timer(&mut self) {
        let Some(hwnd) = self.flyout.as_ref().map(|f| f.flyout.hwnd) else { return };
        // Clicked again, it has the focus and closes by losing it.
        let focused = unsafe { GetForegroundWindow() } == hwnd;
        if !focused && self.tray_menu_open() {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_TRAY_MENU);
        }
        if focused {
            return;
        }
        let asked = self.flyout.as_ref().and_then(|f| f.keys?.asked);
        let there = asked.is_some_and(|h| unsafe { IsWindow(Some(HWND(wide_handle(h) as *mut _))) }.as_bool());
        let app = winwatch::foreground().is_some_and(|h| winwatch::task(HWND(h as *mut _)).is_some());
        if !back_to_the_list(asked.is_some(), app, there) {
            return self.close_flyout();
        }
        self.tray_menu = None;
        winwatch::come_to_front(hwnd);
        // What was chosen in the menu may open a window only now.
        self.expect(passing::FROM_DOCK_MS);
    }

    fn tray_menu_open(&self) -> bool {
        let Some(f) = self.flyout.as_ref().filter(|f| f.is_overflow()) else { return false };
        let (Some(at), Some(b), Some(r)) = (self.tray_menu, self.bars.get(f.bar), rect_of(f.flyout.hwnd)) else { return false };
        waits_for_menu(super::buttons::now_ms().saturating_sub(at), || menu_against(r, b.monitor.rect))
    }

    /// The same for the menu of an icon in the panel at `at` (px on the screen) of
    /// dock `i`.
    pub(super) fn menu_over(&self, i: usize, at: RectI) -> bool {
        let (Some(asked), Some(b)) = (self.tray_menu, self.bars.get(i)) else { return false };
        waits_for_menu(super::buttons::now_ms().saturating_sub(asked), || menu_against(at, b.monitor.rect))
    }

    /// A button message in the "^" flyout (client px).
    pub(super) fn overflow_click(&mut self, msg: u32, lp: windows::Win32::Foundation::LPARAM) {
        let Some(f) = self.flyout.as_mut() else { return };
        // The mouse has it now.
        f.keys = None;
        let bar = f.bar;
        let (px, py) = point(lp);
        let (x, y) = f.flyout.to_dip(px, py);
        let cells = flyout::overflow_cells(f.tray.len());
        if let Some(icon) = flyout::menu_hit(&cells, x, y).and_then(|k| f.tray.get(k).cloned()) {
            if msg == WM_RBUTTONUP && shift_held() && sign_page(icon.id).is_none() {
                // Its menu takes this list's place.
                let anchor = f.anchor;
                return self.icon_menu(bar, &icon, false, Some(anchor));
            }
            self.tray_menu = (msg == WM_RBUTTONUP).then(super::buttons::now_ms);
            self.tray_click(bar, &icon, msg, cursor());
        }
    }

    /// The pointer has rested on an icon in the "^" flyout: its tip, and the
    /// hover its app may want, as for the icons on the dock (#177).
    pub(super) fn on_overflow_hover(&mut self) {
        let Some(f) = self.flyout.as_ref().filter(|f| f.is_overflow()) else { return };
        let Some(RowHit::Open(k)) = f.hover else { return };
        let (Some(icon), bar) = (f.tray.get(k).cloned(), f.bar) else { return };
        self.publish_tray_rects_for(Some(bar));
        post_click(&icon, TrayClick::Hover, cursor());
        self.name_icon(k);
    }

    /// A tip beside icon `k` of the open flyout says what it is.
    fn name_icon(&mut self, k: usize) {
        let Some(f) = self.flyout.as_ref() else { return };
        let (Some(icon), Some(anchor)) = (f.tray.get(k), overflow_on_screen(f).get(k).copied()) else { return };
        let Some((mon, dock)) = self.bars.get(f.bar).map(|b| (b.monitor.clone(), b.hwnd.0 as isize)) else { return };
        if self.cfg.labels {
            self.tip.show(&self.dev, &self.text, &self.theme, &Named { text: &icon_words(icon), anchor, mon: &mon, side: self.side, grown: false, dock });
        }
    }

    /// The volume changed: a tip up over the speaker says the new level at
    /// once, not only when the pointer comes back (#60).
    pub(super) fn update_sound_tip(&mut self, volume: Option<(f32, bool)>) {
        let Some((key, BarHit::Sound)) = self.hover else { return };
        if !self.tip.is_shown() {
            return;
        }
        let Some(i) = self.bars.iter().position(|b| b.hwnd.0 as isize == key) else { return };
        let Some(anchor) = self.bars[i].part_on_screen(BarHit::Sound) else { return };
        let mon = self.bars[i].monitor.clone();
        let words = if volume.is_some() { sound_words(volume) } else { sound_tip() };
        self.tip.update(&self.dev, &self.text, &self.theme, &Named { text: &words, anchor, mon: &mon, side: self.side, grown: false, dock: key });
    }

    /// The pointer has rested on a part of dock `i`: its tip (and, on a tray
    /// icon, the hover its app may want).
    pub(super) fn on_bar_hover(&mut self, i: usize) {
        let key = self.bars[i].hwnd.0 as isize;
        let Some(part) = self.hover.filter(|(h, _)| *h == key).map(|(_, p)| p) else { return };
        self.rested = true;
        // Something is open already: what it is about is clear.
        if self.flyout.is_some() || self.clicks.now().is_some() || self.bars[i].panel.is_some() || crate::ui::menu::owner().is_some() {
            return;
        }
        if let BarHit::Task(g) = part
            && self.show_peek(i, g)
        {
            return;
        }
        if let BarHit::Tray(k) = part
            && let Some(ic) = self.tray_view.shown.get(k).cloned()
        {
            self.publish_tray_rects_for(Some(i));
            post_click(&ic, TrayClick::Hover, cursor());
        }
        self.say_name(i, part);
    }

    /// The tip of `part` of dock `i`, where that is now.
    pub(super) fn say_name(&mut self, i: usize, part: BarHit) {
        let text = match part {
            BarHit::Tray(k) => self.tray_view.shown.get(k).map(|ic| ic.tip.clone()).unwrap_or_default(),
            BarHit::Task(g) => self.task_tip(i, g),
            BarHit::Clock => clock::long_date(),
            BarHit::Start => tr("Start").into(),
            BarHit::Search => tr("Search").into(),
            BarHit::Chevron | BarHit::TrayMore => tr("Show hidden icons").into(),
            BarHit::More => tr("More apps").into(),
            BarHit::Bin => tr("Recycle Bin").into(),
            BarHit::Mic => match (&self.tray_view.mic_use, self.mic) {
                (_, Some(true)) => tr("Microphone is muted").into(),
                (Some(who), _) if !who.is_empty() => who.clone(),
                (Some(_), _) => tr("Microphone in use").into(),
                _ => tr("Microphone").into(),
            },
            BarHit::Lang => tr("Keyboard language").into(),
            BarHit::Battery => String::new(),
            // While its speed shows, that is the tip.
            BarHit::Net if self.speed.is_some() => return,
            BarHit::Net => self.speed_tip(None),
            BarHit::Sound => sound_tip(),
            BarHit::Quick => tr("Quick settings").into(),
            BarHit::Desktop => tr("Show desktop").into(),
            BarHit::Gauge(g) => self.gauge_tip(g),
            BarHit::Camera => std::iter::once(tr("Camera").to_string()).chain(crate::controls::in_use::now().camera).collect::<Vec<_>>().join("\n"),
        };
        if !self.cfg.labels {
            return self.tip.hide();
        }
        let Some(anchor) = self.bars[i].part_on_screen(part) else { return };
        let mon = self.bars[i].monitor.clone();
        let (key, grown) = (self.bars[i].hwnd.0 as isize, self.cfg.zoom && matches!(part, BarHit::Start | BarHit::Search | BarHit::Task(_) | BarHit::Bin));
        self.tip.show(&self.dev, &self.text, &self.theme, &Named { text: &text, anchor, mon: &mon, side: self.side, grown, dock: key });
    }
}

/// Where an open "^" flyout's icons are (screen px); none if its window is gone.
pub(super) fn overflow_on_screen(f: &OpenFlyout) -> Vec<RectI> {
    let mut win = RECT::default();
    if unsafe { GetWindowRect(f.flyout.hwnd, &mut win) }.is_err() {
        return Vec::new();
    }
    let px = |v: f32| (v * f.flyout.scale()).round() as i32;
    let cells = flyout::overflow_cells(f.tray.len());
    cells.iter().map(|c| f.flyout.shown_at(*c)).map(|c| RectI { left: win.left + px(c.x), top: win.top + px(c.y), right: win.left + px(c.x + c.w), bottom: win.top + px(c.y + c.h) }).collect()
}

/// "Volume 45%", or "Muted".
fn sound_tip() -> String {
    sound_words(crate::controls::audio::Audio::new().ok().and_then(|a| a.volume()))
}

/// The speaker tip's words for a level and mute.
fn sound_words(volume: Option<(f32, bool)>) -> String {
    match volume {
        Some((_, true)) => tr("Muted").into(),
        Some((level, false)) => format!("{} {}%", tr("Volume"), (level * 100.0).round() as u8),
        None => tr("Sound").into(),
    }
}

/// How many of `n` tray icons fit on an island of their own on a screen `wide`
/// (DIP): they never take more than a sixth of it, and "+n" needs a place too.
fn with_room(n: usize, wide: f32) -> usize {
    let places = ((wide * 0.18 / super::layout::ISLAND_TRAY_W) as usize).max(2);
    if n > places { places - 1 } else { n }
}

/// How often an icon's open menu is looked for.
const TRAY_MENU_MS: u32 = 150;
/// How long an app may take to put up its menu.
const MENU_COMES_MS: u64 = 700;

/// Whether the "^" flyout stays, `since` ms after a right click in it.
fn waits_for_menu(since: u64, open: impl FnOnce() -> bool) -> bool {
    since < MENU_COMES_MS || open()
}

/// Whether dock `i` shows the tray icons and "^" button.
pub(super) fn bar_shows_tray(mode: BarMonitors, main: Option<usize>, i: usize) -> bool {
    match mode {
        BarMonitors::All => true,
        BarMonitors::Primary => main == Some(i),
    }
}

/// Whether Windows' own "microphone in use" icon leaves the dock's tray:
/// when the dock's mic is off in Settings (no mic shows at all), or when
/// the dock's own mic button already says it.
fn hides_windows_mic(dock_mic: bool, own_button: bool) -> bool {
    !dock_mic || own_button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speaker_tip_says_the_level_or_muted() {
        assert_eq!(sound_words(Some((0.45, false))), "Volume 45%");
        assert_eq!(sound_words(Some((0.45, true))), "Muted");
        assert_eq!(sound_words(None), "Sound");
    }

    #[test]
    fn tray_icons_take_a_sixth_of_the_screen_at_most() {
        assert_eq!([0, 3, 8].map(|n| with_room(n, 1536.0)), [0, 3, 8]);
        assert_eq!((with_room(9, 1536.0), with_room(20, 1536.0)), (7, 7), "and \"+2\"");
        assert_eq!(with_room(5, 200.0), 1);
    }

    #[test]
    fn windows_mic_icon_is_hidden_when_the_dock_mic_is_off() {
        // Off in Settings: no mic of any kind on the dock.
        assert!(hides_windows_mic(false, false));
        // On, with its own button: that button says it.
        assert!(hides_windows_mic(true, true));
        // On, but this PC has no mic button: Windows' sign stays.
        assert!(!hides_windows_mic(true, false));
    }

    #[test]
    fn the_flyout_stays_while_an_icons_menu_comes_and_is_open() {
        assert!(waits_for_menu(50, || false), "the menu is on its way");
        assert!(waits_for_menu(60_000, || true), "as long as it is open");
        assert!(!waits_for_menu(MENU_COMES_MS, || false), "none came, or it has gone");
    }

    #[test]
    fn the_keyboard_goes_through_the_icons_and_clicks_them() {
        let key = |vk| list_key(vk, false, false);
        assert_eq!((key(VK_LEFT), key(VK_RIGHT)), (Some(ListKey::Go(Step::Left)), Some(ListKey::Go(Step::Right))));
        assert_eq!(list_key(VK_LEFT, false, true), Some(ListKey::Go(Step::Right)), "mirrored, the next one is on the left");
        assert_eq!((key(VK_TAB), list_key(VK_TAB, true, false)), (Some(ListKey::Go(Step::Next)), Some(ListKey::Go(Step::Previous))));
        assert_eq!((key(VK_RETURN), key(VK_SPACE), key(VK_APPS)), (Some(ListKey::Click), Some(ListKey::Click), Some(ListKey::Menu)));
        assert_eq!((list_key(VK_F10, true, false), key(VK_F10)), (Some(ListKey::Menu), None));
        assert_eq!(key(VIRTUAL_KEY(0x1B)), None, "Esc closes it, as ever");
    }

    #[test]
    fn after_an_icons_menu_the_keyboard_is_back_in_the_list_unless_an_app_has_it() {
        assert!(back_to_the_list(true, false, true), "nothing was chosen, or nothing that opens a window");
        assert!(!back_to_the_list(true, true, true), "the menu opened a window, or somebody went elsewhere");
        assert!(back_to_the_list(true, true, false), "the menu ended the program");
        assert!(!back_to_the_list(false, false, true), "with the mouse it closes, as Windows' does");
    }

    #[test]
    fn tray_shows_only_on_main_screen_or_on_every_screen() {
        assert!(bar_shows_tray(BarMonitors::Primary, Some(0), 0));
        assert!(!bar_shows_tray(BarMonitors::Primary, Some(0), 1));
        assert!(bar_shows_tray(BarMonitors::Primary, Some(1), 1));
        assert!(!bar_shows_tray(BarMonitors::Primary, Some(1), 0));
        assert!(!bar_shows_tray(BarMonitors::Primary, None, 0));
        assert!(bar_shows_tray(BarMonitors::All, Some(0), 0));
        assert!(bar_shows_tray(BarMonitors::All, Some(0), 1));
        assert!(bar_shows_tray(BarMonitors::All, Some(1), 0));
    }
}
