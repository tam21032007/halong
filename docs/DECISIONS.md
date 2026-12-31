# What was decided for the merged program

One repository and one program out of PixelPerch 1.4.2 (MIT, the frame) and
Smooth 0.6.0 (GPL-3.0). This decides when the two originals, or their notes,
disagree.

## What the user asked for

1. One program instead of two; where both do the same thing, one version stays.
2. The frame of PixelPerch, with **Smooth's glass and Smooth's animation everywhere**. Smooth's movement is
   clearly nicer. When in doubt about how something moves, do what Smooth does.
3. The bar at the bottom keeps **Smooth's look: separate glass islands** (apps | processor with a small
   chart | memory with a ring | network, sound, battery, date and time | ring for AI plan limits), as in
   Smooth, not one continuous slab.
4. **Music lives in the Dynamic Island at the top**, not on the bar: cover, title passing by when it is
   too long, artist, moving sound wave.
5. The PC must not be strained, by the program or by building it.

So these are the defaults, each of which can be changed in Settings:

- `[taskbar] shape = "islands"`, with `memory`, `cpu`, `limits` and `clock` on. The dock itself is off until it is switched on;
  on a new start the first window does that.
- `[island] shape = "floating"`, to match the glass islands, and `music_title = true`. Over a maximised window the island is a thin
  line, and shows each new song for five seconds (`dodge = "briefly"`): a browser's tabs lie right under it. It can stay too.
- The glass is as dense as Smooth's: 62 % dark, 76 % light.
- `[general] glass = "live"`, which is Smooth's frosted glass. `"liquid"` is there for who likes that of phones better. `"wallpaper"` shows
  the desktop's picture, blurred once, whatever lies between, and costs the graphics card least; `"solid"` is the tint alone.
- Everything else that reads something in the background is off until it is asked for: disk, weather, screen
  time and the camera's sign on the dock, the microphone's and camera's sign on the island, news of agents, GitHub.

## What was decided while joining it

- **Islands are one window, one drawing and several pieces of glass.** So Win+D and the order of windows stay as they were in PixelPerch.
  Down a side, and with the shapes "island" and "notch", it is one piece.
- **The glass is in a window of its own, which only shows** (`render/stage.rs`): so its shadow reaches as far as Smooth's (34 DIP) and no
  click is lost to it. It lies right under the window that takes the clicks, and goes everywhere with it.
- **Liquid glass is pictures, not a shader** (`render/liquid.rs`): the compositor has no effect that bends what is behind a window. The
  backdrop stays smoothly blurred across the whole glass and runs through a single Direct2D colour matrix that lifts vibrancy while keeping
  white windows dark enough under dark glass and dark windows bright enough under light glass; two nine-grid rim pictures catch diagonal
  Fresnel light and mix by where the pointer is. They are made once for each corner and stretched in the middle, so nothing is drawn while
  anything moves. Windows doesn't list that effect among those it promises: where it can't be made the glass is the frosted one, as the
  tint alone is too thin for words. Without a blur (Windows 10, no transparency effects) it is the denser tint, as all glass.
- **One set of parts** (`ui/parts.rs`), in the shades of `config/shades.rs`: white or black, more or less of it, never the colour of the words.
  They are Smooth's, but for the switch, which is that of a Mac or an iPhone as the user asked: filled with the accent or empty, and a white
  knob with a hint of a shadow.
- **What blinks, glides or slides over belongs to the compositor** (`render/marks.rs`, `render/list.rs`): the caret, the ring around what is
  chosen, switches, lists and their soft ends. So nothing is drawn again for them, and the light under the pointer lies on top of all of it.
- **Where the user's own choice differs from Smooth's default, it stays**: the dock hides over a maximised window (`autohide`), the "^" with its
  icons is there (`tray_arrow`), a new song shows briefly, the processor and the memory share an island, a message is said once.
- **`[taskbar] start_opens` is for Start and Search alike**, as they become one panel. `search_opens` may still stand in the file.
- **Short of room, gauges go before apps do**, those furthest from the apps first, until four apps fit.
- **While Smooth runs, the dock waits**, and so does our own Alt+Tab: one program at a time can stand in for Windows' taskbar. Smooth is
  asked to end only by a button; its settings are read only by another one, and never changed. Only what something here reads is taken
  over (a test says so). Whether the taskbar is Smooth's says its note, not that it runs.
- **On islands the microphone's sign shows only while it is muted or in use**, and the keyboard language on one line. On one long dock the
  microphone stays a button.
- **What belongs to the dock opens at the dock** (`taskbar/grow.rs`, `app/desk.rs`): quick settings and Home are the island of the signs itself, which
  turns into them while the others make room; the small panels of the gauges float above theirs. Down a side, on one long dock and with
  `[taskbar] panels = "float"` everything floats. What is on them belongs to the island's tabs, so nothing is read twice.
- **Start stands beside the apps** where panels grow, out of its mark, and the other islands make way (`launcher::host`, `Who::Guest`). It floats
  over its button where the apps and 640 DIP don't fit side by side.
- **Home at the dock has no music**: that is on the island, where the user wanted it.
- **A click on an app brings a window at once** and the next click the one that was longest away, so clicking goes round all of them. Only a
  single window goes down. `[taskbar] several = "choose"` has the list.
- **A button of the dock is clicked only when it is pressed and let go of**, whichever button of the mouse it is, in the list of more apps too. A hand
  that slips onto the neighbour does nothing, and what is open stays open.
- **A double click on an app that isn't running starts it once.** Two clicks apart from each other are two, and an app that runs takes each as before.
- **Esc puts back what is dragged along the dock**, and so does anything that takes the pointer away. Only letting go of the button keeps the new order,
  and only on the right side of the line between pinned apps and the others: nothing is pinned by dragging it along.
- **There is one menu for the whole program** (`ui/menu.rs`), Smooth's. It takes no keyboard from what lies below it, and its answer comes as
  `AppEvent::Picked`. One pair of functions says what leaves this PC (`power_lines`, `power_of`), so that no line can mean another.
- **A called dock stays while the pointer is on it, within 8 DIP around it or in the gap to its edge**, as long as the dock and no further: right
  above it apps have what one types into. It stays while something of it is dragged and while anything it opened is open, too. It is looked for
  every 250 ms and goes when two looks in a row find it left, a quarter to half a second later; one that finds a button of the mouse held down
  elsewhere sends it away at once.
  One that is away comes out before Start opens on it, by a key too, and goes again as soon as Start is back in its mark.
- **Size and Icon size both change the islands' glass**, which grows with the icons. So neither slider has steps that do nothing.
- **A hop is as high as Smooth's**, higher under the pointer. The dock's window has the room for it; what is kept free of maximised
  windows doesn't grow.
- **The guard is nobody's child** and may start the program again, but only after a crash, and only one that had run for a minute.
- **A message is said once** (`notifications/banner.rs`, `[notifications] once`). Windows' banner is moved off the screens while the island shows
  the same, and given back when the island doesn't. No setting of Windows is changed. PixelPerch had declined that (#24); two at a time
  were too much for the person who uses this one. Windows 11 only.
- **Where it isn't certain whose banner it is, Windows gets it back** (`notifications/whose.rs`), after 1.3 seconds: a message said twice is
  better than one that is lost. So of two that come at the very same time both may be said twice. A login code that is seen in Windows' own
  banner gets no popup here; it can be copied in the tab and on the closed island.
- **Windows' banner stays away while the island is open too** (2.0.7): the message is counted on the bell at once and said as the island closes
  (`popups::Later`: for two minutes, the last four). Before, it was Windows' to say, and the person who uses this one saw it every time they were
  at the music. And a website's message that asks to stay until it was seen (Chrome makes a "reminder" of it) is said like any other: only what
  can be put off or has something to choose is left to Windows (`toast::wants_answer`).
- **A click on a message goes to the chat it is about where that is certain to be safe** (`notifications/activator.rs`): its own address, or,
  for a program that Electron has registered for it, the name it gave the message, passed to that program alone and never as a command.
  Any other app only comes to the front.
- **A message whose words change is said once too**: its row and its popup change where they are, and none comes anew (`PopupQueue::revise`).
- **Notifications are read from Windows' own list**, which needs no package and no administrator. The official calls for their words can
  end the program on some builds: they are the last resort, and a build that died of them isn't asked again.
- **The closed island says one thing at a time**, the first there is: the music that plays, a login code or the next event, the timer,
  agents that wait, a paused song (for ten minutes), a greeting or the time. The timer needs little room and stands beside the first two.
  It is as wide as what it says; with lyrics it keeps its full width, as a line comes every few seconds.
- **One thing melts into the next** (`App::turn_to`): the glass springs to its new size while the old page goes out at its place and the new
  one comes in. There is never an empty island.
- **The time to point at the island is the one that was chosen**, 150 ms at first: at 400 it seemed to do nothing. As a thin line it is as wide as the pill
  for the pointer. While a window is being moved it is the line, and leaves the upper edge to the places Windows offers there; a pointer with a button
  held down opens nothing, nor calls the dock.
- **The island opens on Home**, and as large as the open tab wants, down to the dock at most (also to one that hides itself). Home has no data:
  each part is another tab's, and one whose tab is off isn't there.
- **A click on the closed pill opens it, and the wheel over it turns the volume**, whether pointing opens it or not. Only the thin line lets clicks
  through. A message is no longer opened by pointing at it: it stays while somebody points at it, and has a cross.
- **For a game in full screen the island is gone at once**, for anything else it goes over the edge. Games are what Windows, Steam's folder and
  `[island] games` say.
- **A twin of the island on every other screen isn't made**: `[general] follow = "all"` is read and does what `"follow"` does.
- **Popups**: what answers a key just pressed comes first, then a login code (both before a popup that already shows), then what has its
  time (timers, reminders), then what others say. A message that was interrupted comes back for the rest of its time.
- **What is left of the AI plans is read once a minute, only while the dock shows it or the AI tab is open.** So there are no warnings while
  nobody looks. The files of other programs are only read; Claude Code's status line is changed only by a button, and put back by another.
- **The AI tab has the limits above its tiles**, on one page. No page of details behind it. At first it shows Claude, ChatGPT and Gemini
  only: fourteen were too many for the person who uses it (`ai::hidden_at_first`).
- **T3 Code's agents are read from its database every two seconds, but only once that is switched on**, and only when the file has
  changed. Those that wait, failed or are at work stand on top of the AI tab, what is done isn't listed. No pill "agents at work".
- **A new Wi-Fi network is joined in the island**, with a page of its own for the password: the list would move under what is typed.
  Windows keeps the password; one that turns out wrong goes again after 15 seconds. Networks of companies still open Windows' list.
- **The power modes stand side by side above the plans**, on the page behind the Power tile, with Energy saver as a switch beside its name.
- **Quick settings are one thing in two shapes** (`controls`): the island's tab, and the panel above the dock with Smooth's measures. State, thread
  and actions are the same. What Smooth has no tile for is on the second page of small ones. The brightness above the dock is that of
  the screen it opened on only, in the tab that of any screen.
- **The panels above the dock are drawn by the tabs they belong to** (`Panel::draw_tall`), so what they know is read once, and only while one of
  both shows.
- **The weather's signs are Windows' own coloured ones**, as in Smooth. On light glass they get a thin dark line around them, or clouds
  would be white on white.
- **A small tile has a short name** ("Yên tĩnh", "Máy bay"); screen readers and the page behind it say the whole one.
- **A typeface of one's own** (`[general] font`) is written as large as makes its small letters as high as those of Windows' font, within a tenth:
  rows have fixed heights. One that isn't on this PC is passed over.
- **Pictures of this PC are shown to Windows where they are**, without a copy. Of the day they come only from one's own folders, or if
  there is nothing in them, from Windows' pictures.
- **Screen readers get a list made from the drawing**, only while one runs or asks, and press things by a click at their place. The
  keyboard is where the ring is. What has no such list yet (Alt+Tab, the tray icons with Win+B) is only said as it is chosen.
- **On an island 34 DIP high the artist stands beside the title**, from 38 DIP on under it, as in Smooth's pill of 46.
- **One hook takes Windows' keys, one table says which** (`taskbar/numkeys.rs`). Win+A, Win+N and Win+Ctrl+V open at the dock while that is
  out, else on the island, and so work without a dock too; Win+V is the island's and Win+B the dock's. Where the island can't open (a
  fullscreen app, paused, the tab off) the key isn't taken at all, so Windows gets the real one. Win and the comma are Settings', as on a Mac.
  Win+T is off at first: it is Windows' own, and whoever turns it on wants the keyboard on the dock. The hook takes nothing else for it.
- **A key can stand in for a broken Windows key** (`[keys] win_from`, `taskbar/standin.rs`), off at first. It never holds the Windows key down
  for Windows, but presses each shortcut whole: over an administrator's window its letting go isn't seen, and a key stuck like that would
  turn all typing into shortcuts. The price: what needs the Windows key held (choosing with Win+Space and going on) isn't possible.
- **An island opened with a key has the keyboard** until it is closed, and stays open meanwhile; one opened with the mouse doesn't take it.
- **In the clipboard's list one is always chosen**, with a frame in the accent colour and a closer look beside the list. Pointing chooses nothing, a click
  pastes, a right click chooses it and has all that can be done. Tab, the arrows and the menu key are the list's own (`Panel::own_keys`). What is chosen goes into the window that had the keyboard before the island did, whichever box or key took it from there.
- **There is one list of tray icons for the keyboard**: the "^" flyout with all of them (`traybar::on_tray_key`), or without a "^" their page in
  quick settings.
- **Alt+Tab stays a row, not Smooth's grid**: a digit or a few letters get to a far window. No typing program works while Alt is held, so
  Telex and VNI ("tieengs", "tie6ng1") are read as such only when nothing fits the letters as they stand.
- **All windows at once are a grid** (`switcher/grid.rs`, 2.0.6), with a key of its own (Ctrl+Alt+W). It is asked for with three fingers up on a
  touchpad: Windows presses the key for that swipe, as its settings offer it (Touchpad, Advanced gestures). To come before its
  Task View was tried and is no good: nobody gets in front of that while it is open, and closed the moment it comes it is still seen for
  0.4 s. Win+Tab stays Windows', who alone has the virtual desktops.
- **The program makes that setting of Windows by itself** (`switcher/touchpad.rs`, 2.0.7), as nobody would find it. It is the one setting of
  Windows changed without being asked, so: only where the swipe opens Task View, never over somebody's own choice; what was there is noted
  first and comes back when the program ends, crashes or is removed; what is changed in Windows meanwhile is left alone. Explorer is told by
  an interface that isn't documented; where that fails nothing is changed.
- **Alt+Tab's windows come from where they are and go back there** (`switcher/scene.rs`, one pure function of time for the screen and the
  films). From three windows on the row is a ring, not from six: held down, Tab made a short row shake between its ends.
- **One size is one number**: it is in `MonitorInfo::scale`. It grows less where a screen would have no room for the open island. Windows of
  other programs know nothing of it (`monitors::own_scale`).
- **Who stands in whose place**: Start and Search are one panel, Smooth's, and Win+S opens it too. Alt+Tab is a row of cards of our own. Settings, the
  setup and the first start are sheets of the same glass (`window/sheet.rs`), without a frame of Windows'. "Windows' own" and "Its own" are the
  words for the choice, on every page of Settings.
- **Settings has one page for one thing**: everything about both Start and Search on one, every key on another, with the keys that are off
  drawn faint. A row that means nothing just now isn't there (`Row::only`), and each key of config.toml has a row or stands on the
  list of those that have none on purpose (`settings/pages.rs`, tests).
- **Reset gives what a first start gives** somebody who only presses Continue (`settings/more/reset.rs`): the dock is on, the first window stays away.
  What people made or can't do without stays, and no data go: so clipboard and screen time are never kept for less than they are now.
- **A slider is tried before it is written** (`AppEvent::TryConfig`): the program shows its value every 30 ms, config.toml is written once, when it
  is let go. No other row does that: one press is one write. The three that have the dock made anew (its size, its gap, the icons' size) are
  shown once the hand has rested for a moment.
- **Names of days and months are in the chosen language, all else as Windows has it** (`calendar/dates.rs`, `taskbar/clock.rs`: nothing else
  asks Windows for a date or a time). In Vietnamese months are numbers, and who never chose a language keeps their own region's words.
- **The first start asks three things and is then over** (`welcome.rs`), however it is closed. Who has a config.toml already never sees it.
  It switches the dock on as it opens (never where there are settings already), so whoever only presses Continue has what it tells of. With
  the dock switched off on its last page nothing there, nor in Settings, says any more that the Windows key opens our Start.
- **The keyboard goes back to the last window that stays** (`winwatch::had_keyboard`): not to Start, a panel or a menu that was open in between,
  but to Settings, which can be typed into. What is chosen among what was copied goes there too.
- **The colour of the album's cover is for what lies on the glass** (`[music] cover_colour`). Settings that got `tint = true` from Smooth's, where
  it means just that, are put right once (`setup/takeover.rs`, `mend`).
- **Czech, Hungarian, Italian and Polish wait** until no words change any more: every language has to have all of them, or its test fails.
- **A right click on a tray icon stays its app's**; with Shift it opens our menu, which moves the icon or ends its program, as in Smooth.
- **An app hidden from the dock still shows while it calls**, until it was seen. Settings lists the hidden ones; Win+1 to 9 pass them over.
- **An own icon is kept as the path of the file that was picked**; if that is gone the app has its usual icon again. Of a large picture, or one on the
  network, a small copy in `data\icons` is kept instead: the dock reads it while it draws.
- **"Restart Explorer" in the dock's own menu asks first**: it closes every folder that is open.
- **In Search nothing leaves the PC by accident.** What may be ordinary words ("so sánh giá" where Vietnamese is shown) or a file ("main.rs") is
  offered as a page below the web row, and has to be gone to like that one. Restarting, shutting down and signing out want to be asked for twice; a held Enter
  or a double click is once.
- **Letters can be left out of apps' names only.** Among files and settings pages every short word would find something.
- **An app is uninstalled only after a question**, and only when it is certain which uninstaller is its own; else Windows' own list opens.
  Gone, it leaves the dock, Start and Search, and with it go its own icon and that it was hidden.
- **Start and Search are one sheet of glass** for the Windows key, Ctrl+Esc, Win+S, Win+Q, the Start button and the magnifier. The Windows key closes
  whatever of ours is open on that screen; Win+S means Start. The settings' switch is one too (`start_opens`).
- **What was opened here and elsewhere stands under one heading in Start.** Only the first can be taken off the list: the others are Windows'.
- **Where a game lets Windows take no keys from us, Windows isn't told of the Windows key at all**, and Win+E, R, D, M, L, I, P, G, Shift+S, up and
  down are done here. Snapping to a side isn't: nobody but Windows can do it.
- **A screenshot is drawn on in a window of our own** (`tools/board`), not in the Snipping Tool as in Smooth: it isn't on every PC, and newer
  versions take files in ways that change. The original is never written over. What isn't saved when the program ends is kept beside it.
- **Screenshots of other tools are kept in the clipboard's list** while they are to wait on the island, though Windows may save them too: a
  file is needed to be dragged. With `[screenshots] wait = false` they are left out as before (#22).
- **A picture another program marks as private isn't kept**: text is, encrypted, but a picture would be a file everybody can open.
- **A login code is in the clipboard's list** until the program ends. It is never written down, unless somebody pins it.
- **What is dragged out of the program hangs on the pointer in a window of ours** (`render/flight.rs`), not as Windows' drag picture: so it can swing.
- **There is one timer, for the whole program** (`widgets::timer`), kept in `data\timer.json` while it runs. A time of focus is one too:
  messages of others wait in their tab, and Windows' Do Not Disturb is on. It is switched off again only when it was switched on here,
  also at the end of the program and after a crash. Search starts and stops both whether the Widgets tab is on or not. One
  that gives way to another is told, and a paused focus goes on instead. While it is quiet, Windows' banners are left where they are
  (`notifications/banner.rs`).
- **Focus has the tile of live captions in Quick Controls**, which has two full pages; live captions are on the page behind Accessibility.
- **The weather is asked for by one thread for all who show it** (`weather::want`), and by nobody while nobody does.
- **What is typed is read in the language on the screen and in those of the keyboards**, beside English; whoever understands more of it
  counts. A text with Vietnamese letters is never read as English: "may" sews there, it is no month. Vietnamese is understood without
  its marks too. An hour without "sáng" or "chiều" is the next one there is, a small length behind "sau" ("sau 2h") is from now on, and
  a larger one ("sau 17h") the time of day. Nothing repeats: "mỗi thứ hai" is the next Monday, and the title goes on saying it.
  From "3h đến 5h" and "28-30/12" the beginning counts. Its letters are enough to know Vietnamese on a PC that is set to English.

## Names

The program has one name, **Halong** (2026-12-29; after Hạ Long Bay, water full of small islands): what is shown, the package and
the exe (`halong.exe`), the setup, the folder, its entries in Windows and the signed identity package for notifications
(`Halong.Personal`). It is written like that in every language. In code it is `crate::NAME`, in lower case `CARGO_PKG_NAME`; texts have it
written out. Version 2.0.0. No star question, no sponsor, video or Discord links of the original projects. Credits
stay in `LICENSE`, `LICENSES/` and `NOTICE.md`, and on the page about the program.

What follows from that:

- **What nobody sees keeps the old name**: window classes (`PixelPerchOverlay`, `PixelPerchBar`, ...), the mutex, messages and the
  clipboard's own format. PixelPerch 1.4.2 has the same ones, and that is why they stay: through them the setup finds a PixelPerch that is
  running and closes it, and of the two the one that starts second ends. They can't both stand in for Windows' taskbar. The number of
  `WM_APP_QUIT` belongs to it as well (a test in `setup/install.rs` says so).
- **An installed PixelPerch is another program.** Its folder, its entry in the list of apps, its entry at sign-in, its link, its package and
  certificate are never taken over or removed, nor are its settings read. If it is to start with Windows too, whichever starts first
  stays: who wants Halong switches that off there, or uninstalls it.
- **What was written under the old name is still read**: "pixelperch" in config.toml (`Opens`), a backup `*.pixelperch`, the copy of Claude Code's settings.
- **Another package has another certificate**, so Windows asks for an administrator once more. The words an update's key signs
  (`update/offer.rs`) keep the old name: they belong to the original's key, which goes when this program gets one.
- **Updates come from `tam21032007/halong` only** (`update::FEED`), and only with the signature of this program's own key; its private half lies outside
  the repository, and whoever loses it can't update installed copies any more. They are fetched by themselves and installed at a click. The original
  project's page must never be asked: it would put the original program in this one's place.
- To try things beside an installed copy, use `NP_HOME` (`src/trial.rs`).
- The MIT licence of PixelPerch allows this; what is changed here can't go back there under MIT.

## Code

- Rust 2024, `windows` 0.101 (vectors have lower-case x, y; Smooth's 0.62 has X, Y). Short plain-English comments
  that say why, pure functions for decisions with tests, thin Win32 parts, errors to `log::debug`.
- A panic ends the program: no unwrap on anything that can fail at run time, no nested borrow of the dock's `Host`.
- One UI thread; slow work on `net::spawn`, answers as `AppEvent` through `EventSender`.
- Every file taken over starts with its `//!` description and the line `//! From Smooth (GPL-3.0-only), changed since.`
- New texts are literal English in `tr("...")` or `k!("...")`, translated in all 13 languages.
- Movement: springs from `render/spring.rs` (`crates/motion`) only. No new constants for damping or period.
- `crates/core` holds only what is used from Smooth's core, and needs neither `toml` nor other crates of Smooth. `serde_json`
  keeps the order of keys (`preserve_order`), because Claude Code's settings file is changed without shuffling it.
- Parts that were worked on at the same time have a file each: `src/app/`, `src/settings/more/`, `src/i18n/lang/more/`.

## Kept out

Decided while the two were compared; the originals' own lists of declined features do not bind this repository.

- A pill on every screen: there is one island, and it follows the pointer or stays on a chosen screen.
- Icons coming in one after the other within an island as the dock comes over the edge: the island comes as one. Afterwards icons, dots
  and Start's mark move by themselves, as in Smooth.
- Going back to an older version by itself, a copy for the Microsoft Store.
