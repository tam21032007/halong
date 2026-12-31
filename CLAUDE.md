# Notes for coding agents and contributors

A Dynamic Island at the top of the screen, a dock in the place of Windows'
taskbar, and a Start, a Search and an Alt+Tab of its own, for Windows 11 and 10.
One Rust program of about 5 MB: no framework, no web view.

**Halong** is two programs made into one: **PixelPerch** 1.4.2 (MIT) is the frame,
**Smooth** 0.6.0 (GPL-3.0) gives it its glass, its movement and some features.
Window classes, the mutex and messages still say PixelPerch, on purpose
([DECISIONS.md](docs/DECISIONS.md), "Names"). The whole is GPL-3.0-only ([NOTICE.md](NOTICE.md)).

- What was decided for the merged program: [docs/DECISIONS.md](docs/DECISIONS.md). Read it first.
- How each part works and what went wrong before: [docs/pixelperch-notes.md](docs/pixelperch-notes.md).
  Look up the chapter of what you change; it isn't repeated here.
- Glass and springs: [docs/smooth-design.md](docs/smooth-design.md).

Keep this file short and true: change it with what it describes.

## Commands

```powershell
cargo test --workspace --quiet          # all tests; about a minute
cargo test taskbar::layout              # some
cargo build --release                   # 1 to 4 minutes (LTO); target\release\halong.exe
$env:NP_WRITE_KEYS=1; cargo test keys_txt   # writes src\i18n\lang\keys.txt again
$env:NP_SHOTS='D:\shots'; cargo test picture_ -- --ignored --skip live_   # draws parts into raw pictures; NP_THEME=light, NP_LANG=vi
$env:NP_HOME='D:\try'; .\halong.exe      # a second copy with its own data (src\trial.rs)
.\halong.exe --quit                  # ends the running copy; --restore: Windows' taskbar, when nothing else brings it back
```

- Rust 2024, `windows` 0.101 (vectors have lower-case x, y), MSVC. The crates are 2021.
- `#[ignore]`d tests touch the real PC. Only those called `picture_...` are safe to run.
- `NP_HOME`: nothing goes to the registry, no keys are taken, the dock is only drawn over the taskbar.
  It must be a whole path; with `try` or `.\try` the program ends at once.
- `scripts\release.ps1` makes a release of Halong: tests, the setup and its signature; with `-Publish` it goes to GitHub.
  `store.ps1` stops at once: it belongs to the original project.

## Where things are

| Folder | What is in it |
|---|---|
| `src/app.rs`, `src/app/` | the one `App`; `closed` (the closed island), `home` (Home, which lends from other tabs), `edge` (over the screen's edge and back), `desk` (what the dock opens: Home, quick settings, small panels), `picked` (answers of menus), `song` (its music, and how it answers the pointer), `alerts` (popups), `keys`, `shot`, `limits`, `widgets` (timer, weather), `readers` |
| `src/layout.rs`, `presence.rs`, `monitors.rs` | the island's sizes, when it hides, which screen |
| `src/access/` | screen readers: `names` makes the list from what was drawn, `provider` gives it to Windows; `app/readers`, `taskbar/said` and `View::places` say what is there |
| `src/window/`, `ui/` | overlay window, tray, hooks; painter, hits, fields, `focus` (the ring, and where Tab and the arrows go); `parts` (buttons, switches, sliders, pickers: the only ones), `room` (sharing out a rectangle), `menu` (the one menu of the whole program) |
| `src/render/` | the compositor: `glass`, `liquid` (the lively kind, with light on its edge), `wall` (glass that shows the desktop's picture), `stage` (the window the glass is in), `spring`, `island` (one piece of glass), `page` (what is on it), `marks` (ring, caret, switches, soft ends), `list` (scrolls by itself), `segments` (the dock's islands), `outline` (where a window will land), `hopper` (icons off the ground), `dots` (under running apps), `lens` (icons that grow under the pointer), `play` (the wave, titles passing by, light of a click), `flight` (a screenshot on its way into the island, and what hangs on the pointer) |
| `src/music/`, `search/`, `ai/`, `calendar/`, `todo/`, `notes/`, `widgets/`, `wallpaper/`, `tools/`, `shelf/`, `taskmgr/`, `screentime/`, `clipboard/`, `notifications/`, `controls/` | one for each tab; `tall` in them is the same as a panel above the dock (`Panel::draw_tall`) |
| `src/search/` | besides the tab: `words` (short words, addresses, the timer, commands), `steam`, `calc`; `Offers` is what can be found besides apps and files |
| `src/controls/` | quick settings: `quick` (above the dock), `panel` (the tab), `pages` and `rows` (what is behind a tile, for both), `tiles`, `service` (the one thread that asks Windows) |
| `src/clipboard/`, `src/tools/` | also: `reader` (the thread that reads what was copied), `paste` (waits for the window); `waiting` and `seen` (the screenshot on the island, and those of other tools), `sketch` and `board` (drawing on a picture) |
| `src/ai/` | besides the tiles: what is left of the AI plans: `read` (files), `own` (addresses), `limits` (the one thread, and the words), `cards`, `claude_line` (Claude Code's status line) |
| `src/popups/`, `preview/`, `switcher/` | short popups, the important ones first (`PopupKind::rank`); Space on a file; Alt+Tab, and all windows at once (`grid`; `touchpad`: the swipe for it) |
| `src/widgets/` | also: `timer` (one for the whole program, focus too), `weather` (one thread for tab, dock and island), `github` |
| `src/taskbar/` | the dock: `layout` (which cells share an island), `islands` (Smooth's look), `gauges`, `grow` (the window of a panel that grows out of an island), `tip` (names under the pointer), `clicks` (where the button of the mouse went down), `hover` (what a pointer at rest is on when the dock changes under it), `spring` (icons that move), `touch` (light at the edge), `haul` and `landing` (a window pulled out by its preview), `follow` (what Windows tells of windows, taken in whole and drawn once), `passing` (the keyboard for what was started); `launcher/` is Start, which is Search too (`layout` says where everything is, `draw` paints it, `sheet` puts it on the glass, `menus`, `host` opens it), `tray/` the icons by the clock |
| `src/settings/` | the Settings window: `pages` (every row there is), `model` (what a row can be), `view` (draws it), `window` (mouse, keys, writing); rows that draw themselves are in `more/` (`Block`) |
| `src/calendar/typed.rs` | dates and times typed in other languages; the words are in `crates/core/src/lang`, how they go together in its `quickadd` |
| `src/sqlite.rs` | reading other programs' databases with Windows' own SQLite |
| `src/config/`, `events.rs` | every setting; `shades` (the colours there are); what threads tell the UI thread |
| `src/home/` | the first tab, and what grows out of the dock's clock: it has no data, other tabs draw their part (`Panel::draw_home`) and do what is clicked (`home::owner`) |
| `src/welcome.rs`, `src/window/sheet.rs` | the first start; a small window that is a sheet of glass, for that and the setup |
| `src/i18n/` | the words in 14 languages |
| `src/setup/`, `update/`, `trial.rs` | installing, identity, a running Smooth and its settings (`smooth`, `takeover`), updates (from GitHub, signed), `NP_HOME` |
| `src/crash.rs`, `leave.rs` | the note about a crash, `data\crash.txt`; the very end of the program |
| `crates/motion` | Smooth's springs (MIT or Apache-2.0) |
| `crates/core` | Smooth's logic without Windows: AI limits, agents, notifications, codes, typed dates |

Every file starts with a `//!` comment saying what it is for. One taken over from
Smooth has the line `//! From Smooth (GPL-3.0-only), changed since.`

## Rules

- **One UI thread, one `App`, one `Host` for the dock.** Slow work goes on `net::spawn` and answers with an `AppEvent`.
- **Re-entrancy.** Menus, drags and COM calls pump messages while `App` or `Host` is borrowed. For the dock they
  wait as `Deferred` (`taskbar::route`); posted messages to the island are lost then, so send an `AppEvent`. Never borrow twice.
- **A panic ends the program** (`panic = "abort"`): no `unwrap` on what can fail while it runs. Errors go to `log::debug`.
- **Windows' taskbar can always be brought back**: the note in `data\taskbar-hidden.txt` is written before it is hidden, and goes
  only once it is really back. Never change that order. Explorer is asked through `explorer::asked`, never by the UI thread itself.
- **Movement** comes from `render/spring.rs` only, with no constants of one's own. The compositor moves things; nothing is drawn frame by frame.
- **Colours** come from the `Theme` functions in `config/shades.rs`, never from `theme.text` with some alpha: on light glass that is a grey smudge.
- **Memory.** The peak counts. No Direct2D gradients or layers; small icons on one sheet; shell icons through `icon_helper`; what
  comes and goes on `RenderDevice::apart`. A tab costs nothing while closed (the clipboard keeps the few pictures Home begins with).
- **Nothing runs while idle, nothing goes online unasked.** What reads something in the background is off at first (the dock's load and AI plans aside).
  What is read only for the dock asks `taskbar::shows`; the bars listen to the music only while they can be seen.
- **Words.** English is the key: `tr("...")`, `trf("...{}", &[..])`, `k!("...")`, always a literal, in `src/` only. Every new one needs a line
  in all 13 files of `src/i18n/lang` (or in `lang/more/<group>/<code>.txt`, which the build joins), then `keys.txt` written again.
- **Config.** Every key has a default in `src/config/mod.rs`, unknown ones are reported. Settings changes single keys of the text (`settings/edit.rs`).
  A row comes with its feature. Files in `data\` go through `kept.rs`.
- **Decisions are pure functions with tests**; the Win32 part stays thin. Test names are sentences.
- **Never print, log or draw** what is on somebody's PC: clipboard, titles, messages, names, keys.
- **ARM64 and Windows 10** stay possible: ask `winver::is_11()`, give new glyphs a look in `old_glyph` (`ui/painter.rs`).
- Short, plain English comments that say *why*. Keep a file's line endings. Commits: `feat:`, `fix:`, `docs:`, `test:`, `chore:`, `refactor:`, `build:`.

## Pitfalls, one line each

- A composition property set plainly is ignored while a spring runs on it: `at_once2`/`at_once3` (`render/island.rs`).
- Smooth has a `Shell_TrayWnd` too: take Windows' from `explorer::explorer_main_tray`, never with `FindWindowW`.
- Our own `Shell_TrayWnd` comes first, so what is meant for Explorer's (app bars, Show desktop) goes through `tray::host::aside`,
  each message for itself.
- What Windows tells the dock goes to its first bar: after making bars anew, `report_to_first_bar`.
- Bring windows forward from the dock with `Host::bring`, not `winwatch::activate`; an administrator's take no message from us.
- A thread in a `thread_local!` must be stopped in `App::drop`, with `keyhook::finish`: a plain join panics while the process ends.
- A key of Windows' goes into the table in `taskbar/numkeys.rs`, never into a hook of its own: one that swallows a letter pressed with Win
  must know the Windows key too, or letting go of it opens Start. A key that stands in for it (`taskbar/standin.rs`) never holds it down.
- `MonitorInfo::scale` has `[general] size` in it. For another program's window, or anything Windows measures, take `monitors::own_scale`.
- Our keyboard hooks aren't called while we listen for Caps Lock and one of our windows has the keyboard (`listens_for_caps`).
- While a page is open at the dock its tab's window is the panel's, not the island's: run a tab with `App::with_panel`, which knows, never with the island's `HWND`.
- The room in the dock's row belongs to one at a time: give it back with `Bar::take_back`, or a panel that closes late takes it from the next one.
- Timer and message numbers are written down: `app.rs`, `taskbar/mod.rs`, `events.rs`. Two tests look for doubles.
- `WM_CLOSE` isn't "quit", `WM_APP_QUIT` is. A running exe can be renamed, not deleted.
- A formula (expression animation) started inside a scoped batch never ends, and so neither does the batch.
- The caret and the ring aren't drawn, nor switches after `Painter::keep_switches`: the painter only says where, and whoever owns the drawing hands them to the compositor (`App::show_marks`).
- Text on a surface sits at whole pixels, or it shakes; it is centred in its rectangle, so give it only the height it needs.
- The Settings window's state is lent only by `run` and `with_win`.
- Glass needs Windows 11 and "Transparency effects"; without them a denser tint is used (`render::blur_behind`).
- `Lang::file` is the joined text: a line number in a test's message counts from the main file on.
- The words of notifications are read from Windows' own list (`notifications/database.rs`): the official calls for them can end the program
  on some builds, which nothing can catch, so they are only used through `official::guarded`.
- A notification is named by its `Key` (`notifications/store.rs`), never by its number: Windows may give that to another one.
- A sign without words needs a name for screen readers: `access/names.rs`, or `Painter::call` where it is drawn. What is typed in a
  password box (`Field::secret`) is never logged, copied or told; of a `ControlAction` that fails only its kind is logged. A tab's test for it: `names::check::read`.
- One box of the island can take the keyboard over from another: ask `field::before` for the window that had it before, not the box.
- A window that takes the keyboard as it shows (`Grown::show`) asks `Keyboard::remember` first: after a click it is in front at once.
- A question to Explorer that isn't answered in time is no answer, not "there is none" (`explorer::windows_side`); the late one still comes.
- `launcher::power::run` and `launcher::uninstall::start` panic in tests, so that none ever turns off the PC or takes an app off it.
- A console program started from a test needs `CREATE_NO_WINDOW`.
- Two compositor tests in a row crash when COM ends between them: start them with `ui_thread`, which keeps it.
- The program ends through `leave::now` only: a plain end lets the graphics driver say goodbye, which can hang for ever.
