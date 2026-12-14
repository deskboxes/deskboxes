# Deskboxes — Phase 1 report

Date: 2026-11-19. Unattended run after Step 0, on the developer's PC.

**Labels.** VERIFIED means it was run and observed, on this PC, by the named check. UNVERIFIED
means it is implemented or claimed but was not run and observed. Every number below was measured
in this run; the raw data is in `docs/perf/perf-release.json` and `docs/fidelity/`.

Related documents:
- `docs/ARCHITECTURE.md`: the design; §15 lists where Phase 1 differs from it
- `TESTING.md`: the automated checks and the manual checklist (B.11 is for the end user's PC)
- `THIRD_PARTY_NOTICES.md`: licenses

## 1. Summary

The proof build works end to end on a 1,000-item fixture and, in short restored runs, on the real
desktop:
- the context menu is built at run time from this PC's own registrations and matches Windows'
  menu in 23 of 24 recorded cases
- first paint comes from a snapshot, then the native icons are hidden, with no empty desktop seen
- a watchdog restores the icons and restarts the core after a crash or hang
- layout is metadata only, with 2 boxes and a tab pair that persist across restarts

**Budgets missed:**
- A right-click on an item the pointer reached less than 150 ms before takes ~145 ms to show
  its menu; the target is 120 ms. After a normal pause (300 ms) it takes 54 ms.
- In window mode (the test harness only), a 1,000-item run uses ~110 MB private memory. In
  desktop mode, the real configuration, it uses 73 MB.

**Not verified on this PC at all** (they need a person, another machine, or events I could not
cause unattended): sleep/resume, lock, monitor hotplug, DPI change, virtual desktops, sign-out
(boot flash), OneDrive placeholders, Polish Windows, and the end user's third-party menu entries.

## 2. Status of the §3 items

| # | Item | Status | How it was checked | Notes |
|---|---|---|---|---|
| 1 | Modern context menu fidelity | **PARTIAL** | `menu-probe` reads Windows' own menus through UI Automation; `menu-dump` (model) and `menu-view-check` (our WinUI view, read the same way) diff ours against them | 23 of 24 cases identical in entries, order, accelerators, enabled state and submenus. That includes NanaZip (submenu), both "Open in Terminal" entries, "Open in Terminal (Administrator)" (folders), "App extensions" and "Customize menu". The difference is `folder_background` (separator placement, fixture folder window only; §4). Item heights and pitches are identical. Menu width differs in 4 cases (§4). Missed: speed target for 1 item without a pause. Light theme, 150% scaling, running every entry, and the Shift / "Show more options" classic menu: UNVERIFIED. |
| 2 | Desktop-layer surface | **PARTIAL** | Spike (b) on the real desktop with captures; the core uses the same attach | VERIFIED: a child of `Progman` above `SHELLDLL_DefView`, visible, covered by normal windows, still visible after Win+D. Not in Alt+Tab or the taskbar because it is a child window (by construction, not tested). Explorer restart re-attach (`TaskbarCreated`): implemented, UNVERIFIED. UNVERIFIED: Win+M, peek, Task View, virtual desktops, sleep/resume, lock/unlock, hotplug, DPI change (Phase 1 needs a restart for a new DPI). |
| 3 | Native icons hidden with no flash; watchdog; panic command | **PARTIAL** | `real-desktop-check.ps1` (real desktop, sampled every ~20 ms); `watchdog-check.ps1`; spike (c) | VERIFIED: 0 empty-desktop samples at cold and warm start; icons restored after every run; crash → icons back, then restart; hang detected in 7.0 s; gives up after 3 restarts in 60 s; `--restore-icons` stops both processes. Spike (c): 0 of 7,887 samples showed icons during an Explorer restart with icons hidden. UNVERIFIED: no flash at sign-in (needs a sign-out). |
| 4 | Instant first paint from a snapshot | **VERIFIED** | `perf-check.ps1`, desktop mode, 1,000 items, Release | Warm: first paint 124 ms after process start; the call that then hides the native icons takes 20 ms; reconcile done at 155 ms. |
| 5 | Real Windows icons | **PARTIAL** | `core-check.ps1` scene, captures in `docs/fidelity/core/` | System image-list icons with overlays and shortcut arrows, 2-line labels with an ellipsis, the full name when selected. Not implemented: thumbnails. Only 96 DPI was tested. OneDrive overlays UNVERIFIED (this desktop is not on OneDrive). |
| 6 | Selection | **PARTIAL** | `core-check.ps1`; rubber band over 2,000 items in `perf-check.ps1` | VERIFIED: click, Ctrl+click, Shift range, rubber band, Ctrl+A, arrow keys. Rubber band over 2,000 items: draw p95 3.3 ms, max 3.8 ms, against a 6.9 ms frame at 144 Hz. Frames are drawn per input event, so the interval follows the input rate (p50 14 ms). Dropped frames were not measured with DWM frame statistics. Not implemented: type-to-select. |
| 7 | Drag and drop | **PARTIAL** | `core-check.ps1` | VERIFIED: into a box, back onto the grid, undo; onto a folder item (the file moves through `IFileOperation`). Drags out to other applications and drops from Explorer are implemented (OLE) but UNVERIFIED: the harness only acts on its own windows. |
| 8 | Basic file operations | **PARTIAL** | `core-check.ps1` | VERIFIED: F2 rename in place (keeps identity and place), delete through the shell with no UI on a fixture, file changes on disk shown in ~110 ms. Enter (open), Cut/Copy/Paste, and Delete to the Recycle Bin with Windows' own prompts are implemented but UNVERIFIED: the unattended rules forbid dialogs. |
| 9 | Layout model (grid, 2 boxes, tab pair, persistence) | **VERIFIED** | `core-check.ps1` runs 1–3 | Loose grid with Explorer's spacing (75×98 px read from the desktop's view), two boxes, one tab pair (tab switch), persisted across two restarts. Layout is metadata only: files are never moved for layout. |
| 10 | Polish and English | **PARTIAL** | Unit strings; English observed on this PC | Our own strings exist in Polish and English, follow the Windows display language, and can be overridden with `"language"` in `settings.json`. Windows' own entries come from Windows, so they are in Windows' language. Polish UI on Polish Windows: UNVERIFIED (this PC is English). |

Unit tests: 11 pass (`cargo test -p deskboxes-core`): grid order, clamping, boxes vs grid cells,
combine/split/delete tabs, reconcile, snapping, undo/redo, persistence round trip, selection,
snapshot round trip.

## 3. Performance (§7)

**Machine:**
- Windows 11 Pro 26H2, build 26300.9974, English UI
- AMD Ryzen 7 9800X3D (8 cores / 16 threads), 30.9 GB RAM
- AMD Radeon RX 7900 XTX, 2560×1440 at 144 Hz, 96 DPI (100%)

**How it was measured:**
- Release build, `tools/perf-check.ps1`, non-elevated.
- Medians of 3–5 runs.
- Fixtures were generated in `%TEMP%`.
- "Desktop mode" is the real configuration: a child of the desktop, Explorer's icons hidden. It
  used a fixture folder through `--desktop-dir`, and Explorer's icons were checked visible after
  each run.

| Metric | Target | Measured | |
|---|---|---|---|
| Start → first paint, warm, 1,000 items | < 250 ms | desktop mode **124 ms**; window mode 174 ms | met |
| Full reconciliation, 1,000 items | < 1 s | cold (no snapshot, every item through the shell) **726 ms**; warm 155 ms | met |
| Idle CPU | ~0% | **0.0 ms CPU in 10 s** (core + shell host) | met |
| Private memory, 1,000 items | < 100 MB | desktop mode **73 MB**; window mode 111 MB (it keeps a full-size wallpaper copy) | met in the real configuration |
| Rubber band over 2,000 items | refresh rate, no dropped frames | draw p95 **3.3 ms**, max 3.8 ms, against a 6.9 ms frame | met for draw time; dropped frames not measured |
| Right-click → menu, 1 item | < 120 ms | **54 ms** after a 300 ms pause; **145 ms** when clicked 80 ms after arriving; 48 ms from button-up with a 100 ms press; Menu key 46 ms | met with a pause; **missed** without one |
| Right-click → menu, 100 items | < 250 ms | **151 ms** with no pause; Menu key 43 ms | met |
| File change → icon updated | < 200 ms | **110 ms** median (create 98 ms, rename 111 ms) | met |

**For comparison, Windows' own Explorer menu** (fixture folder window, Menu key): 64 ms for 1
item, 56 ms for 100 items. A right-click on Explorer's desktop could not be timed without
driving Explorer's own window, which the unattended rules exclude.

**2,000 items:**
- cold reconcile 1,320 ms
- desktop mode: warm first paint 150 ms, private memory 101 MB
- 1,660 of the 2,000 items fit on the 2560×1440 window's grid; the rest were scrolled out of view

**Where the right-click time goes** (shell host log, Release):
- Building one item's menu takes 50–80 ms:
  - parsing the item: ~2 ms
  - classic `IContextMenu` handlers: 34–57 ms
  - packaged `IExplorerCommand` handlers: 12–30 ms
- Drawing the WinUI menu takes ~45 ms.
- The core asks for the build at three points: when the pointer has rested on an item for 150 ms,
  at right-button-down, and 150 ms after the selection settles. A click that arrives after one of
  these builds only has to draw.
- A click within 150 ms of reaching the item pays build plus draw.
- Phase 2 plan: build the classic and packaged parts on two threads, and let slow handlers'
  entries arrive late, as Windows does (§7, item 1).

**Startup phases** are logged in `%LOCALAPPDATA%\Deskboxes\logs\deskboxes.log` and shown by
the diagnostics overlay (Ctrl+Shift+F12 or `--diagnostics`):
- process start
- graphics devices
- wallpaper
- snapshot loaded
- first paint
- icons hidden
- scan done
- host ready

**Memory work done in this run:**
- The blurred backdrop decodes the wallpaper at ¼ of its on-screen size. A full 2560×1440 decode
  had cost ~60 MB.
- Desktop mode keeps no full-size wallpaper copy.

## 4. Menu fidelity differences

Compared against Windows' own menus read through UI Automation on this PC, in dark theme at 100%
scaling:
- 11 desktop cases: a file of each type, a folder, a shortcut, a Public desktop shortcut, a
  multi-selection, a mixed selection, and the desktop background
- 13 fixture-folder cases

Data: `docs/fidelity/explorer/`, `docs/fidelity/deskboxes/`, `docs/fidelity/deskboxes-view/`.

| Difference | Where | Cause / plan |
|---|---|---|
| Separator placement in the folder-background menu | `folder_background` only: a fixture folder window, not the desktop | Explorer's folder-window background menu groups some entries differently. It does not affect the desktop. Phase 2, low priority. |
| Entries that exist only in Explorer folder windows ("Open in new tab", "Open in new window", …) | `folder`, `zip`, `mixed` (marked same*) | Correct: Windows' desktop menu does not show them either. Our desktop cases are identical to Windows' desktop menu. |
| Menu width: ours is wider by 102 px (`desktop_folder`), 31 px (`desktop_mixed`), 3 px (`desktop_png`, `png`) | width only; item heights, row pitch (65 px) and list pitch (32 / 41 px) are identical | Explorer's `desktop_folder` menu stays 251 px wide although "Open in Terminal (Administrator)" is longer. Most likely Explorer sizes the menu before late-arriving packaged entries and trims them. UNVERIFIED; investigate in Phase 2. |
| Light theme, 150% scaling | not compared | UNVERIFIED. The menu uses WinUI theme resources, so it should follow the theme; it was not observed. |
| Animation timing, font weight, padding at pixel level | not compared numerically | Captures for side-by-side review: `docs/fidelity/explorer/*.png` and `docs/fidelity/deskboxes-view/*.png`. |

## 5. Incidents and safety findings

1. **Shell host crash with a Windows "System Error" box (fixed).**
   - What happened: during a perf run, closing a menu opened with the Menu key crashed the host
     (0xc0000005). Windows showed "deskboxes-shellhost.exe - System Error" from csrss, which
     took the focus.
   - Consequence: the harness's next simulated clicks were not checked against the target window.
     Most landed on that box, and some may have gone elsewhere. This cannot be verified without a
     screenshot of the user's screen.
   - Fixes:
     - The crash itself: the KeyTips mode is left before the window closes, and the close is
       deferred to the dispatcher.
     - All three processes set `SetErrorMode` so Windows shows no crash boxes.
     - The host logs and exits through an unhandled-exception filter.
     - Every simulated click and key in the harness now checks that the target window belongs to
       a process under test (`TestInput.Allowed`), and refuses otherwise.
   - Regression check: `menu-key-check.ps1` passes.
   - **That System Error box may still be on the screen** (around 1088, 647). It cannot be
     closed programmatically; pressing OK is harmless.
2. **Some diagnostic `--dump-menu` runs of the shell host ran elevated.** They were started from
   the elevated tool shell rather than through `run-as-user`, while measuring how fast selections
   resolve. They only read menus, and their log lines say "elevated". The app under test, and
   every check in TESTING Part A, ran non-elevated.

## 6. Spikes (§9.2)

- **(a) Third-party modern entries from an unpackaged process: works.**
  - `spikes/explorer-command` activated packaged `IExplorerCommand` handlers (NanaZip, Terminal)
    from a non-elevated, unpackaged process.
  - It read title, icon, state, flags and subcommands, and invoked them.
  - This is the basis of the host's packaged-entry support. No per-extension code exists; any
    registered extension is handled the same way.
- **(b) Desktop layer on build 26300: works.**
  - `spikes/desktop-layer` creates a `WS_EX_NOREDIRECTIONBITMAP` child of `Progman` above
    `SHELLDLL_DefView`, rendered with D3D11 + D2D + DirectComposition.
  - Screen captures confirmed three things: it is visible, normal windows cover it, and it stays
    visible after Win+D (`docs/spikes/layer_*.png`).
  - On this build, `SHELLDLL_DefView` can sit under a `WorkerW` instead of `Progman`. The core
    looks in both places.
- **(c) Hiding native icons: `IFolderView2::SetCurrentFolderFlags(FWF_NOICONS)` was chosen.**
  - Three options were compared in `spikes/hide-icons`:
    - the folder-view flag
    - the registry `HideIcons` value only
    - the "Show desktop icons" command sent to the desktop view
  - The flag is idempotent, takes 13–44 ms, writes no file, and is what "View → Show desktop
    icons" itself changes. That makes it the user's own way back if Deskboxes is gone.
  - During an Explorer restart with icons hidden, `tools/explorer-restart-test.ps1` sampled the
    desktop list view about every 1 ms: 0 of 7,887 samples were visible.

## 7. Known risks

1. **Third-party handlers on the end user's PC** (Kaspersky, "Open project in ChatGPT", pre-26H2
   "Show more options"). The design is generic, but none of these were seen running. A slow or
   crashing handler crashes or delays only the shell host, not the desktop: the core restarts the
   host. A handler that hangs blocks menus until the host is restarted. Phase 1 has no per-handler
   time budget.
2. **Undocumented Windows behavior.**
   - The order and grouping of the modern menu, and its 26H2 preferences, were derived from
     observation. `menu_policy.json` isolates them, and `menu-probe` checks them on any machine.
   - The `Progman`/`WorkerW` layout can change in a Windows update.
3. **Pre-26H2 Windows on the end user's PC.** The menu policy has a pre-26H2 profile ("Show more
   options" instead of "App extensions"/"Customize menu"). It was never run on such a build.
4. **Explorer restart and session events** (sleep, lock, display changes) are handled only
   partly, and none was observed. Worst case: our icons are gone while Explorer's stay hidden.
   Mitigations:
   - the watchdog
   - `--restore-icons`
   - "View → Show desktop icons" in Windows' own menu
5. **Folder drop through the folder's own `IDropTarget`** returned success without moving
   anything when driven from our worker; the cause is unknown. Drops onto folders use
   `IFileOperation` instead (Windows' copy engine, same prompts).
6. **The Windows App SDK license** is not open source; it permits self-contained redistribution
   under conditions (see `THIRD_PARTY_NOTICES.md`).
7. **Memory in window mode** (harness only) is over 100 MB because of the full-size wallpaper
   copy. That does not affect the real configuration.
8. **Menu staleness.** A prefetched menu is reused at show time if the selection is the same,
   even if state that changes a menu changed in between (for example a "Pin to Start" state
   changed elsewhere). Phase 2: discard prefetches after a few seconds, or on clipboard and
   shell-change notifications.

## 8. Not implemented in Phase 1

These have data-model or architecture support (`docs/ARCHITECTURE.md`):
- settings window
- type-to-select
- UI Automation provider (accessibility)
- the core restarting the watchdog
- multi-monitor layouts
- DPI change without a restart
- cut ghosting
- thumbnails
- combining boxes into tabs by dragging (the model and "Split tab" exist)
- sorting rules
- auto roll-up
- scrollbars that auto-hide
- per-box icon size and tint
- daily layout backups
- tray icon

In fixture mode, a selection spanning the user and Public fixture folders gets no menu: the two
folders have no common parent. On the real desktop both live under the desktop root, so this
cannot happen there.

## 9. Phase 2 plan

Estimates are in developer-days of agent-assisted work, verified as in Phase 1. They are
estimates, not measurements.

| # | Work | Estimate |
|---|---|---|
| 1 | Menu speed and robustness: build the classic and packaged parts on two STA threads; a per-handler time budget with late insertion; discard prefetches when they go stale; menu width as Windows sizes it | 4–6 |
| 2 | End user's PC: run TESTING B.11 there with the developer; fix what differs (Kaspersky, ChatGPT entry, pre-26H2 profile, 779 items) | 3–5 |
| 3 | Desktop-layer robustness: Explorer restart re-attach, sleep/resume, lock, virtual desktops, DPI change, monitor hotplug, multi-monitor layouts keyed by topology | 6–9 |
| 4 | Settings window (WinUI 3, Mica, NavigationView, Polish/English) plus per-box color, opacity and blur; real Mica layers (luminosity, noise) checked against a WinUI window in light and dark | 6–9 |
| 5 | Tabs and boxes: combine by drag, Shift+drag tabs, tab styles and per-tab colors, auto roll-up at edges, hover reveal, auto-hiding scrollbars, per-box icon size and spacing | 7–10 |
| 6 | Sorting rules (type, name, shortcut target, date, size), a preview, ordering, automatic mode | 6–8 |
| 7 | Layout management: daily backups for 7 days, manual save/restore, per-monitor-configuration layouts | 2–3 |
| 8 | Input and accessibility: type-to-select, UI Automation provider, cut ghosting, thumbnails | 5–7 |
| 9 | Shell watching: `SHChangeNotifyRegister`, overlapped `ReadDirectoryChangesExW`, OneDrive placeholder tests on a OneDrive desktop | 3–4 |
| 10 | Safety and install: core and watchdog supervise each other; per-user installer and uninstaller (done, §16); code signing (SmartScreen) | 3–5 |
| | **Total** | **45–66** |

**Needs a decision from the developer:**
- The reference screenshots show "folder view" and search boxes.
- The spec lists "boxes that mirror other folders" as out of scope.
- Phase 2 above leaves them out until the developer decides.

## 10. Step 0 prerequisites (installed 2026-11-18, developer present)

| Component | Version |
|---|---|
| Visual Studio 2022 Build Tools | 17.14.45, MSVC 14.44.35207, workloads VCTools and UniversalBuildTools, component groups UWP.VC.BuildTools and WindowsAppDevelopment.VC.BuildTools |
| Windows SDK | 10.0.26100.0 |
| Rust | rustc 1.100.0, cargo 1.100.0, rustup 1.29.3, toolchain stable-x86_64-pc-windows-msvc |
| NuGet CLI | 8.0.0.137 |
| Git | 2.56.0.windows.4 |
| PowerShell | 7.7.0 |
| From NuGet at build time | Windows App SDK 2.7.0 (self-contained), C++/WinRT 3.0.260818.1, SDK BuildTools 10.0.26100.4654 |

**Repeat on another machine:** `setup.ps1` (elevated, with someone present), then the build:

```powershell
.\build.ps1 -Release
```

**Fixture in one command** (window mode; leaves the real desktop alone):

```powershell
.\target\debug\fixture-gen.exe create $env:TEMP\dbx-try 1000 --public $env:TEMP\dbx-try-public --dups 10
```

`TESTING.md` has the run and remove commands.

**Note found during Step 0:** the "Windows Store" C++ app type for x64 comes only with the
`UniversalBuildTools` workload. Without it, WinUI C++ builds fail with "OutputPath is not set".

## 11. Round 4 (2026-11-19 night, unattended)

Everything below is VERIFIED by looking at it on this PC (screenshots of the real desktop, or of
the fixture window where a drag or a test box was needed), unless marked otherwise.
`TESTING.md` B.12 lists the checks.

**Asked for, done:**
- Memory: the shell host leaked every menu (handler reference cycles), about 850 MB after a
  day of use. Closed menus are now freed and idle memory is trimmed. Measured at the end of the
  night: core ~85 MB working set, ~105 MB private; shell host ~45 MB private before any Settings
  window, ~190 MB private after Settings and many menus (WinUI stays loaded), its working set
  trimmed to ~1 MB a few seconds after a menu or window closes. No feature was cut for this. The second pair of processes seen on the user's screen was my test fixture.
- Menu icons are rasterized at 4x and anti-aliased, as soft as Explorer's; New › Folder shows the
  real folder icon; Paste is in the background menu's top row; no "..." on entries.
- Marquee scope (wallpaper → loose icons only; a box → that box only). Double-click roll-up stays
  up until the pointer leaves and returns.
- Animations: icons fade in while a box rolls out; deleted icons shrink and fade; a box snapping to
  an edge glides; Settings pages slide in; new tabs grow in. The snap glide is too short (90 ms)
  to catch in screenshots: UNVERIFIED by eye, the code path runs.
- Title buttons: hover highlight (fading), the search button opens into a "Search" field with a
  text cursor, tooltips on search and +. Tabs: hover on every tab, colored and open ones too.
  Right-click a tab: Rename / Remove at the top.
- Icons stepping aside for a box move as one group, to the side that is the shortest way out, each
  along its row or column, in order (`layout::step_aside`, unit test
  `covered_icons_step_aside_together_in_order`). Remembered cells are kept.
- A–Z index redesigned: slim rail, accent dot on the current letter (sliding), letters swell under
  the pointer, bubble beside the rail. Fixed: a name starting with "#" put a second "H" on the
  index.
- Privacy mode (our own design): background menu › Deskboxes › Privacy mode. Icons are drawn as
  dashed outlines and names as dashes (also in the drag image); name tooltips are off. Box and tab
  titles stay readable. Settings › General › Privacy mode turns the feature off entirely.

**Added without being asked (each can be turned off in Settings › Look › Little touches):**
smooth scrolling in boxes, a count badge when dragging several icons, a soft shadow under a box
being moved, Ctrl + wheel for icon size (as on Explorer's desktop).

**Incidents:**
- Two fixture files (`Ugli.txt`, `Kale.txt`) were dropped into the Desktop folder by a test drag
  that ended outside the fixture window. They were moved back the same minute. `desk-input.ps1`
  now refuses a press and release in different processes.
- A later test meant for the fixture reached the real desktop (the fixture had been stopped).
  It only drew a selection rectangle; nothing moved. `desk-input.ps1 -Only PID` now refuses input
  outside the test window.

**Test leftovers removed:** the test box (tabs "New box", "docs", "New tab") and its two sorting
rules; the user's document is back as a loose icon. The user's own boxes were not touched.

## 12. Round 5 (2026-11-20)

VERIFIED on this PC by screenshots (real desktop for Settings and menus, the fixture window for
the A–Z box). `TESTING.md` B.13 lists the checks.

- Settings switches sit at the card's right edge with "On"/"Off" on their left, as in Windows
  Settings.
- Settings is laid out per feature: General; Look (opens to Title bar and tabs, Box colors,
  Little touches); Boxes; then a "Features" heading with one page each for Tabs, Roll-up,
  Sorting rules, A–Z index, Search, Locks and Privacy mode. Each feature page starts with an
  accent tile and what the feature does and how to reach it.
- A–Z redesigned as the user picked (letter bar + letter tags, no pills): a row of the box's
  first letters under its title (the current one bright with a short accent line that glides;
  click or drag along the row to jump) and a small dim letter beside the first icon of each
  letter. The icon grid keeps the box's full width, so columns stay even. A–Z page: switches
  for the bar and the tags, and an A–Z switch per box.
- New switches (added without being asked, each off-able): Search › "Search field on the
  desktop" (off: the field shows only while searching) and "Type to search".
- Context submenus: the gap on the left of the Deskboxes and Box settings submenus is the check
  column WinUI keeps when a submenu has switches (Lock everything, Privacy mode). Explorer's own
  menus do the same (File Explorer › View and View › Show: unchecked items with icons keep the
  column), so it stays. Found while comparing: our New submenu had a divider after Shortcut that
  Windows' New submenu does not have (docs/fidelity/explorer/*.New.png); removed.
- `desk-input.ps1` allows every running core (the real one and the fixture), so the real
  desktop can be tested while the fixture runs.

## 13. Round 6 (2026-11-20)

VERIFIED by screenshots (fixture window for the icons and privacy mode, real desktop for Settings).

- Privacy mode also hides box and tab titles (a dash per word) and turns the A–Z letter row into
  dots, so no first letters show.
- Icon tint (Settings › Look › Icons): None, the box's own color, or a preset color, with a
  strength; icons keep their light and shade (a color matrix on the GPU).
- Blend into wallpaper (our name; the user asked for the feature by a trademarked name, which
  stays out of the product): icons turn into frosted glass (the blurred wallpaper seen through
  their shape, a little lighter, with a faint trace of the icon; reworked after the user found
  the first, tinted version too opaque) and labels fade; pointing at a box brings its icons back (fading), pointing at a desktop icon brings that
  icon back. Strength slider. "Desktop icons too" applies tint and blend to icons outside boxes.
- Each box can follow the setting for all boxes or have its own tint and blending (Settings ›
  Look › Icons › Each box), and from Box settings › Icon tint / Blend into wallpaper (round 7).

## 14. Round 7 (2026-11-20, unattended)

VERIFIED by screenshots on the fixture window. Everything here except the box-menu entries was
added without being asked, so each has a switch (Settings) to turn it off; all default to the
earlier behaviour except where noted.

- Box settings (right-click menu) › Icon tint (As all boxes / None / Box color / presets) and
  Blend into wallpaper (As all boxes / On / Off): the per-box choices, as the user asked.
- Blend into wallpaper also fades the box itself (background, border and title) by the same
  amount, so a blended box sits in the wallpaper (Settings › Look › Icons › "Boxes blend in
  too", on). "Full color on pointing" and "Full color while the desktop is in use" (keyboard
  focus on the desktop) bring everything back; both on.
- Look › "Titles only on pointing" and "Scroll bars only on pointing" (both off by default):
  the title fades in when the pointer is on the box; rolled-up, renamed or searched boxes keep
  their title.
- Box settings › Copy box style / Paste box style: color, transparency, blur, title color, icon
  tint and blending from one box onto another (tabbed boxes too).
- `desk-input.ps1 -Only PID` also accepts our menu host, so menus opened from the fixture can
  be clicked.

## 15. Round 8 (2026-11-20, unattended): ideas from the organizer docs, under our own names

VERIFIED by screenshots on the fixture window (menus and Settings opened from it).

- Hide all (Settings › Hide all; off by default): double-clicking the bare desktop fades the
  boxes, desktop icons and search field away (0.25 s), leaving the wallpaper; double-clicking
  again, or typing to search, brings them back. Hidden things let clicks through. A box can stay
  visible (Box settings › Stay visible when hiding all, shown only when the feature is on, and
  per box on the Settings page). Not remembered across restarts, so a restart never leaves an
  empty-looking desktop.
- Saved layouts (Settings › Saved layouts; Deskboxes › Saved layouts in the desktop menu, which
  a switch removes): save the layout now, go back to a saved one or to one of the daily backups
  (backups/YYYY-MM-DD, kept 7 days, existed already), delete a saved one. Files go to
  `%APPDATA%\Deskboxes\saved\<screen setup>\YYYYMMDDHHMMSS.json`; restoring replaces only our
  layout (icons on the desktop now that the saved layout doesn't know are placed as new ones)
  and is one Undo step. Never touches a Desktop folder.
- Not done: a hotkey that shows the boxes above windows. Our surface is a child of the desktop
  window (§3 of ARCHITECTURE), so it cannot be raised alone; it would need a second, top-level
  window drawing the boxes.

## 16. Installer (2026-11-20, unattended)

`crates/setup` → `deskboxes-setup.exe`, packed by `.\build.ps1 -Installer` into
`out\Release\DeskboxesSetup.exe`: 21.0 MB, a 0.76 MB program plus the app (244 files,
62.1 MB) compressed with Windows' own LZMS (cabinet.dll). This starts on §9 item 10; code
signing is still open (an unsigned download gets a SmartScreen warning).

- Per user, no administrator rights (`asInvoker`): `%LOCALAPPDATA%\Programs\Deskboxes`, HKCU
  only (Installed apps entry, `Run`, a Start menu shortcut). Ships the app-local VC++ runtime
  so a fresh PC needs nothing else; setup itself links the runtime statically.
- The window is drawn like the Settings window: Mica, Fluent colors and controls (cards,
  switches, accent and standard buttons, focus rings), Segoe UI Variable, the Windows accent,
  light and dark, entrance and hover animations (off when Windows animations are off),
  keyboard (Tab, Space, Enter, Esc). English and Polish.
- Updating closes the running Deskboxes (its windows first, then the processes running from the
  install folder), restores the native icons, replaces the files (files in use are renamed
  aside and removed later), removes files the new version no longer has, and starts it again.
- `uninstall.exe` is the same program without the app; it closes Deskboxes, restores the
  icons, removes what setup added (the `Run` value and the shortcut only if they are ours),
  optionally the user's boxes and settings, and deletes itself.
- New core flag `--enable`: starting Deskboxes from Start or from setup turns it back on after
  "Disable Deskboxes" (which otherwise lasts across restarts).

VERIFIED (non-elevated, into a temp folder): quiet install 0.8 s with every file
hash-identical to the build; the Installed apps entry, `Run` and the shortcut; the GUI pages
(welcome, progress, done, update/reinstall titles, error with "Try again", uninstall confirm,
removed); Finish starts the installed copy (core, watchdog, shell host from the install
folder, icons hidden, `--enable` logged); GUI uninstall of the running copy (icons back,
folder, key, `Run` and shortcut gone); `--remove-data` against a test data root; Polish and the
light theme (screenshots); Tab/Space/Esc.

UNVERIFIED: a real install into `%LOCALAPPDATA%\Programs` (tests used a temp folder so this
PC's own setup was not disturbed), a PC without Visual Studio, the end user's Polish PC,
SmartScreen on a downloaded copy, 150% scaling.

## 17. Round 9 (2026-11-20, unattended): Settings with pictures, boxes above windows, folder boxes, more looks

VERIFIED by screenshots on the showcase test desktop (`%TEMP%\dbx-show`, never the user's
files); menus and Settings were opened from it.

- Settings redesign: a Home page (a banner made from a real screenshot, quick actions, a tile
  per feature with a close-up picture and its switch, the keyboard shortcuts) and a picture
  beside each page's description. The pictures (`res/settings/*.jpg`) were shot from the
  showcase test desktop, so they show this PC's wallpaper.
- Boxes above windows (Settings › Boxes above windows): a hotkey (Win+Shift+D by default; three
  others to pick from, or none; Settings warns when another program has it) or a screen corner
  (off by default) brings the boxes over the open windows, with the windows dimmed (a switch).
  Esc, a click outside the boxes, or switching to another window puts them back. It is a second,
  top-level window the box surface is moved into while it is up (it closes §15's "not done").
  Right-click menus, renaming, dragging items out to other windows and drops all work there.
- Folder boxes (Settings › Folder boxes; a folder's right-click menu › Show as a folder box;
  Deskboxes › New folder box › Documents/Downloads/Pictures/Music/Videos): a box showing a
  folder's files, folders first then by name (2 before 10). A folder in it opens right there
  (double-click or Enter); the arrow in the title (or Backspace) goes back, never above the
  box's own folder. Dropping a file on it moves it into that folder (Ctrl copies); the folder
  is watched, so changes show at once. Its files can't be dropped loose on the desktop, and it
  takes no rules or tabs. Desktop folders, cloud-only folders and network folders are refused;
  nothing is ever downloaded to list a folder. Deleting the box leaves the folder alone.
- More box looks (Settings › Look › Title bar and tabs, all defaulting to the look before):
  title font (as desktop labels, or one of six), title weight (light, regular, semibold, bold),
  outline (faint as before, none, accent color, the box's color, white, black) and its width,
  and title-bar buttons: roll-up and ⋯ (the box's menu) in a box's title while the pointer is
  on it (off by default).
- Not done: a title at the bottom of a box. About 40 places assume the title is on top
  (hit-testing, roll-up, tabs, snapping); worth doing on its own if wanted.

UNVERIFIED: the corner trigger with a second monitor, boxes above windows over a full-screen
game (it doesn't come up while a full-screen program has the screen only if Windows refuses
the foreground), folder boxes on a OneDrive-backed Documents with files not on this PC (they
are skipped by attribute, tested only with local folders).

Later the same day: the Settings pictures are drawn now, not screenshots. `tools/art/art.html` lays out
each scene (big frosted boxes, icons drawn for it, the pointer, keycaps) on the wallpaper the user
chose (light and dark versions); `tools/art/render.ps1` renders them with headless Chrome at twice
the size and `tools/art/export.py` writes `res/settings`: each picture in a dark and a light
version (`NAME.jpg`, `NAME_l.jpg`), and Settings shows the one matching its theme. The Styles page
got a picture too. VERIFIED in the dark theme on the test desktop; the light theme's pictures are
checked as images only (this PC runs dark).

## 18. GitHub and updates (2026-11-20)

The code is on GitHub now: `deskboxes/deskboxes` (private) holds the source as one fresh
commit (no history online; commits use the account's no-reply address), and
`deskboxes/releases` (public) is where installers go. `tools/release.ps1 -Version X [-Publish]`
bumps the version, builds the installer and `latest.json`, and with `-Publish` commits, tags
and pushes the code and creates the public release.

Installed copies update themselves (Settings › General › Updates, on by default, a switch to
turn it off):

- Two minutes after start and then once a day, Deskboxes reads
  `https://github.com/deskboxes/releases/releases/latest/download/latest.json` (version, url,
  SHA-256, size). A newer version's installer is downloaded in the background to
  `%LOCALAPPDATA%\Deskboxes\update` and kept only if its size and SHA-256 match.
- The next time Deskboxes starts it runs that installer quietly (`--quiet --update`) before
  showing anything; the installer keeps "Start with Windows" and the Start menu shortcut as
  they were and starts Deskboxes again. "Install now" in Settings does the same at once.
- Only HTTPS to github.com / githubusercontent.com is used (WinHTTP, no new libraries). Only
  a copy running from its install folder updates; a build-folder copy says so in Settings.
  An installer that fails twice is not tried again until a newer version appears.
- Settings shows what it is doing in plain words: up to date, checking, downloading, ready
  (with Install now), or why a check failed (no connection, nothing published yet, a bad
  download), plus when it last checked. Check now asks at once.

VERIFIED end to end on this PC with a local feed: 0.1.0 installed quietly into a temp folder,
a 0.1.1 installer served from 127.0.0.1; the installed copy (on the test desktop) found it,
downloaded and verified it, showed "Version 0.1.1 is ready"; both "Install now" and "install
on the next start" put 0.1.1 in place with autostart and Start menu left off; the next start
removed the downloaded installer; Settings then showed 0.1.1 and "You have the newest
version". The real GitHub address answers 404 until the first release ("No version has been
published yet").

Found and fixed during that test: the installer restarted Deskboxes after an update even
without `--launch` (it saw the copy that was just exiting), which started the test copy on
the real desktop once; it was stopped within a minute and the real settings put back
(`enabled: false`). An update now starts Deskboxes only when asked, and `--update` refuses to
install where nothing is installed.

UNVERIFIED: a download through GitHub's redirect to its file servers (no release exists yet),
a proxy that needs a password, SmartScreen on the downloaded installer (unsigned).

Fixes (2026-11-20): double-clicking the title of a rolled-up box now opens it and keeps it open
(roll-up off for that box) even when pointing at it had already slid it open; before, that
double-click rolled it up again. Settings pages now come in as one fade-and-rise of the whole
page (off when Windows' animation effects are off); the per-card entrance animation started a
moment late, so the new page blinked and its picture popped back in. VERIFIED on the test
desktop, the animation frame by frame (screen captures every 7 ms).

## 19. Round 11 (2026-11-20): Explorer-like file handling, polish, designed Settings pictures

- Undo and redo (Ctrl+Z / Ctrl+Y) now cover moving icons into a folder, deleting to the
  Recycle Bin (also by dropping on it) and renaming, as in Explorer.
- Dragging works like Explorer: the icon follows the pointer over the desktop, with a caption
  saying what the drop will do ("Move to …", "Move to Recycle Bin", "Open with …"). A folder
  lights up under the pointer, also after the drag went over an app and back.
- The desktop menu closes when you click into another app; right-clicking somewhere else while
  it is open opens a new one there.
- Dragging a rectangle with the right button selects, then opens the menu for the selection.
  Selecting inside a rolled-up box that slid open no longer rolls it up.
- A long name of a selected icon now overlaps the icon below it the same way every time.
- Boxes above windows: no more black wallpaper, nothing shows under the taskbar, and blended
  boxes use the normal box look while they are above.
- A tab's color is now the box's background while that tab is shown.
- Folder boxes: "Choose folder…" picks any folder, and "Change folder…" changes it later.
- Settings:
  - Blend into wallpaper has its own page; every Home tile opens the page it shows.
  - New About page: how Deskboxes works and why it is fast.
  - The search shortcut row reads "just type on the desktop", then Ctrl+F.
- Speed: the desktop's UI thread runs at above-normal priority, and the GPU queues at most one
  frame ahead, so the pointer and the selection rectangle lag less on slow PCs. A slow start
  seen on another PC came from the Run key's logon delay; the logon task from round 10 avoids it.
- Settings pictures are designed scenes, not screenshots.
  - `tools/art` holds the scenes:
    - the WIP wallpapers (dark and light);
    - the real icons of popular apps on this PC (`icons.ps1`);
    - boxes styled as Deskboxes draws them;
    - a pointer, clicks, keycaps and outlines that show what each feature does.
  - Each scene is a short loop. Its first frame is the picture.
  - The 13 feature tiles and their pages play the loop while the pointer is on the picture, as
    a muted 640x360 video of about 100–200 KB. They stay still otherwise, and also when Windows'
    animation effects are off.
  - Saved layouts now shows boxes gliding back into the dashed outlines of a saved
    arrangement; before, it showed a context menu.
  - To remake them, run these in order:
    - `tools/art/assets.ps1` (the sample items);
    - `icons.ps1`;
    - `node tools/art/render.mjs` (needs Chrome and ffmpeg; it replaces render.ps1);
    - `python tools/art/export.py`.

VERIFIED, on a test copy, in dark and light: the Home tiles and a feature page's picture play
their clip on hover and show the still again when the pointer leaves. Light mode picks the light
clip.

UNVERIFIED:
- Windows N editions, which have no video codecs; the pictures should simply stay still there.
- A Windows user name with a space in it (the clip's path is escaped for that case).
- The speed changes on a slow PC.

## 20. Round 12 (2026-11-21): box views and sizes, folder-box tabs, sorting template, Settings clips

- Each box has its own view: Extra large, Large, Medium or Small icons, List, Details or Tiles,
  or "Same as the desktop" (box menu › View).
  - Ctrl+wheel over a box steps through it as in a File Explorer window: details, list, then
    icons at 32, 40, 48, 64, 80, 96, 128, 192 and 256. Elsewhere Ctrl+wheel still sizes the
    desktop's icons.
  - The desktop's View menu has "Icons in all boxes", which sets every box at once.
  - Details shows name, date modified, type and size, as far as the box is wide; Tiles shows type
    and size under the name. Icons at other sizes come from the worker (`Req::IconsAt`), per size.
- Folder boxes have tabs. A new tab opens on the open tab's folder, and a folder's menu has
  "Open in new tab". Each tab keeps its own folder and subfolder.
  - Over the back button the cursor is an arrow, not the move cursor.
  - Search and add-tab sit at the right of the header again (the hidden tab lock had left a gap).
  - Dragging icons inside a folder box reorders them and keeps that order per folder; "Sort by"
    clears it. No files move.
- Dropping an icon between two icons puts it there and moves the others along, as in Explorer:
  on the desktop, in boxes and in folder boxes. The zone that opens a folder is the middle of its
  icon only, so the gaps are easy to hit, and boxes show a line where the icon goes.
- A selection rectangle started on the desktop is drawn behind the boxes: it never selects in
  them.
- Default sorting template: on a fresh install (no settings yet) the first scan makes boxes for
  Apps, Folders, Documents, Media, and Installers & archives, only for kinds the desktop has. It
  adds a type rule for each and puts the remaining icons together at the top left. This is one
  undo step. "Sort now" with no rules does the same. Its menu text says so ("Sort icons into new
  boxes by type"), and the rule-based one reads "Sort icons into their boxes now". Fixture flag:
  `--first-run-template`.
- Settings clips:
  - A clip fades in only once its frames are on screen (polled position), which removes the
    black flash on hover.
  - Each feature page shows its clip as wide as the page (up to 928 px), playing on its own in
    a loop.
  - Clips are 1280x720 (crf 26, about 100–370 KB each) and stills are 1280x720.
- Pictures: headless Chrome without a GPU silently drops `backdrop-filter`, so no box in any
  picture was blurred.
  - Boxes now draw their own blurred copy of the wallpaper, lined up through the camera, as the
    app fills them.
  - Blended icons use the app's recolor: the luminance mapped onto `blend_ramp` of the wallpaper
    color behind the icon at 78% (an SVG filter per color), with names tinted the same way.
  - Saved layouts is a new scene. The boxes in place with the menu open, they get jumbled, a
    saved layout is picked, and they glide back.

VERIFIED on a fixture (window mode):
- The template on a messy desktop: five boxes, with the odd file left loose.
- Ctrl+wheel changes only the box under the pointer, from large icons through to Details.
- A folder box in a subfolder: back arrow, title, the arrow cursor on back, search and add-tab
  on the right, and its View entry in the menu.
- Dropping into gaps on the desktop, in a box (with the line) and in a folder box (no files
  moved).
- The band behind boxes.
- The autoplaying page-wide clip.
- Rendered clip frames of blend and saved, in both themes.

UNVERIFIED:
- The hover fade on a slow PC.
- List and Tiles in a narrow box at large DPI.
- Adding a folder-box tab by its menu in the real shell (built, not driven).

## 21. One public repository (2026-11-24)

From 0.1.4 the source and the releases live together in `deskboxes/deskboxes`, which is public
and source-available under the PolyForm Strict License 1.0.0 (`LICENSE.md`; contribution terms
in `CONTRIBUTING.md`). This supersedes the split in §18.

- Updates read `https://github.com/deskboxes/deskboxes/releases/latest/download/latest.json` and
  the notes from `api.github.com/repos/deskboxes/deskboxes/releases/latest`.
- 0.1.4 was also published to the old `deskboxes/releases` repository, so 0.1.0–0.1.3 copies
  (which read that feed) update to it and then follow the new one. That repository is archived
  with a pointer here; its downloads keep working.
- `tools/release.ps1 -Publish` tags and pushes the code and creates the release in this
  repository. The notes follow `docs/releases/TEMPLATE.md`; the installer's SHA-256 table is
  added by the script.
- Issues use forms (`.github/ISSUE_TEMPLATE`), Discussions are on, and vulnerabilities are
  reported privately (`SECURITY.md`).

## 22. Performance (2026-11-26): lighter, faster start, faster menus

Measured with Release builds on fixtures (`--desktop-dir`, `--window`, non-elevated), medians of
6 runs; menus from `tools/ipc-smoke.ps1` (request to menu visible, measured in the host).

| What | Before | After | Change |
| --- | --- | --- | --- |
| Right-click on the desktop (background menu) | 100 ms | 19 ms | Its shell part is built ahead: at the host's start, and again after each show (`BuildShellMenu` / `AssembleMenu`). |
| Menu host ready after start (300 icons) | 454 ms | 166 ms | Started right after first paint, not on a 300 ms timer. |
| First menu fully built ahead | 1,477 ms | 406 ms | Extension list read from `packaged-menus.cache` (2 ms, was a 404 ms scan, which now only checks it); prewarm without its 400 ms wait. |
| No menus after a host recycle (Settings closed, sleep) | ~1.1 s | ~0.12 s | A host that exits cleanly is restarted after 50 ms, not 1 s. |
| Core memory at idle, 2,000 icons | 199 MB | 148 MB | Look-ahead label shadows capped at 400 (`SHADOW_BUDGET`). |
| Host memory after Settings closed | 176 MB | 52 MB | The host recycles a minute after Settings closes. |
| No-change rescans redrawn | 10 of 10 | 0 of 10 | The Recycle Bin's system icon index is found through its PIDL. |

Also: the first file menu is built ahead for the desktop's most common file type when a host
starts (a cold one took 340 ms, a warm one 75 ms); a right-button band prefetches its
selection's menu while it is drawn; the D3D device is made on a thread from the start;
`shellhost.log` rotates at 2 MB; unused dependencies removed.

Not changed: the first frame at sign-in waits for the graphics driver. `D3D11CreateDevice` took
37-53 ms warm and 135-767 ms in the sign-in starts in the dev PC's logs (wallpaper decode is no
longer on that path since 0.1.7's cache). The menu view itself opens in ~20 ms (WinUI window and
flyout); a prefetched item menu shows in ~20 ms, one built at show in 75-95 ms.

## 23. Performance (2026-11-26, second pass): what a user feels

Release builds, `tools/perf-check.ps1 -WindowOnly` (a Deskboxes ran on the real desktop, so
desktop mode was not measured), generated fixtures of 1,000 and 2,000 items in `%TEMP%`, the dev
PC of §3 with a 2560×1440 wallpaper. Menus also from `tools/ipc-smoke.ps1 -Repeat 6` against
the Release host, two passes. Raw output: `docs/perf/perf-release-2026-11-26-before.json` and
`-after.json`. Old and new builds were compared side by side (tag
`backup/pre-perf-2026-11-26`).

**Retained change: blurred backdrops made from the wallpaper as drawn.** The decoded wallpaper
was kept beside the drawn full-screen copy only to remake the blurred backdrops; the drawn copy
(the picture laid out 1:1 over its color) gives the same pixels. One full-screen bitmap less:
14.7 MB at 2560×1440, ~33 MB at 4K, in both modes.

| Private memory (MB, core) | Before | After |
| --- | --- | --- |
| 1,000 items, start, median of 5 | 204.0 | 191.3 |
| 1,000 items, start, `memrun` 3-4 runs (range) | 201.0–203.0 | 187.0–188.8 |
| 1,000 items, cold start | 192.7 | 177.4 |
| 1,000 items, after menus and file changes | 165.7 | 151.6 |
| 2,000 items, cold start | 248.9 | 229.7 |
| 2,000 items, after rubber-band drags | 198.1 | 184.3 |

Screenshots of the same layout (two glass boxes, blur 20 and 60) from the old and new build:
0 of 1.6 M pixels differ. First paint, menus, drags and idle CPU unchanged within run-to-run
noise (first paint median 115.3 → 115.0 ms; idle CPU 0 ms in 10 s both). Desktop mode not
measured here; the same bitmap goes there (inferred, same code path).

**Retained: the menu view logs where its opening time goes.** Prefetched menus open in 18 ms
(ipc-smoke median, both passes): window 5.5 ms, commands and icons 2.6 ms, until loaded
~14 ms, flyout ~4 ms more. An icon cache would save at most the 2.6 ms; not done.

**Retained: shortcuts' own icons made ahead on STA threads in the cold scan.** Timing the loop
after `resolve_parallel` showed 590 ms for 161 images: 153 `.lnk`/`.url` icons
(`IShellItemImageFactory`) and their UAC-shield checks, one by one on the worker. They are now
made before the loop on the thumbnails' STA thread pool (`on_sta_threads`, 2-6 threads); the
loop takes what was made and falls back to the original per-item calls for anything missing or
failed (old path kept). Same for `IconsAt` (items coming back on screen). 1,000-item fixture,
3 runs each of the old and new exe: cold reconcile 1,305–1,313 → 856–872 ms, scan
1,232–1,238 → 783–798 ms; the 153 icons take 91–113 ms on the pool, the loop ~30 ms.
Screenshots pixel-identical (the 1,000-item fixture, and a fixture of regedit/notepad shortcuts
for the shields); `core-check` passes as before; `cargo test --release -p deskboxes` 15 passed.

**Retained: a new host warms a folder's and a picture's handlers.** The first menu of a type in
a fresh host pays for loading its handlers (a new host is started at sign-in and after each
recycle): measured per type, first vs second menu, the first file menu at all +76 ms (already
prefetched for the desktop's most common type, §22), a picture +86 ms, a folder +49 ms, others
+4–10 ms. The core now also sends `warm` for one folder and one picture on the desktop; the host
builds and drops those menus (the DLLs stay loaded and the class factories cached), keeps the
prefetch it holds, and skips a warm once a show is waiting. First menu in a new host, without →
with: folder 120–126 → 63–73 ms, picture 96–167 → 73–84 ms (two runs each).

**Final run** (`perf-check -WindowOnly`, `docs/perf/perf-release-2026-11-26-final.json`; first
run of the day → final):

| What | First | Final |
| --- | --- | --- |
| Cold reconcile, 1,000 items | 1,332 ms | 913 ms |
| Cold reconcile, 2,000 items | 2,466 ms | 1,580 ms |
| Private memory, 1,000 items, warm start (median) | 204.0 MB | 190.4 MB |
| Private memory, 2,000 items, cold | 248.9 MB | 225.4 MB |
| First paint, warm start (median) | 115 ms | 116 ms |
| Right-click held 100 ms → menu (from release) | 47 ms | 49 ms |
| Menu key → menu | 46 ms | 47 ms |

Menus, first paint, drags and file changes are unchanged within noise. Idle CPU read 15.6 ms in
10 s in the final run (0 in the first): one tick of `TotalProcessorTime`, which counts in
15.6 ms steps; the window (4-14 s after start) holds the wallpaper cache's write at 10 s.

**Tried and reverted:** `ID2D1Device::ClearResources` after the first scan freed nothing at that
moment and ended ~8 MB higher (Direct2D made its textures again).

**Measured, not changed:**
- Right-click → menu: 47 ms from button-up with a 100 ms press, 46 ms with the Menu key
  (Explorer's own: 65 ms); 129–133 ms for a click 80 ms after the pointer arrives with no hold
  (the build, ~45 ms for .txt warm, of which classic handlers ~35 ms, plus drawing). Item menus
  in the dev PC's own sessions: median 93 ms, p90 124 ms (core log, `shown in`).
- Startup at sign-in: first paint 402 ms, of which 235 ms waiting for `D3D11CreateDevice`.
- Cold reconcile (no snapshot): 1,349 ms for 1,000 items, 2,486 ms for 2,000 — about twice
  §3's numbers on the same PC (the fixture generator is unchanged since 2026-11-20). Of the
  1,000-item scan's 1,253 ms, 653 ms resolve the items on 8 threads; ~600 ms follow on the worker
  thread alone, giving the 161 new icon images to the items (`get_with` / `plain`); 539
  thumbnails then come in 816 ms on 6 threads after the scan.
- `core-check`: `keyboard.right` false in the old build too (the step reads the scene right
  after the key without waiting).

**Remaining bottlenecks (measured, not changed):**
- Menu window reuse: the 5.5 ms window and part of the ~14 ms first layout happen on every
  menu; a WPR trace of the host's UI thread during `ShowMenuView` would show how much a kept,
  moved window saves, before touching the menu lifecycle (§5's WinUI popup faults).
- Classic handlers in item menus: `QueryContextMenu` (the shell calling every registered
  handler) is ~31 of a warm .txt menu's ~41 ms; making the `IContextMenu` and reading its
  entries take under 1 ms (now logged per menu). Per-handler timing would need each shellex
  created by hand; Explorer pays the same cost (its menu: 65 ms).
- A right-click with no hold (122–136 ms from button-down on a warm type) is the ~50 ms build,
  which cannot start before the press, plus what a prefetched menu takes (~48 ms). An earlier
  hover prefetch (now 150 ms of rest) would cover more such clicks at the cost of more builds.
- First paint of a warm start: 28 ms prepare (label shadows 12 ms, 314 icon uploads one by one
  ~13 ms) and 14 ms paint; an icon atlas would remove most of the uploads.
- Memory in these runs includes a 14.7 MB copy of the wallpaper held for the cache written
  10 s after start (runs end at 2.5 s); with the cache present, a 10-item desktop measures
  102.6 MB private against 117.5 MB without.

## 24. Performance (2026-12-01): only what changed is drawn

Release builds of the commit before (10429d5, "old") and of this, in window mode on a hidden Win32
desktop of 2560×1440 (nothing shown, no menu host), driven with posted messages at 144 Hz; fixtures
of 100 and 1,000 files; the dev PC of §3. CPU is the process's, in % of one core; GPU from PDH;
frame times from the app's own counters. Menus, Settings and sign-in were not measured.

**Retained: a display list instead of redrawn frames** (`render/src/list.rs`, ARCHITECTURE §4).
Cause: an icon lit under the pointer, the selection rectangle, a dragged icon or a scrolled box
redrew all icons and labels of the screen (a sampling profile: 80 % of the UI thread in Direct2D and
its driver). Now a frame is recorded, compared with the one shown, and only the pixels under what
differs are drawn. Frame time, three runs each, alternating (lowest–highest median, then 95th
percentile; the display was off, which does not change what a frame costs):

| 1,000 files unless said | Old p50 / p95, ms | New p50 / p95, ms |
| --- | --- | --- |
| Pointer over icons, 100 loose | 1.63–1.76 / 1.94–1.99 | 0.40–0.42 / 0.66–0.79 |
| Pointer over icons, all loose | 14.07–15.88 / 16.5–18.7 | 1.17–1.19 / 1.61–1.66 |
| Pointer over icons in boxes | 4.54–4.75 / 5.45–5.78 | 0.55–0.56 / 0.94–1.03 |
| Selection rectangle, all loose | 13.52–13.55 / 14.4–14.5 | 0.90–0.91 / 1.00–1.04 |
| Selection rectangle, boxes | 4.62–4.67 / 5.40–5.62 | 0.75–0.76 / 1.76–1.87 |
| Dragging an icon, all loose | 13.48–13.88 / 16.2–16.4 | 1.04–1.06 / 1.58–1.68 |
| Dragging a box | 4.90–5.22 / 5.89–5.93 | 2.31–2.37 / 3.33–3.40 |
| Wheel in a box | 4.93–5.08 / 5.84–5.88 | 1.53–1.63 / 2.14–2.16 |
| Clicking icons | 4.34–4.47 / 5.47–5.53 | 0.67–0.73 / 1.56–1.70 |
| Typing to find | 5.86–5.92 / 10.6 | 5.06–5.15 / 7.83–8.10 |

At 144 Hz a frame has 6.9 ms: with 1,000 loose icons the old build could not keep up (about 70
frames a second), the new one uses a sixth of it. CPU and GPU, one run each with the display on:

| | Old CPU / GPU, % | New CPU / GPU, % |
| --- | --- | --- |
| Pointer over icons, 1,000 loose | 125 / 19.6 | 35.8 / 2.7 |
| Pointer over icons in boxes | 114.5 / 17.0 | 19.1 / 1.8 |
| Selection rectangle, 1,000 loose | 152.7 / 20.3 | 25.5 / 2.2 |
| Dragging an icon, 1,000 loose | 129 / 29.1 | 26.6 / 1.8 |
| Dragging a box | 128.7 / 20.7 | 108.8 / 10.8 (924 → 1,287 frames) |
| Wheel in a box | 126 / 20.9 | 56 / 4.5 |

**Retained: no spinning while the display is off** (`anim.rs`, `Paced`). `WaitForVBlank` comes back
at once then (100 waits in 47–68 µs), so anything that moved drew as fast as it could: the installed
0.1.9, with a clock's second hand and rain, took 68 % of a core with the monitor asleep. Same
layout on the bench, display off: 54 % → 0.19 %.

**Retained: widgets nobody sees are held** (`seen.rs`). A full-screen program, the lock screen or
windows over them held only some effects; a sweeping second hand never stopped. Covered: 3.40–3.54 %
→ 0.16–0.19 % of a core, GPU 1.8–1.9 % → 0.03–0.04 %. Visible (rain, second hand, media): 6.71–6.77
% → 2.97–3.02 %, GPU 3.73–3.79 % → 1.91–1.95 %.

**Retained, small:** a cheaper hash for the maps looked into in each frame (`core/src/fast.rs`;
frame 1.19–1.20 → 1.15–1.17 ms, 1,000 loose); texts of a list drawn together (box drags p95
3.80–4.22 → 3.56–3.76 ms).

**Retained without a measured gain (sign-in only):** the graphics device is begun before the log
file is opened; the watchdog starts the core before its own window and COM; the core gets the
above-normal start it was meant to have (a process started by an above-normal one is normal unless
asked otherwise: AboveNormal watchdog, Normal core before; AboveNormal both now). Warm starts are
unchanged (first paint 76.9–78.2 → 76.7–78.0 ms with 100 files, one of three at 100.6; 87.4–91.3 →
87.2–90.2 with 1,000), and so is memory (126.2–126.5 → 123.9–124.6 MB; 146.8–148.6 → 148.0–149.3).
In the last real sign-in log 2.1 s passed between the watchdog and the core; watchdog.log now says
where.

**Removed:** `Gpu::load_image`, `autostart::points_into`, the watchdog's unused `log` dependency, and
what the display list replaced (dirty areas and their callers).

**Checks.** `--check-frames` (each frame also drawn whole and compared): 1,956 frames of seven
workloads, none differing; 1,066 more over page slides, the sidebar, rolling up, renaming, dragging,
undo and search, and 529 of a box dragged by a raining widget: 1–4 pixels, at most 12 of 255, in 1–4
frames, where a part's edge cuts a streak of rain (its edge is smoothed otherwise). A test draws 120
random scenes in parts and whole; four faults put into the list on purpose all fail it. The same
posted input to both builds (34 steps: selection, keys, search, box move and size, undo, scrolling,
icon drags through Windows' own drag and drop, rename, delete, changes from outside, a restart):
the same scenes and saved layout in each step, but where icons from under a box go at a restart,
which the old build also decides by the files' ids (other ones in each copy of the fixture). The
watchdog's crash, hang, give-up and clean-exit paths, with its icon restore only logged. Not run: a
drop onto a folder (not recognised on the hidden desktop in either build), several real screens,
other scales than 100 %. `core-check` (Debug) passed start, exit,
selection, keyboard, drags, undo and tabs, then stopped at its text menu: its input had woken the
display, both menu hosts began anew (as they do then), and it sends no keys to a host it did not
see start. The menu's row matched; its list differed from the recorded one by a separator and
Properties. The picture shows the whole menu, the menu code is unchanged, and the old build was not
compared. Its cleanup also stopped the installed app's new host (which came back by itself): it now
stops only what runs from this build.

**Left:** whole-screen fades while typing to find (~7 ms, Direct2D's texts and pictures), a dragged
box (2.3 ms), and DirectComposition's own ~0.7 ms for each frame a widget moves.

## 25. Startup (2026-12-01): the desktop before the app is ready

Same PC, fixtures and hidden 2560×1440 desktop as §24, Release builds, warm, alternating, from the
process being created to what is on screen; "old" is the commit before §24 (10429d5). Median
[lowest–highest], ms:

| | Old | First picture | Live desktop |
| --- | --- | --- | --- |
| 100 files, 15 starts | 90.6 [87–105] | **22.9** [21–31] | 87.1 [84–96] |
| 1,000 files, 10 starts | 102.0 [97–118] | **25.5** [23–32] | 96.4 [92–108] |
| Sign-in's way (watchdog, core), 100 files | 97.0 [95–104] | **23.3** [22–28] | 86.2 |
| … exe files never run before | 231.8 [228–239] | **133.8** [128–138] | 196.5 |
| … the same with every core busy | 357.7 [341–393] | **241.9** [189–279] | 336.8 |

In the last three rows "old" is the old way with the new watchdog, which loads less: they
understate. About 103 ms of the fourth is Windows scanning a 7 MB program it has not seen.

**A picture first** (`desktop/src/still.rs`, ARCHITECTURE §9). Most of a start is the graphics
device (49 ms), which nothing shortens. The last desktop is kept as a picture (0.6–1 MB, made once
all has been at rest for 3 s: 4–15 ms of the UI thread, then a thread behind everything else) and
shown with GDI at about 15 ms; the first real frame replaces it. Widgets are shown as their glass
only (a clock that stood still would be wrong). A picture with another key than now (screens, DPI,
theme, icon size, wallpaper, version), or with Explorer's icons visible, is not shown. Switching
privacy mode, or importing settings, deletes it at once.

**Sign-in starts the app itself.** In the last real sign-in the watchdog had lost 2.08 s before it
could begin the core (each file a program opens just then is held 0.1–0.9 s, until Defender is up;
what holds it was not proven). Now the task starts the core, which makes its watchdog on a thread
(`guard.rs`, `--attach`), and the task's second action restores the icons if the core never came up.
Updates move an existing task over. Reads that were one after the other (settings, layout, snapshot,
pending update, wallpaper, log file) each have a thread (`ahead.rs`); the VC++ runtime is linked in
and the GPU DLLs load when called; Progman is looked for every 5 ms, not 200; Explorer's own start
of its taskbar no longer makes our windows anew; menus, verbs and the sign-in time wait for the
first frame.

**Tried, not kept:** the picture split into several windows (no gain), one code generation unit with
fat LTO (exe 4 % smaller, start unchanged).

**Checks.** The picture against the first real frame: 0 px differ (100, 1,000 in and out of boxes,
widgets and sidebar, two pages, two screens, privacy mode). An idle desktop with moving widgets
writes the picture once. `--check-frames` again: 2,798 frames of eight workloads, none differing; of
a box dragged by a drifting cloud, 0–4 of about 520 frames by 2–6 values, at most 24 of 255, where a
part's edge cuts the cloud's outline (the build before has it too; §24 saw rain only). In 1 of 100
starts the comparison drawing had a stray 4×2 block of noise that the kept frame did not (an RX 7900
XTX; not explained). The posted input of §24 to old and new, 7 pairs: the same but for the order of
loose icons after a restart, where the old build differs from itself in the same way. Watchdog, with
its restore only logged: second start, `--launch` while running, crash (restarted in 109 ms), hang
(14.7 s), given up after the fourth, clean exit, core gone before or while it is attached to (killed
12–45 ms in: always restarted), `--after` while running (8 ms), after a core that never came up
(restores after 10 s), and after one started meanwhile. A throwaway task: the second action runs,
and what the first started outlives the task. The picture window's exact setup under the real
Progman, 12×12 px: content shown, key color see-through. 136 tests pass.

**Not checked:** a real sign-in (the next one's `watchdog.log` and `deskboxes.log` tell), the
picture's handover on the real desktop, several real screens and other scales than 100 %, a desktop
with HDR. `core-check` was not run: it sends input to the real session.

## 26. Explorer's wallpaper (2026-12-02): not drawn by the app, live wallpapers

The desktop window drew the whole wallpaper itself, covering Explorer's. Now it is transparent where
nothing is drawn, and Windows' own wallpaper shows (ARCHITECTURE §3). On build 26300 DefView draws
it. The file is still read, at ¼ of its on-screen size, for the boxes' blurred glass only.
`DESKBOXES_DRAW_WALLPAPER=1` brings the old way back.

**Live wallpapers** (Wallpaper Engine, Lively): a window of another program under Progman or a
top-level `WorkerW`, covering at least half a monitor, is found through WinEvent hooks (no polling;
also 3, 10, 30 and 90 s after the start, for those that start at sign-in). Our windows are raised
above it. Over it the glass is the compositor's backdrop blur, which follows the moving wallpaper
without the app drawing anything. The saved picture of §25 is not shown over a live wallpaper.

**Measured** on the same PC, hidden 2560×1440 desktop, 100 files with widgets, warm, Release, 15
alternating starts, median ms or MB:

| | Before | Wallpaper drawn (fallback) | Explorer's wallpaper |
| --- | --- | --- | --- |
| Wallpaper step | 60 | 61 | 56 |
| First paint | 76.0 | 76.4 | 71.8 |
| First picture (§25) | 24.2 | 24.4 | 23.8 |
| Private memory after the devices | 52.6 | 52.5 | **39.4** |
| … after the first paint | 111.5 | 111.2 | **81.9** |

(An earlier build of the same change, another 15 starts: 106.3 → 75.0 MB, paint 73.5 → 70.4 ms.)

- **Memory:** about 30 MB less private memory per 2560×1440 screen; the full-screen wallpaper
  surface is gone.
- **Cache:** `wallpaper.cache` is 0.92 MB instead of 14.7 MB, and the saved picture 700 KB
  instead of 1,162 KB.
- **Start time:** about the same. With no cache the decode is the same 52–53 ms: a PNG cannot be
  decoded smaller. The start was never waiting on the wallpaper's drawing, so the gain is the
  memory, and Explorer's wallpaper showing as Windows draws it.

**Checks.**
- Real desktop, display off, user away (the installed app's window hidden for a few seconds each
  time):
  - Explorer's wallpaper shows through, with the boxes and icons as before.
  - A stand-in live wallpaper (a program of our own, moving stripes drawn with D3D, made a child
    of Progman as Wallpaper Engine does) was found 0.2 s after it appeared and "none" when it closed.
  - Put above the icon view, it was put back under our window within the same check.
  - The boxes' glass blurred the stripes and followed them: of 29 captures 30 ms apart, 13 showed
    the glass changed. Windows refreshes the backdrop in bursts; a running composition animation
    did not change that, so it was not kept.
- First found: the raise ran before the look, so the first live wallpaper stayed over our window
  until the next check. Now the look comes first.
- **Under the icon view** (where Wallpaper Engine and Lively put their window on 24H2+): in the
  Explorer that had run since sign-in, the stand-in could not be seen at all, ours or not. With the
  icons hidden, DefView drew the still wallpaper over it. Showing Explorer's icons made it show (96 %
  of the screen changed), and it went on showing once they were hidden again (99.75 %). Lively's
  users report the same: a live wallpaper missing while the icons are hidden, until "Show desktop
  icons" is turned on and off.
  - After an Explorer restart (icons hidden by the installed app first, the live wallpaper after,
    as at sign-in) it did not happen again, so what caused it is not known.
  - So the app does that once for each live wallpaper window under the icon view, when the icons
    are hidden by it: logged 28 ms after the stand-in came, the stand-in shown, and the icons hidden
    at the end. Explorer's icons can be seen for about a frame. That this cures the state itself
    was not seen, since it could not be made again; Explorer's own toggle did.
- Drawn and see-through give the same steps; their saved pictures differ only in the loose labels'
  text (ClearType, grayscale).
- `--check-frames` with `--see-through`: 1,056 frames, none differing.
- The posted input of §24, before against after: the same, but for the known order of loose icons
  after a restart.
- `cargo test --workspace` and `cargo clippy --workspace` pass. Clippy's one error, in §25's
  picture thread (`while b.desktop`), was fixed without a change in behavior.

**Not checked:**
- Wallpaper Engine and Lively themselves (not installed).
- The show-and-hide of Explorer's icons on the state it is for (see above).
- Windows before 24H2.
- Several screens with a live wallpaper on one.
- `core-check` (it sends input to the real session).

The stand-in's `0x052C` left a `WorkerW` child of Progman, as Wallpaper Engine's does, until
Explorer restarts. Explorer was restarted once for these tests, with no File Explorer window open
(after `taskkill /f` it did not come back by itself and was started again: about 45 s without a
taskbar while the display was off).

**With Wallpaper Engine itself** (2026-12-02, the user's PC): boxes docked at the top of the screen
had no blur; one docked above the taskbar had. A box touching an edge is drawn a little past it so
its corners there are square, and its pane of compositor glass reached above the window. A test
window (four panes over stripes, read with `PrintWindow`) showed it: panes inside the window blurred
fully (edge contrast 0.2 and 0.02, bare stripes 43), panes reaching 10 px above it let the stripes
through smeared (4.8 and 5.2) at either strength. Now each pane is only the part of it inside its
clip and the window (`glass::cut`), with square corners where it is cut; moved inside, the same
panes blurred fully. Not yet seen on the real desktop with Wallpaper Engine.

## 27. Data sources for the weather and stocks widgets (2026-12-02)

Asked for: sources to choose for the weather and the stock prices, a few presets, keys or addresses
where they are needed, and by default the one that tracks least; Yahoo not trusted.

**Chosen** (Settings › Widgets › Data sources, `Settings::sources`):
- **Weather:** Open-Meteo stays the default (no account, no key; the place's position is all it
  gets). Also MET Norway (Norway's weather service, no account; it requires a user agent that
  names the app, which every widget request now sends) and the user's own Open-Meteo server (an
  address: HTTPS, or HTTP on this PC).
- **Stock prices:** none until the user picks one, so nothing is sent by default; an existing stocks
  widget asks for a source and opens Settings at Data sources. Twelve Data and Finnhub with the
  user's own free key, or Yahoo (no key, unofficial). Stooq was dropped: its data now needs a key
  given out behind a captcha.
- Every widget request keeps no cookies and follows no redirect, so a key never reaches another
  host. Keys go in a header, never in the address or the log, and are left out of exports.

**How each works** (ARCHITECTURE §10, Widgets):
- MET Norway: `locationforecast/2.0/complete`. Its steps are UTC (hourly for about 2½ days, then
  6-hourly), made the place's hours and days through the place's time zone. A day's high and low
  come from every step and the 6-hour highs and lows; its weather is the worst of the daytime's,
  as Open-Meteo's daily code is. Symbols are mapped to WMO codes. It has no chance of rain outside
  the Nordic countries, so the days show none there.
- Twelve Data: one 5-minute series per symbol (78 prices a day). Its last price of the day before
  is not the official close (AAPL on 2026-12-01: 352.39 against 354.00, −0.33 % shown instead of
  −0.79 %). So its `quote` is asked once a day per symbol, and once more after the market closes,
  for the official closes and the name. The free plan's 8 requests a minute are kept to, across
  widgets; prices come at once and what the quotes add up to a minute later. Refreshed every
  10 minutes while a market is open, 30 otherwise: about 400 of the free 800 requests a day for 5
  symbols.
- Finnhub: `quote` (price, close before, time) every 5 minutes; `stock/profile2` once for the name.
  Its free plan has no series, so there is no line.
- A 401 is "The key was not accepted" on the widget, and nothing more is asked until the key
  changes. A 403 (a symbol the plan does not cover) only drops that symbol.

**Checked:**
- 7 unit tests (`widgets::sources`): addresses, settings, MET symbols, a MET forecast with an
  offset (days, hours, °F), Twelve Data's series and quotes (live, official closes, another day),
  Finnhub, a refused key stopping the rest.
- The parsers on real answers: MET Norway for Warsaw (88 steps: 24 hours, 7 days), Twelve Data's
  AAPL with the demo key.
- On a hidden desktop, the debug app with a weather and a stocks widget for each case: MET Norway
  and the own-server preset (`https://api.open-meteo.com`) gave 24 hours and 7 days; Twelve Data
  AAPL showed 351.19, −2.81 (−0.79 %), as Yahoo and Twelve Data's quote do; Yahoo 5 of 5 symbols;
  a wrong Finnhub key showed "The key was not accepted"; no source showed "Choose where prices come
  from"; an `http://` address for another host was refused. No key was in any log.
- Settings on the hidden desktop through UI Automation: the click on the waiting widget opened
  Widgets with Data sources in view; the combo boxes, the key and the address were saved; the key
  card and the address card came and went with the choice; the warning showed for the bad address.
- `cargo clippy`: nothing in the new code (the crate's 61 older warnings are unchanged).

**Not checked:** a real Twelve Data or Finnhub key (none here; the demo key covers a few symbols,
AAPL among them, and answers 401 for the rest), the 8-a-minute wait with more than 8 requests, Polish strings on screen,
and Settings' look (the hidden desktop's capture of the WinUI window was black).

## 28. Settings (2026-12-02): nothing made or sent without a reason

Asked for: a better Settings app, not by adding things: Home, nothing redrawn without a reason,
sliders not so eager that they could bring trouble, layout, speed and bugs.

**Measured first.** A test hook draws every page into a picture (`DBX_SETTINGS_SHOTS`, through
`RenderTargetBitmap`: it works on a hidden desktop, where `PrintWindow` gave black) and logs each
page's markup size and read time. With 3 boxes and 7 widgets: Widgets was 280,153 characters and
68 ms to read, every other page 54,000 or less and 12 ms or less; Boxes 36,804. Opening Settings:
109 ms to the window, about 900 to the first frame.

**What was made or sent for nothing, and what it does now:**
- **Closed groups had all their cards.** A widget's or a box's group closed still had every control
  in the page (most of the Widgets page). Now a closed group has an empty panel, and its cards are
  made when it opens (18 ms for a weather widget's), and made again when it opens after being
  closed. Widgets: 33,781 characters, 9 ms to read; Boxes: 3,916 and 1 ms.
- **Every slider step was sent, and answered with everything.** A drag sent a value per pointer
  move; the core applied each (a look change makes new text formats, a box's change a layout
  change) and, for a widget or a box, sent Settings its whole state back at once, which Settings
  then compared and set again. Now Settings sends a repeated value at most every 90 ms, the last
  always (60 steps of a drag: 12 sent, the last one the final value). A number, or a color from the
  picker being dragged (`live`), is not answered at once: the state is sent once the changes pause
  (the 400 ms there was already, with the button up). A toggle or a choice is still answered at once,
  since it can change what the page shows. The desktop's own color picker sends at most every 50 ms.
- **A refresh made the whole page again to read its values.** When only values had changed, the new
  page was still made (up to 68 ms) to copy values from. Now they are read from the markup itself:
  0.5 ms on Widgets. A test mode reads the page the old way too and logs any difference; none was
  seen.
- **Home's map was part of the page.** A box moved changed the page's markup, so Home's cards were
  all made again. The map is a part of its own now, made again alone (1 ms), and the wallpaper under
  it is not read again while it is the same picture (it faded in again each time).
- **Home's counts went stale.** Settings opened before the first scan said 0 icons until something
  else changed: the counts, the boxes' places and colors and the wallpaper were not in what the core
  compares before telling Settings. A second, cheap comparison (a hash) now tells an open Settings
  after a scan, a layout change or a new wallpaper, once things settle.
- Swatches and the Look presets' frames were set again at every refresh; now only when they change.
  A page coming in was made twice as markup (once to show, once to compare); now once.

**Also:** the Icons count on Home opens Look › Icons, as the other three counts open their pages.
"Boxes: 3 · icons: 100" on Desktop pages reads "Boxes: 3 · Icons: 100".

**Checked** (debug build, fixture of 100 icons, a profile with 3 boxes and 7 widgets, hidden desktop):
- Every page drawn and read again, no XAML failure in the log: Home, Widgets and Boxes look as in
  the pictures from before; Look, Select and Desktop pages looked at.
- UI Automation: a widget's group opened (3 sliders, 7 switches in it), a switch turned off and on
  (values set in place, no page made again), the group closed and opened again (its cards made
  again), a box's group on Boxes; the Icons count opened the Icons page.
- A drag of a widget's corner slider and of a box's opacity slider, 60 steps 10 ms apart
  (`DBX_SETTINGS_DRAG`, a test hook: UI Automation's own value changes take 2 s each there): 12
  values sent each, about 94 ms apart, all 12 applied by the core; no refresh during the drag apart
  from one that the hook's 500 ms pause after its first step let through.
- Home's counts: a fixture of 2,000 icons, Settings opened at start (before the scan ended): Home
  said 0 icons, then 2000 by itself 2.2 s after it opened, set in place (0.3 ms).
- `cargo test -p deskboxes-core`, `cargo check`/`build -p deskboxes`, `build.ps1 -Only shellhost`.

**Not checked:** a real mouse drag (only the hook's steps), the color picker's ring dragged (the
`live` mark is read from the code), a box dragged on the desktop with Home open (the map's own
part was made at open and on every page visit, not seen made again), light theme and Polish on
screen.


## 29. Now playing (2026-12-02): the cover and the play button

Found with a real player on the user's PC: after previous or next the cover was often the last
song's, and a pause showed play, pause, then play.

- **Cover.** It was read only when the title, artist or album changed. Apps send a new song's title
  first and its cover a moment later, with another "changed": by then the text was the same, so the
  late cover was never read. Now it is read whenever the app says something changed, and again 1 s
  and 3 s after a new song (for apps that change it without saying so). It is made into a picture
  only when its bytes differ from the one shown.
- **Play and pause.** Right after the button the thread read the app's state, which still said
  "playing" (the app had not paused yet), and showed it. Now it does not read right after a button
  (the app's own "changed" comes first, else it looks after 1 s), and what was asked is shown until
  the app says so, at most 2 s; then what the app says. The bar stops where the song is, not where
  it was last told.
- **Between songs** an app saying "changing" counted as paused (the button flashed play); now it
  keeps what it was.

**Checked:** unit tests for the held state, "changing", and the cover's bytes; `cargo clippy`.
**Not checked:** a real player (Spotify, a browser) on this build; a stand-in session would have
shown in the user's own widget and Windows' media flyout while they used the PC.


## 30. Settings Home (2026-12-02, unattended): your desktop, live

Reverted on 2026-12-03 at the user's request: see §33.

Asked for: a Home "that will make people say wow", for new users, daily users and people seeing it
in pictures alike. What the user chose: their own desktop as it is now at the top, with a greeting
and the desktop in a line on glass beside it; every feature in a reel of cards with its clip below;
the 4 count cards gone (their numbers are in the status line); a click on a box opens a small
flyout right there; quick actions, all features and the shortcuts kept. The old one was "boxy and
flat". Design: `docs/superpowers/specs/2026-12-02-settings-home-design.md`.

**The picture is drawn by the app itself.** Settings asks for it at its size (`setting` scope
`home`, key `hero`); the core records each screen's frame as the still picture does
(`shot_lists`: selection and hover cleared, glass from the backdrop, widgets with their contents,
no wallpaper), draws it at Settings' scale, and a writer thread at the lowest priority encodes the
files (WIC: PNG for the desktop, JPEG for the wallpaper and its blurred copy) and sends `hero`
itself. So it looks exactly like the desktop: glass, tints, Blend, widgets and the privacy look.
A change on the desktop draws it again 300 ms after the last one, at most every 600 ms, and only
while Home is shown; a widget ticking inside its part does not count (`sign_outside_parts`). Each
icon is a marked run of the display list (`Dc::mark`), so the same recording also gives the
opening's layers: boxes without icons, the icons alone, and the icons that stay put.
- Recording and drawing: about 0.5 ms and 4–5 ms (debug, 84 icons, 5 boxes); written in 5–7 ms
  (about 80 ms the first time, with the wallpaper and its blurred copy).
- The last message is kept (`hero.json`, and in Settings' data), so an open shows the last picture
  at once; its file names carry a time-based generation, so WinUI never shows an old one from its
  cache.

**The page.**
- **Top:** the wallpaper blurred behind everything, the desktop on the right (all screens side by
  side), and on the left the glass panel: "Deskboxes · version", a greeting by the time of day, the
  status line ("84 icons in 5 boxes · all tidy") and the actions (Sort, the page's one accent
  button; Save layout; Rules). An update ready shows a pill there.
- **Narrow window** (under 640): the panel goes under the picture.
- **Boxes on the picture** are buttons named after their boxes. A click opens a flyout with the
  name, color swatches, transparency and More (that box's group on Boxes). The changes go to the
  desktop at once and come back in the next picture.
- **Opening:** the first time Home opens after an install or an update, the boxes fade in over the
  wallpaper, up to 80 icons fly into their places from all over the screen (staggered, 0.7 s each,
  composition animations), then the picture shows. Other opens settle in 0.3 s, and the replay
  button plays the opening again. Nothing moves when Windows' animation effects are off.
- **Slight parallax** on the pointer (the desktop ±6 DIP, the glass ∓2).
- **Reel:** cards snap one at a time, with ‹ ›. The front card's clip loops by itself (only while
  the reel is in view and the window active), the others play on hover. Features not set up yet
  come first, marked "Try it". That is worked out by the core from the layout and settings, and
  from first use of search, boxes above windows and privacy mode (`home_tried`).
- **Shortcuts:** one card of keycaps.
- **Polish:** only "Dzień dobry" and "Dobry wieczór".

**Found and fixed while checking:**
- Code-made `Border`s with rounded corners and an `ImageBrush` drew nothing (in RenderTargetBitmap
  at least), so the picture's screens are square.
- Renaming a box in the flyout rebuilt the box buttons and closed the flyout. The buttons are now
  kept while the same boxes are there.
- Picking a color set up the Colors feature, which moved its card in the reel, so the whole page
  was made again (flyout closed). The reel's order is now kept while the window is open.

**Checked** (debug build, fixture of 84 icons, hidden desktop, no visible window):
- The opening: frames at fixed moments (boxes fade in, icons in flight, the final picture). The
  static picture with its boxes. The whole page in dark, and light with Polish. 640 wide and back.
  Animations off: no opening, no replay button.
- UI Automation on the flyout: name, a swatch and the transparency slider. Each was sent
  (`sent box|12|…`), with a new picture about 320 ms later; the page was not made again and the
  flyout stayed open.
- `--still --check-frames` twice: `CHECK still … 0 px differ`. With Home open and boxes changed
  from the flyout, 9 frames checked, 0 differ.
- Opening speed:
  - first frame 242 ms on a new profile against 220–250 ms before;
  - Home's markup 54,637 characters against 54,712, made in about 1 ms;
  - the picture comes about 100 ms after it is asked for, once the page is drawn.
  - Runs with a 5-box profile showed the first frame at about 600 ms: that is the menu prefetch
    that a fixture run starts at the same moment (`prefetch waited … in the UI queue`), not Home.
- Unit tests: the flying icons spread over all, the blurred copy, the encoder, `rules::pending`, the
  status line's Polish plurals. `cargo test` for core, i18n, render and deskboxes; `cargo clippy
  --workspace` (no new kind of warning).

**Not checked:** two screens side by side (no second screen on the hidden desktop), a real pointer
for the parallax and hover clips, Narrator itself (the names and help texts are read through UI
Automation), the opening on a real display at full frame rate, a Release build.

## 31. Settings Home put back (2026-12-03)

The user saw §30's Home and asked for all of it to go. Home is the round-26 page again (§28): the
banner picture, three buttons, the desktop map with its four counts, the 14 feature tiles whose
clips play on hover, and the shortcuts.

- Rebuilt from the edits recorded while §30 was made (it was never committed). Every line the
  session read of `Settings.cpp` before that change matches the file now.
- Gone with it: `hero.rs` and the `hero` message (`Settings.h`, `Ipc.cpp`), the `setting` scope
  `home`, the display list's marks (`Dc::mark`, `pixels_where`, `sign_outside_parts`),
  `rules::pending`, the `home_intro` and `home_tried` settings, `home_status` and the new strings
  (the eight old ones are back), box settings reaching other screens' pages, and the test hooks
  `DBX_SETTINGS_HERO`, `_NO_ANIM` and `_THEME`.
- Docs: SETTINGS-DESIGN and ARCHITECTURE §11 are as they were; TESTING B.22 items 103–106 are gone.
- Checked: the unit tests of core, i18n, render and the app pass; clippy adds no warnings; the Debug
  build (with the host) builds. On a hidden desktop, Settings opens on the old Home with its map
  and counts (`Home's map made`), and `--still --check-frames` reports 0 px differ.

## 32. Weather effects put back (2026-12-03)

The user disliked the remade weather (its clouds, the drops on the glass) and asked for all of it
to go. The weather widget is as it was before 2 Dec: its own timer (33 ms), the old pictures and
sky; the rest of the widget work (data sources, the sidebar, performance) stays.

- Rebuilt from what the session recorded before that work began: `weather.rs` from its reads (the
  whole file), `crates/render/src/list.rs` and `lib.rs` from Claude Code's own saved copies, and
  the scripted edits to `widgets/mod.rs`, `gfx.rs`, `app.rs`, `draw.rs` and `screens.rs` undone
  one by one, newest first.
- Gone with it: `weatherfx.rs`, the display list's `Rain` and `Paint::Across`, `Dc::sprite`,
  `fill_with_backdrop_a`, the timers taken before each frame (WM_TIMER peek), the cloud icon's
  union outline, and `encode.rs` (only the weather's test pictures used it).

## 33. Round 33 (2026-12-06/07, unattended): palettes, outlines, audit, faster menus

All committed locally on `marketing-and-telemetry` (nothing pushed); `out\Release\DeskboxesSetup.exe` is built from the last commit and not installed.

- **Done as asked:** welcome replay, beta updates (`0.2.0-beta.N`, AGENTS.md), the search pill (move, resize, collapse), Settings window and widget sidebar color schemes (plain colors; Windows is the neutral look), outlines for both (the scheme's outline color, the accent or any color, and a width), crash logs that name the crashed thread's calls, symbols kept in `out\symbols`, privacy mode readable on light wallpapers.
- **Code audit (one pass):** fixed: Settings' refresh after a held slider never came; a dialog the host failed to show (or one open when it ended) blocked every later dialog; Explorer tooltips could show names after privacy mode came on; a folder box's Sort by found nothing in paths with non-ASCII capitals; the core's log grew without limit while running; a settings file held open for a moment was replaced by defaults; an installer download's 404 read as "nothing published"; cut-short downloads stayed on disk. Removed dead code (30 strings, unused file operations, wire fields).
- **Faster menus:** the installed copy's log showed about a quarter of menus built at the click (130-150 ms), mostly a second right-click within a second or two of closing one. A menu closed with nothing picked now keeps its built shell part for the next right-click on the same place (138 → 16 ms in the hidden-desktop check). A right-click while a menu is open no longer waits 130-180 ms for the open one's Closed (about 190 → 38 ms to the next menu).
- **Not verified on screen:** checks ran on a hidden desktop only (the PC was unattended with its screen off). Real right-click feel needs the new build installed.

## 34. Beta 1 bugs (2026-12-10, unattended): live wallpapers, menus, search, icons

Codex did the Settings icons (branch `settings-icons`, merged); the rest was done here, with Codex as a reviewer (`codex exec`, read-only).

- **Start over live wallpapers.** The sign-in log showed the wallpaper read taking 2.9 s every time: Wallpaper Engine writes its picture for Windows under a new random name at each sign-in, so the cache keyed by path never matched. The cache key is now the file's bytes (length plus a hash of all of it). The first frame waits at most 0.3 s for the picture (not at all over a live wallpaper). The picture of the last time is made over live wallpapers too, and stays over the desktop until the glass is on screen (`glass_up`) or the picture is read. Re-asking for the glass gives up after a few tries. The first scan is asked for before the first frame. Restart over Wallpaper Engine on the dev PC: first frame at 65–88 ms, icons placed at 138–169 ms (they were at 4.2 s).
- **Codex review findings, all verified and fixed:**
  - the slow-read timer was killed at its first tick and never set again;
  - the UI thread could join a stuck read after 15 s, and now never does;
  - the cache key hashed only the first and last 64 KB;
  - the picture of the last time could flicker while the other screens' wallpapers were read;
  - Properties was not last when our own bottom entries were added.
  Checked on the hidden desktop with `DBX_TEST_WALL_DELAY_MS` at 2.5 s and 17 s.
- **Exit crash, found while testing.** Every exit ended in fail-fast 0xC0000409: the `Gpu` in the App's thread-local was dropped after the render caches' thread-locals, and `with` panicked in a destructor. Those paths now use `try_with`, and the app exits with code 0.
- **Context menu (Settings › Personalization › Context menu)**, verified against Explorer on 26300.9974 for a .txt and a folder, each switch alone and all together:
  - turned-on verbs Send to, Print and Create shortcut appear just before Copy as path;
  - DemoteTopBar moves Cut, Copy, Rename, Share and Delete into the list after the opening entries, between dividers, with their shortcuts;
  - MoveProperties makes Properties the very last entry.
  The switches are read at every menu. CloudStorageActions changed nothing for local files. Notes are in `menu_policy.json` (`_customizableMenu`).
- **Search field** (3f94190): centered magnifier, Settings follows a drag, snapping with guides, sizes, Ctrl+F hint, color schemes and look.
- **Menus** (4ae689f): no double dividers; highlight and dividers visible in every scheme.
- **Not run:** the second and third core-check runs (interrupted; on-screen input woke the monitor). The first run passed every interaction check. A real sign-in with the new build has not been seen yet: read `PHASE startup_steps` in deskboxes.log after the next sign-in.


## 35. UI rework and Lucent widgets (2026-12-10/11, unattended)

Committed locally on branch `ui-rework` (from `marketing-and-telemetry`, last commit 6ef2c9d). Nothing pushed or released. The Release installer was built from that commit and installed quietly on the dev PC. Design notes are in docs/UI-REWORK.md.

- **One host window, several faces:** Settings; **Box settings** (a box's right-click menu now has only "Box settings…", plus "Up" in a folder box's subfolder); the **widget gallery** (Add, add to the sidebar, or drag a picture onto the desktop; the core follows the drag, timer `T_GALLERY`); **Setup** (welcome, look, desktop, widgets, try it).
- **Setup** replaces the Welcome tour. New installs get it after the first sort. Existing users get a one-time offer on Home. Settings › App › Setup runs it again. Choices apply as they are picked.
- **Whole-look presets:** Windows (new installs' default), Frosted glass, Paper, Night, Classic (the old default). Boxes still on the old default glass follow a new look on every page.
- **Settings navigation regrouped:** Desktop, Appearance, Widgets, Sorting rules, Layouts, App. Per-box controls moved out of the Icons, Blend, Hide and A–Z pages into Box settings.
- **Widgets from Lucent (MIT), built by Codex:**
  - AI usage (Claude Code and Codex, opt-in per service, read-only);
  - Quick controls;
  - Clipboard history (memory only);
  - Screen time;
  - GitHub (token in DPAPI).
  Merged with drawn gallery previews and centered empty states. PRIVACY.md and THIRD_PARTY_NOTICES were updated by Codex.
- **Codex review:** 14 findings, all fixed in 6ef2c9d:
  - gallery drag polling and multi-screen targeting;
  - tab removal guards and Lock everything;
  - Layouts missing from the navigation;
  - tab box colors and custom colors;
  - parked pages and new looks;
  - disabled rule checks;
  - setup flag timing;
  - screen time's last write at exit;
  - Home map links;
  - the folder-box View entry;
  - blur on solid looks;
  - CRLF.
- **Checks run:** core 86 and desktop 72 tests pass. UIA flows on a hidden desktop all pass:
  - Boxes → Box settings → lock, add and remove a tab → All settings;
  - Widgets → gallery → add, add to the sidebar → widget settings;
  - App → Run setup → Paper → desktop switch → widget → Done closes.
  XAML captures of every face were checked.
- **Not verified:**
  - the gallery drag onto the desktop (it needs real mouse input);
  - Quick controls, Screen time and the AI and GitHub services on live hardware and accounts;
  - anything on the real screen (the monitor stayed off).

## 36. Start picture removed; app icon size (2026-12-14)

- **The saved picture of the desktop at start is gone** (`desktop/src/still.rs`, §25; the `--still`
  switch). The user saw it over Wallpaper Engine at every sign-in: a GDI picture cannot blur what moves,
  so the boxes' and widgets' glass in it was a blurred copy of Windows' still wallpaper, for about
  1.5 s (sign-in log: shown at 0.43 s, gone at 2.0 s). It was meant to be left out over live
  wallpapers, but §34 turned that on to hide a 4 s delay that the cache fix in the same round removed.
  A start now shows the desktop with its first frame; an old `still.bin` is deleted at start. What
  stays from that module: Explorer's icon view put back under our windows while Explorer starts
  (`App::over_icons`), and the monitor list for live wallpapers (`live.rs`).
- **Live wallpapers shown after the start are found at once:** a global `EVENT_OBJECT_SHOW` hook
  besides the parent-change one (Wallpaper Engine gives its window to Explorer hidden), and two more
  looks a second apart. A stand-in window was found 161 ms after it showed; before, not until a
  timed look (35 s at one sign-in).
- **App icon:** the drawing filled 75% of the icon's width (12 x 10 px at 16 px) while Windows' own
  icons fill all of it. `tools/make-icon.py` cuts the masters to the drawing and fills the square
  but for a 1.5% margin: 16 x 14 px at 16 px, 32 x 26 at 32. Compared by eye with Explorer, Notepad
  and Firefox at 16-32 px on dark and light backgrounds.
  The detailed drawing (page and pointer) was used only from 64 px, a size Windows hardly
  shows; its page and pointer read from 32 px, so it is used from there, the simple one up to 24.
- **Snapping:** a box, widget or the search bar held at a snap no longer follows small moves of
  the pointer and glides back; it lets go once taken twice the catch distance away (`SnapEase::hold`).
- **Search bar menu:** Move removed (the bar is moved by dragging it).
- **One lock wording:** boxes, widgets and the search bar say "Lock in place" (all three stop moving
  and resizing). Locks, Hide all and Privacy mode are their own Settings pages again (merged in
  round 38, which put Locks under privacy, where it does not belong).
- **Icon cache:** Settings › General › Advanced › Icon cache › Rebuild (asked first). The Restart
  Manager took 30 s (Explorer's process lived on ~25 s after its windows were gone), so: Explorer's
  own Exit Explorer (`WM_USER+436` to `Shell_TrayWnd`), folder windows closed, any Explorer left
  after 3 s ended; the card shows each step with a bar. First version: closed through the Restart Manager, `%LOCALAPPDATA%\Microsoft\Windows\Explorer\iconcache_*.db` and
  `IconCache.db` deleted, Explorer started again (by us if the taskbar is not back in 8 s), then
  `SHCNE_ASSOCCHANGED` and `FileIconInit`; Deskboxes reads every icon again as at a size change.
- **Privacy mode on widgets:** a widget whose contents it hides crossfades into the hidden look
  (both drawn) instead of fading out to nothing and the hidden look fading in.
