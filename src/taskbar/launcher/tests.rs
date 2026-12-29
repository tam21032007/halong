use windows::Win32::Foundation::HWND;

use smooth_core::removal::Entry;

use super::*;
use crate::config::Rgba;
use crate::ui::painter::{Painter, shot};

/// Windows' own programs, for pictures.
const PROGRAMS: [(&str, &str); 14] = [
    ("File Explorer", "C:\\Windows\\explorer.exe"),
    ("Notepad", "C:\\Windows\\System32\\notepad.exe"),
    ("Calculator", "C:\\Windows\\System32\\calc.exe"),
    ("Command Prompt", "C:\\Windows\\System32\\cmd.exe"),
    ("Registry Editor", "C:\\Windows\\regedit.exe"),
    ("Task Manager", "C:\\Windows\\System32\\Taskmgr.exe"),
    ("Character Map", "C:\\Windows\\System32\\charmap.exe"),
    ("Control Panel", "C:\\Windows\\System32\\control.exe"),
    ("Disk Cleanup", "C:\\Windows\\System32\\cleanmgr.exe"),
    ("Magnifier", "C:\\Windows\\System32\\Magnify.exe"),
    ("On-Screen Keyboard", "C:\\Windows\\System32\\osk.exe"),
    ("Resource Monitor", "C:\\Windows\\System32\\perfmon.exe"),
    ("Remote Desktop Connection", "C:\\Windows\\System32\\mstsc.exe"),
    ("Steps Recorder", "C:\\Windows\\System32\\msinfo32.exe"),
];
const ROOM: (f32, f32) = (1680.0, 980.0);

fn launcher(pins: usize) -> Launcher {
    let (tx, _rx) = EventSender::new(HWND::default());
    let mut l = Launcher::new(&Config::default(), &tx);
    l.names = PROGRAMS.iter().map(|(n, e)| (e.to_string(), n.to_string())).collect();
    l.pins = PROGRAMS[..pins].iter().map(|p| p.1.to_string()).collect();
    l.dock = l.pins.clone();
    l.can = power::Can { sleep: true, standby: false, hibernate: true };
    l
}

/// Start with made-up things in it, laid out.
fn sample(pins: usize) -> Launcher {
    let mut l = launcher(pins);
    let more = ["7-Zip", "Audacity", "Blender", "Calendar", "Camera", "Discord", "Edge", "Firefox", "GIMP", "Inkscape", "Maps", "OBS Studio", "Paint", "Photos", "Settings", "Spotify", "Terminal", "VLC", "Weather"];
    let own = PROGRAMS.iter().map(|(n, e)| AppItem { name: n.to_string(), id: e.to_string() });
    let apps = more.iter().map(|n| AppItem { name: n.to_string(), id: n.to_lowercase() }).chain(own).collect();
    let file = |n: &str, d: &str| Found { name: n.into(), detail: d.into(), target: Target::File(format!("D:\\{n}")) };
    let app = |k: usize| Found { name: PROGRAMS[k].0.into(), detail: "App".into(), target: Target::App(PROGRAMS[k].1.into()) };
    l.search.filled(apps, Vec::<(String, ID2D1Bitmap1)>::new(), &[file("Holiday plan.docx", "D:\\Documents"), app(12), file("Budget.xlsx", "D:\\Documents\\2026"), file("Evening.mp3", "D:\\Music")]);
    l.order = apps::by_name(l.search.apps());
    l.documents = vec![Document { name: "Contract.pdf".into(), path: "D:\\Documents\\Contract.pdf".into(), at: 1 }, Document { name: "Budget.xlsx".into(), path: "d:\\budget.xlsx".into(), at: 9 }];
    l.account = Account { name: "Ada Lovelace".into() };
    l.opened(ROOM);
    l
}

/// The same with this typed in it.
fn typed(l: &mut Launcher, text: &str) {
    l.search.typed(text);
    l.edited();
}

fn spot(l: &Launcher, a: StartAction) -> Option<Spot> {
    l.spots.iter().find(|s| s.action == Action::Start(a.clone())).cloned()
}

fn result(l: &Launcher, i: usize) -> Spot {
    l.spots.iter().find(|s| s.action == Action::Search(SearchAction::Open(i))).cloned().unwrap()
}

/// What a click at the middle of `s` would hit.
fn on_top(l: &Launcher, s: &Spot) -> bool {
    let r = l.shown(s);
    l.under(r.x + r.w / 2.0, r.y + r.h / 2.0) == Some(s)
}

#[test]
fn start_has_the_pins_what_was_opened_all_apps_and_a_foot() {
    let l = sample(8);
    assert!(PROGRAMS[..8].iter().all(|p| spot(&l, StartAction::Pin(p.1.into())).is_some_and(|s| on_top(&l, &s))));
    for a in [StartAction::Account, StartAction::Settings, StartAction::Lock, StartAction::Power] {
        assert!(spot(&l, a.clone()).is_some_and(|s| on_top(&l, &s) && !s.listed), "{a:?}");
    }
    // The last app is far below: it can't be clicked before it is scrolled to.
    let last = spot(&l, StartAction::App(*l.order.last().unwrap())).unwrap();
    assert!(!on_top(&l, &last) && l.shown(&last).y > l.size().1);
    assert_eq!(l.size().0, 640.0);
    // An own document that Windows lists too is there once, and what is pinned isn't.
    let names: Vec<&str> = l.recent.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Holiday plan.docx", "Remote Desktop Connection", "Budget.xlsx", "Evening.mp3", "Contract.pdf"]);
    assert!(sample(14).recent.iter().any(|t| t.name == "Remote Desktop Connection"), "pinned by its path only: another entry");
}

#[test]
fn what_the_settings_leave_out_makes_it_lower() {
    let mut l = sample(6);
    let all = l.size().1;
    let mut cfg = Config::default();
    cfg.taskbar.start_recent = false;
    l.set_config(&cfg);
    assert!(l.recent.is_empty() && (all - l.size().1 - 34.0 - 3.0 * 48.0).abs() < 0.01);
    cfg.taskbar.start_all_apps = false;
    l.set_config(&cfg);
    assert!(spot(&l, StartAction::App(0)).is_none());
    assert_eq!(l.size().1, 146.0 + 30.0 + 92.0);
}

#[test]
fn typing_turns_it_into_the_results_and_esc_back() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(6);
    let home = l.size();
    assert!(l.back(&dev, HWND::default()).todo == Some(Todo::Close), "nothing is typed: it closes");
    typed(&mut l, "ca");
    assert!(l.typed && l.size().0 == 800.0 && l.size() != home);
    assert!(spot(&l, StartAction::Pin(PROGRAMS[0].1.into())).is_none(), "the pins are gone");
    let (first, open) = (result(&l, 0), spot(&l, StartAction::Enter).unwrap());
    assert!(on_top(&l, &first) && on_top(&l, &open));
    assert!(open.rect.x > first.rect.x + first.rect.w, "the card stands beside them");
    // Every line that is offered can be clicked.
    assert!(!l.lines.is_empty() && l.lines.iter().all(|c| spot(&l, StartAction::Cmd(*c)).is_some_and(|s| on_top(&l, &s))));
    assert!(l.back(&dev, HWND::default()).todo.is_none());
    assert!(!l.typed && l.size() == home && l.search.is_blank());
}

#[test]
fn a_space_is_no_question_but_esc_takes_it_away_first() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(6);
    typed(&mut l, " ");
    assert!(!l.typed);
    assert!(l.back(&dev, HWND::default()).todo.is_none() && l.back(&dev, HWND::default()).todo == Some(Todo::Close));
}

#[test]
fn a_file_has_a_menu_of_its_own_and_a_command_has_none() {
    let mut l = sample(6);
    let open = |i| Action::Search(SearchAction::Open(i));
    // What was opened here before: it can be taken off the list too.
    let i = l.search.recent().iter().position(|f| f.name == "Holiday plan.docx").unwrap();
    let Some(Todo::Menu(Of::Start, all, at)) = l.menu_of(&open(i), (300.0, 200.0)).todo else { panic!("no menu") };
    assert_eq!(at, (300.0, 200.0));
    let Some((Menu::Thing { entry, name, cmds, own }, _)) = l.menu.clone() else { panic!("not kept") };
    assert_eq!((entry.as_str(), name.as_str(), own), ("D:\\Holiday plan.docx", "Holiday plan.docx", Some(i)));
    assert_eq!(cmds, [AppCmd::Open, AppCmd::ShowIn, AppCmd::CopyPath, AppCmd::Forget, AppCmd::ForgetAll]);
    // Its answer: the line about the list.
    let n = l.search.recent().len();
    let id = all.iter().flatten().find(|x| x.label == AppCmd::Forget.name()).unwrap().id;
    l.picked(id, HWND::default());
    assert_eq!(l.search.recent().len(), n - 1);
    assert!(l.picked(id, HWND::default()).todo.is_none(), "answered once");
    // A document from elsewhere is Windows' to forget.
    l.menu_of(&Action::Start(StartAction::File("D:\\Documents\\Contract.pdf".into())), (0.0, 0.0));
    assert!(matches!(&l.menu, Some((Menu::Thing { cmds, .. }, _)) if !cmds.contains(&AppCmd::Forget)));
    l.search.offered(crate::search::Offers { commands: true, ..Default::default() });
    typed(&mut l, "lock");
    assert!(matches!(l.search.found()[0].target, Target::Do(_)));
    assert!(l.menu_of(&open(0), (300.0, 300.0)).todo.is_none());
}

/// `uninstall::start` ends a test, so nothing here ever gets to it.
#[test]
fn nothing_is_taken_off_before_the_question_is_answered() {
    let known = || Remove::Entry(Entry { name: "Calculator".into(), command: "x".into(), ..Entry::default() });
    let entry = PROGRAMS[2].1.to_string();
    let mut l = sample(6);
    let ask = |l: &mut Launcher| {
        l.wanted_gone = Some(entry.clone());
        l.on_removal(entry.clone(), "Calculator".into(), known())
    };
    assert!(ask(&mut l));
    let Some(Todo::Menu(Of::Start, all, _)) = l.asks() else { panic!("no question") };
    let (yes, no) = (all[3].as_ref().unwrap().id, all[4].as_ref().unwrap().id);
    // The second half of a double click on the menu before is no answer.
    assert!(matches!(l.picked(yes, HWND::default()).todo, Some(Todo::Menu(..))), "it is asked again");
    assert!(l.picked(no, HWND::default()).todo.is_none() && l.asks().is_none());
    // It was asked for, and then something else was done.
    assert!(!l.on_removal(entry.clone(), "Calculator".into(), known()) && l.asks().is_none());
    // Without an answer there is nothing to remove.
    assert!(l.picked(yes, HWND::default()).todo.is_none());
}

#[test]
fn an_app_that_is_gone_leaves_both_lists_of_pins_and_the_history() {
    let mut l = sample(6);
    let entry = format!("shell:AppsFolder\\{}", "Maker.Notes_1!App");
    l.pins.push(entry.to_uppercase().replace("SHELL:APPSFOLDER", "shell:AppsFolder"));
    l.dock.push(entry.clone());
    l.going.push(entry.clone());
    l.search.note_opened(&found_for("Notes", &entry));
    let (pins, dock) = (l.pins.len(), l.dock.len());
    assert_eq!(l.tile_name(&entry), "Uninstalling…");
    l.gone(&entry);
    assert_eq!((l.pins.len(), l.dock.len()), (pins - 1, dock - 1));
    assert!(l.going.is_empty() && l.search.recent().iter().all(|f| f.name != "Notes"));
    // A page made an app goes without its browser.
    let keys = |id: Option<&str>, exe: &str| PinKeys { aumid: id.map(String::from), exe: Some(exe.into()) };
    let (page, browser) = (keys(Some("B._crx_x"), r"C:\B\b.exe"), keys(None, r"C:\B\b.exe"));
    assert!(!goes_too(("b.lnk", &browser), ("page.lnk", &page)));
    assert!(goes_too(("other.lnk", &page), ("page.lnk", &page)) && goes_too(("b2.lnk", &browser), ("b.lnk", &browser)));
}

#[test]
fn a_picture_that_comes_too_late_is_left_out() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(6);
    let news = |of: &str| News::Look { of: of.into(), inside: true, size: (1, 1), pixels: vec![0, 0, 255, 255] };
    l.look = Some(Look { of: "D:\\b.png".into(), inside: false, picture: None });
    assert!(!l.take_news(news("D:\\a.png"), &dev, HWND::default()));
    assert!(l.look.as_ref().unwrap().picture.is_none());
    assert!(l.take_news(news("D:\\b.png"), &dev, HWND::default()));
    assert!(l.look.as_ref().is_some_and(|l| l.picture.is_some() && l.inside));
    l.closed(&dev, HWND::default());
    assert!(l.look.is_none(), "it goes with the window");
}

#[test]
fn a_pin_moves_to_where_it_is_dragged() {
    let l: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
    assert_eq!(moved(&l, 0, 2), ["b", "c", "a", "d"]);
    assert_eq!(moved(&l, 3, 0), ["d", "a", "b", "c"]);
    assert_eq!((moved(&l, 1, 9), moved(&l, 7, 0)), (["a", "c", "d", "b"].map(String::from).to_vec(), l));
}

#[test]
fn a_dragged_pin_changes_places_with_the_others() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(8);
    let a = l.pins[0].clone();
    let r = l.shown(&spot(&l, StartAction::Pin(a.clone())).unwrap());
    let from = (r.x + 40.0, r.y + 40.0);
    l.drag = Some(Drag { entry: a.clone(), place: Some(0), from, at: from, moving: false });
    l.rows_old = false;
    l.on_move((from.0 + 3.0, from.1), &dev);
    assert!(l.pins[0] == a && !l.rows_old, "a shaky click is no drag");
    l.on_move((from.0 + 210.0, from.1), &dev);
    assert!(l.pins[2] == a && l.rows_old);
    // On the way within one place nothing is drawn.
    l.rows_old = false;
    l.on_move((from.0 + 214.0, from.1 + 3.0), &dev);
    assert!(!l.rows_old && !l.chrome_old || l.pins[2] == a);
    assert!(!l.rows_old, "it hangs on the pointer by itself");
}

#[test]
fn arrow_keys_go_through_start_and_back_into_the_field() {
    let mut l = sample(8);
    assert!(l.focus.is_none(), "one types at once");
    assert!(l.arrow(Way::Down));
    assert_eq!(l.focus, spot(&l, StartAction::Pin(PROGRAMS[0].1.into())));
    l.arrow(Way::Right);
    l.arrow(Way::Down);
    assert_eq!(l.focus, spot(&l, StartAction::Pin(PROGRAMS[7].1.into())));
    assert!(matches!(l.scroll, Some(Scroll::Show(_))), "the list comes along");
    l.arrow(Way::Up);
    assert!(l.arrow(Way::Up) && l.focus.is_none(), "above the first row is the field");
    // From there up: the foot, which is nearest at the other end.
    l.arrow(Way::Up);
    assert_eq!(l.focus, spot(&l, StartAction::Power));
    // Tab goes everywhere, and the field has its turn.
    let n = l.reachable().len();
    l.focus = None;
    for _ in 0..n {
        l.next_focus(false);
        assert!(l.focus.is_some());
    }
    l.next_focus(false);
    assert!(l.focus.is_none());
}

#[test]
fn going_through_the_results_draws_only_the_card() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(6);
    typed(&mut l, "ca");
    (l.chrome_old, l.rows_old) = (false, false);
    assert!(l.on_key(&dev, HWND::default(), VK_DOWN, false).redraw);
    assert_eq!((l.search.chosen_at(), l.chrome_old, l.rows_old), (1, true, false));
    // Up from the first goes to the last.
    l.on_key(&dev, HWND::default(), VK_UP, false);
    l.on_key(&dev, HWND::default(), VK_UP, false);
    assert_eq!(l.search.chosen_at(), l.search.found().len() - 1);
    // The pointer chooses nothing, and nothing is drawn for it.
    (l.chrome_old, l.rows_old) = (false, false);
    let r = l.shown(&result(&l, 0));
    assert!(l.on_move((r.x + 20.0, r.y + 20.0), &dev).redraw, "the light goes there");
    assert!(!l.chrome_old && !l.rows_old && l.search.chosen_at() != 0);
    assert!(!l.on_move((r.x + 21.0, r.y + 20.0), &dev).redraw, "still over the same row");
}

/// All of it with Windows' own compositor, but in no window: opening, typing,
/// scrolling and dragging, each drawing what it has to.
#[test]
fn it_goes_onto_its_glass_and_from_page_to_page() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let (text, theme) = (TextCache::default(), crate::config::Theme::default());
    let mut v = crate::render::island::IslandVisual::nowhere(&dev);
    let on = sheet::On { dev: &dev, text: &text, theme: &theme, scale: 1.5 };
    let mut l = sample(8);
    let show = |l: &mut Launcher, v: &mut crate::render::island::IslandVisual| {
        let (w, h) = l.size();
        let at = RectF { x: 0.0, y: 0.0, w: w * 1.5, h: h * 1.5 };
        l.show_on(v, &on, at).unwrap()
    };
    // Out of a drop of glass, as beside the apps: its first page is turned to.
    l.grows_from(RectF { x: 1000.0, y: 900.0, w: 60.0, h: 60.0 });
    show(&mut l, &mut v);
    assert!(!l.chrome_old && !l.rows_old);
    show(&mut l, &mut v);
    assert!(!l.chrome_old && !l.rows_old, "and only once");
    l.scroll = Some(Scroll::By(1e6));
    show(&mut l, &mut v);
    let end = l.home().total() - l.chrome().list.h;
    assert!((l.at - end).abs() < 1.0, "{} of {end}", l.at);
    assert!(l.sheet.settles_in() > std::time::Duration::ZERO);
    let last = spot(&l, StartAction::App(*l.order.last().unwrap())).unwrap();
    assert!(on_top(&l, &last), "now it can be clicked");
    // The results begin at their top, and the caret is where one types.
    typed(&mut l, "ca");
    assert!(l.at == 0.0 && show(&mut l, &mut v).is_some());
    l.touch = Some(Touch::Down(30.0, 90.0));
    show(&mut l, &mut v);
    typed(&mut l, "");
    show(&mut l, &mut v);
    let r = l.shown(&spot(&l, StartAction::Pin(PROGRAMS[1].1.into())).unwrap());
    l.drag = Some(Drag { entry: PROGRAMS[1].1.into(), place: Some(1), from: (r.x, r.y), at: (r.x + 30.0, r.y), moving: true });
    show(&mut l, &mut v);
    l.drag = None;
    show(&mut l, &mut v);
}

#[test]
fn closed_for_a_while_its_pictures_are_there_before_the_next_drawing() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(2);
    let icon = |k: usize| crate::search::IconRead { of: PROGRAMS[k].1.into(), size: (1, 1), pixels: vec![0, 0, 255, 255] };
    let account = || News::Account { account: Account { name: "Ada".into() }, picture: Some((1, 1, vec![9; 4])) };
    let first = dev.own();
    l.bring_back(&first);
    l.on_news(News::Icons(vec![icon(0), icon(1)]), &first, HWND::default());
    l.on_news(account(), &first, HWND::default());
    assert!(l.picture.is_some());
    l.slim();
    drop(first);
    assert!(l.picture.is_none() && l.look.is_none(), "nothing holds the device that goes");
    // An answer that comes late makes no picture with a device that isn't Start's.
    l.on_news(account(), &dev, HWND::default());
    assert!(l.picture.is_none());
    let next = dev.own();
    l.bring_back(&next);
    assert!((0..2).all(|k| l.search.picture(PROGRAMS[k].1).is_some()), "nobody sees letters, nor reads them again");
    assert!(l.picture.is_some());
    // They can be drawn with it: pictures of another device would fail here.
    let surface = next.create_surface(800.0, 600.0).unwrap();
    let text = TextCache::default();
    crate::ui::painter::draw_on(&surface, &next.dwrite, &text, &crate::config::Theme::default(), 1.0, |p| {
        l.draw_chrome(p);
        l.draw_rows(p, &(0.0..600.0));
    })
    .unwrap();
}

// ---- pictures ----

/// Draws all of `l` as it shows, without its glass, which is put under it
/// afterwards. The frames, the light and the caret, which the compositor has, are
/// drawn too. Made-up things have made-up icons, Windows' programs their own.
fn picture(name: &str, l: &mut Launcher, made_up: bool, ready: impl Fn(&mut Launcher, &mut Painter)) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let size = l.size();
    shot::clear(name, size.0.ceil() as u32, size.1.ceil() as u32, |p| {
        let mut all = Vec::new();
        if made_up {
            for (n, glyph, c) in MADE_UP {
                let icon = shot::app_icon(p, 128, glyph, c);
                all.extend([n.to_string(), format!("shell:AppsFolder\\{n}")].map(|of| (of, icon.clone())));
            }
        } else {
            for (_, e) in PROGRAMS {
                let Some((w, h, px)) = crate::taskbar::icons::icon_pixels(e, 64).ok() else { continue };
                let b = bitmap(p, w, h, &px);
                all.extend([e.to_string(), format!("shell:AppsFolder\\{e}")].map(|of| (of, b.clone())));
            }
        }
        for (n, c) in [("Holiday plan.docx", Rgba(0x2F, 0x80, 0xED, 0xFF)), ("Budget.xlsx", Rgba(0x3A, 0xA6, 0x55, 0xFF)), ("Evening.mp3", Rgba(0xE5, 0x4B, 0x4B, 0xFF))] {
            all.push((format!("D:\\{n}"), shot::app_icon(p, 64, '\u{E8A5}', c)));
        }
        l.search.filled(l.search.apps().to_vec(), all, &[]);
        l.lay();
        ready(l, p);
        l.draw_chrome(p);
        if let Some(c) = p.take_caret() {
            let accent = p.theme.accent;
            p.round_rect(c, 0.8, accent);
        }
        let view = l.chrome().list;
        p.look_at(-view.x, l.at - view.y);
        // As the list has it: what is scrolled out has no frame.
        p.push_clip(RectF { x: 0.0, y: l.at, ..view });
        l.draw_rows(p, &(l.at..l.at + view.h));
        let ring = p.take_ring();
        let accent = p.theme.accent;
        let frame = |p: &mut Painter, (r, q): (RectF, f32), c: Rgba| p.round_rect_stroke(r.inset(1.0), q - 1.0, 2.0, c);
        if let Some(r) = ring {
            frame(p, r, accent);
        }
        let (glow, ink) = (p.theme.glow(), p.theme.text);
        for (s, focus) in [(l.hover.clone(), false), (l.focus.clone(), true)] {
            let Some(s) = s.filter(|s| s.listed) else { continue };
            if focus { frame(p, (s.rect, s.radius), ink) } else { p.round_rect(s.rect, s.radius, glow) }
        }
        p.pop_clip();
        p.look_at(view.x, view.y - l.at);
        for (s, focus) in [(l.hover.clone(), false), (l.focus.clone(), true)] {
            let Some(s) = s.filter(|s| !s.listed && s.radius > 0.0) else { continue };
            if focus { frame(p, (s.rect, s.radius), ink) } else { p.round_rect(s.rect, s.radius, glow) }
        }
    });
}

fn bitmap(p: &Painter, w: u32, h: u32, px: &[u8]) -> ID2D1Bitmap1 {
    use windows::Win32::Graphics::Direct2D::Common::{D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
    use windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES1;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    let how = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, ..Default::default() };
    unsafe { p.ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * 4, &how) }.unwrap()
}

/// Made-up apps for the README: a name, a glyph and a colour.
const MADE_UP: [(&str, char, Rgba); 15] = [
    ("Files", '\u{E8B7}', Rgba(0xE8, 0xA8, 0x38, 0xFF)),
    ("Browser", '\u{E774}', Rgba(0x2F, 0x80, 0xED, 0xFF)),
    ("Mail", '\u{E715}', Rgba(0x35, 0x9C, 0xE8, 0xFF)),
    ("Photos", '\u{EB9F}', Rgba(0xE0, 0x5A, 0x8A, 0xFF)),
    ("Music", '\u{E8D6}', Rgba(0xE5, 0x4B, 0x4B, 0xFF)),
    ("Calendar", '\u{E787}', Rgba(0xE8, 0x74, 0x3B, 0xFF)),
    ("Notes", '\u{E70B}', Rgba(0xD9, 0xB4, 0x2C, 0xFF)),
    ("Calculator", '\u{E8EF}', Rgba(0x4C, 0x9F, 0x8A, 0xFF)),
    ("Terminal", '\u{E756}', Rgba(0x5A, 0x62, 0x70, 0xFF)),
    ("Camera", '\u{E722}', Rgba(0x8B, 0x5C, 0xE6, 0xFF)),
    ("Maps", '\u{E707}', Rgba(0x3A, 0xA6, 0x55, 0xFF)),
    ("Chat", '\u{E8BD}', Rgba(0x5B, 0x6E, 0xE8, 0xFF)),
    ("Games", '\u{E7FC}', Rgba(0x4F, 0xB0, 0x4A, 0xFF)),
    ("Paint", '\u{E790}', Rgba(0xD8, 0x55, 0xB5, 0xFF)),
    ("Weather", '\u{E706}', Rgba(0x3F, 0xB4, 0xD8, 0xFF)),
];

fn made_up(pins: usize) -> Launcher {
    let mut l = launcher(0);
    l.names = MADE_UP.iter().map(|(n, ..)| (n.to_string(), n.to_string())).collect();
    l.pins = MADE_UP[..pins].iter().map(|(n, ..)| n.to_string()).collect();
    let apps = MADE_UP.iter().map(|(n, ..)| AppItem { name: n.to_string(), id: n.to_string() }).chain([AppItem { name: "Journal".into(), id: "journal".into() }]).collect();
    let file = |n: &str, d: &str| Found { name: n.into(), detail: d.into(), target: Target::File(format!("D:\\{n}")) };
    l.search.filled(apps, Vec::<(String, ID2D1Bitmap1)>::new(), &[file("Holiday plan.docx", "D:\\Documents"), file("Budget.xlsx", "D:\\Documents"), file("Evening.mp3", "D:\\Music")]);
    l.order = apps::by_name(l.search.apps());
    l.documents = vec![Document { name: "A letter with quite a long name that has to be cut.pdf".into(), path: "D:\\Documents\\letter.pdf".into(), at: 1 }];
    l.account = Account { name: "Ada Lovelace".into() };
    l.opened(ROOM);
    l
}

/// NP_LANG: the pictures are in another language.
fn speak() {
    if let Some(l) = std::env::var("NP_LANG").ok().and_then(|c| crate::i18n::Lang::from_code(&c)) {
        crate::i18n::set(l);
    }
}

/// Start, results, nothing found, the keyboard's frame: with NP_THEME and NP_LANG.
#[test]
#[ignore = "pictures to look at"]
fn picture_start() {
    speak();
    picture("start-home", &mut sample(8), false, |_, _| {});
    let mut l = made_up(5);
    picture("start-made-up", &mut l, true, |l, _| l.hover = spot(l, StartAction::Pin("Browser".into())));
    let mut l = sample(14);
    l.arrow(Way::Down);
    l.arrow(Way::Right);
    l.at = 400.0;
    picture("start-scrolled", &mut l, false, |l, _| l.hover = spot(l, StartAction::Power));
    let mut l = sample(0);
    l.documents.clear();
    l.search.forget_all();
    l.lay();
    picture("start-empty", &mut l, false, |_, _| {});

    let mut l = sample(8);
    l.search.files_found(&["D:\\Papers\\Calculations\\cable plan with quite a long name for a file.pdf", "D:\\Photos\\Camping"]);
    typed(&mut l, "ca");
    picture("start-found", &mut l, false, |l, _| l.hover = Some(result(l, 2)));
    let mut l = made_up(5);
    l.search.offered(crate::search::Offers { commands: true, can: power::Can::default(), ..Default::default() });
    typed(&mut l, "cal");
    picture("start-found-made-up", &mut l, true, |l, _| l.hover = l.lines.last().and_then(|c| spot(l, StartAction::Cmd(*c))));
    // What is in the chosen file shows on the card.
    let mut l = sample(8);
    l.search.files_found(&["D:\\Photos\\Evening at the lake.png"]);
    typed(&mut l, "evening at");
    picture("start-look", &mut l, false, |l, p| l.look = Some(Look { of: "D:\\Photos\\Evening at the lake.png".into(), inside: true, picture: Some(shot::landscape(p, 400, 266, 0)) }));
    // Settings, commands, a sum, and only the web.
    let mut l = sample(8);
    l.search.offered(crate::search::Offers { commands: true, can: power::Can { sleep: true, standby: false, hibernate: true }, tabs: vec![crate::panels::PanelId::Clipboard, crate::panels::PanelId::Music], focus_ms: 1_500_000, ..Default::default() });
    for (name, text) in [("settings", if crate::i18n::current() == crate::i18n::Lang::Vi { "âm" } else { "so" }), ("sum", "12*7,5"), ("web", "how tall is the eiffel tower"), ("shut", "shut"), ("path", "D:\\nothing\\here")] {
        typed(&mut l, text);
        l.search.answered_now();
        picture(&format!("start-{name}"), &mut l, false, |_, _| {});
    }
}

/// Every sign of Windows' pages, to see that each is there.
#[test]
#[ignore = "pictures to look at"]
fn picture_start_signs() {
    speak();
    use crate::search::pages::{FOLDERS, PAGES, TOOLS};
    let all: Vec<_> = PAGES.iter().chain(TOOLS).chain(FOLDERS).collect();
    shot::take("start-signs", 900, (all.len().div_ceil(5) * 30) as u32, |p| {
        let ink = p.theme.text;
        for (i, page) in all.iter().enumerate() {
            let r = RectF { x: (i % 5) as f32 * 180.0, y: (i / 5) as f32 * 30.0, w: 176.0, h: 30.0 };
            p.icon(page.glyph, RectF { w: 30.0, ..r }, 16.0, ink);
            p.text(crate::i18n::tr(page.name), RectF { x: r.x + 32.0, w: r.w - 34.0, ..r }, &crate::ui::painter::TextStyle { size: 11.0, color: ink, ..Default::default() });
        }
    });
}

/// What opening Start over and over holds on to, in a window that is never shown.
/// Run: cargo test live_start_gives -- --ignored --nocapture
#[test]
#[ignore = "measures"]
fn live_start_gives_its_memory_back() {
    use crate::render::device::tests::memory;
    use crate::taskbar::flyout::{Flyout, FlyoutKind};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let (text, theme) = (TextCache::default(), crate::config::Theme::default());
    let pump = |ms: u64| {
        let until = Instant::now() + std::time::Duration::from_millis(ms);
        let mut m = MSG::default();
        while Instant::now() < until {
            while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&m) };
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    println!("at first: {}", memory());
    for k in 1..=12 {
        let own = dev.apart();
        let mut l = sample(12);
        let r = crate::layout::RectI { left: 0, top: 0, right: 1200, bottom: 1350 };
        let mut f = Flyout::roomy(&own, &theme, FlyoutKind::Start, r, r, 1.5).unwrap();
        for t in ["", "c", "ca", "cal", "calc", ""] {
            typed(&mut l, t);
            let (w, h) = l.size();
            let on = sheet::On { dev: &own, text: &text, theme: &theme, scale: 1.5 };
            l.show_on(f.glass(), &on, RectF { x: 0.0, y: 0.0, w: w * 1.5, h: h * 1.5 }).unwrap();
            pump(60);
        }
        drop(l);
        drop(f);
        if k % 4 == 0 {
            println!("after {k} openings: {}", memory());
        }
    }
    for k in 1..=crate::render::device::RESTS {
        dev.rest();
        pump(u64::from(crate::render::device::NEXT_REST_MS) / 2);
        println!("rested {k}: {}", memory());
    }
}
