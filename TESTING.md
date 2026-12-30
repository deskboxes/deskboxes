# Deskboxes — testing (Phase 1)

Two parts:
- **A. Automated checks.** The scripts the unattended run used. Re-run them after changes.
- **B. Manual checklist.** Numbered, so results can be reported back as "B7 ok, B12 fails: …".
  Section B.11 is for the end user's PC.

## Safety first (read before any real-desktop test)

- **Panic command:** `deskboxes --restore-icons` (in the folder with `deskboxes.exe`). It stops
  the watchdog and the core, and shows Explorer's icons. It prints `native icons visible=true`
  when done.
- **Without our files:** right-click the desktop → View → Show desktop icons. That is Windows' own
  setting, and Deskboxes only switches it.
- **Uninstall:** `deskboxes --uninstall`. It restores the icons and removes the autostart entry.
- **Turn off without uninstalling:** the desktop background menu → Deskboxes → Deskboxes
  settings → General → Turn off Deskboxes. It stays off across reboots (autostart does not bring it back). Starting Deskboxes
  from the Start menu, or setup's "Open Deskboxes now", turns it on again (`--enable`).
- **Layout and data live in:**
  - `%APPDATA%\Deskboxes\` for settings, layouts and backups
  - `%LOCALAPPDATA%\Deskboxes\` for the snapshot and logs in `logs\`
  - Deskboxes never writes into a Desktop folder.

Build first with `.\build.ps1 -Release`. Binaries:
- `target\release\deskboxes.exe`
- `target\release\deskboxes-watchdog.exe`
- `out\Release\shellhost\deskboxes-shellhost.exe`, plus the Windows App SDK files next to it

The core finds the host in `out\<Config>\shellhost\` when run from the repository.

---

## A. Automated checks (fixture mode, own windows only)

These scripts follow three rules:
- They run the app **non-elevated**, through `tools\run-as-user.exe`.
- They act only on generated fixtures in `%TEMP%`.
- They send input only to their own windows. `TestInput.Allowed` refuses any click or key that
  would land on another process's window.

| Script | What it checks | Result 2026-11-19 |
|---|---|---|
| `tools\core-check.ps1` | 1,000-item fixture with 2 boxes and a tab pair. Covers: click / Ctrl+click / rubber band / Ctrl+A / arrows; drag into a box, undo, drag on the grid; tab switch; context menu for `.txt` compared with Explorer's recorded menu; background menu; rename, drop onto a folder and delete through the shell; persistence across restarts | all pass |
| `tools\perf-check.ps1` | the §7 numbers, Release (REPORT.md §3) | see REPORT |
| `tools\watchdog-check.ps1` | crash → icons restored and restart; hang (suspended core) → detected after some 25 s and restarted; a stall of 17 s left alone; gives up after 3 restarts in 150 s; `--restore-icons` stops both | all pass |
| `tools\checks\monkey.ps1 -What settings` / `desktop` (`-Seconds`, `-Seed`) | random presses in Settings, random use of the desktop: crashes, hangs, slow answers, leaks. A stress test: ask first, one at a time, nothing else running | no crash, `hangs 0`, `slow 0`; a pixel or two off by a shade (`CHECK … worst` under 20) is known |
| `tools\real-desktop-check.ps1` | **real desktop**, short: cold and warm start, each exiting by itself after 3 s; samples every ~20 ms for an empty desktop; restore verified by query | 0 empty-desktop samples; icons restored |
| `tools\menu-key-check.ps1` | regression check: menu opened with the Menu key, closed, then a right-click; the shell host must survive | pass, 3 of 3 rounds |
| `tools\menu-probe.ps1` | **diagnostic**: Windows' own menus read through UI Automation (Explorer window on a fixture, plus the real desktop with `-Desktop`) | — |
| `tools\menu-dump.ps1`, `tools\menu-view-check.ps1` | our menus (model dump; WinUI view) diffed against the probe | 23 of 24 identical |

Run `tools\menu-focus-check.ps1` after a Release build to check repeated right-clicks.
It watches for even a brief foreground switch to the fixture between menus. On the real
desktop that switch can raise Explorer's desktop above the taskbar. The default is
`-Mode auto`. Use `-Mode press` and `-Mode release` to check the other opening modes.

Switches of the app for tests: `--check-frames` draws every frame whole as well and logs
`CHECK frame N differs` where the parts drawn again give other pixels (falling rain and drifting
clouds can differ by 1–6 values, at most 24 of 255, where a part's edge cuts their outline);
`--watched` keeps widgets moving on a desktop nobody sees (a hidden one counts as unseen).
`--see-through` makes a `--window` run leave the wallpaper out, as the desktop does (what is
behind the window shows). `DESKBOXES_DRAW_WALLPAPER=1` makes the desktop draw it again.
`DESKBOXES_LIVE_GLASS=1` with `--see-through` takes that wallpaper for a live one: the glass is the
compositor's, the blurred copy over it until the log says `live glass on screen`.

Motion is looked at frame by frame. In a Debug build `DBX_FRAMES=<folder>|x|y|width|height|from ms`
saves that part of every frame drawn, and logs where quick paste and the Space preview are scrolled
in each (`FRAME`). `python tools\checks\frames.py <folder> x y w h` says for each frame how far the
part moved and how its brightness changed: a glide moves a little in every frame, a flash shows as a
step in brightness.

Fixtures: `target\debug\fixture-gen.exe create <dir> 1000 [--public <dir2> --dups 10]`
creates them, and `... remove <dir>` deletes exactly what was created. The tool refuses Desktop
folders.

One-command fixture session (window mode, your own desktop untouched):

```powershell
.\target\debug\fixture-gen.exe create $env:TEMP\dbx-try 1000 --public $env:TEMP\dbx-try-public --dups 10
```

```powershell
.\target\release\deskboxes.exe --desktop-dir $env:TEMP\dbx-try --public-dir $env:TEMP\dbx-try-public --window --diagnostics
```

```powershell
.\target\debug\fixture-gen.exe remove $env:TEMP\dbx-try
```

Widgets in motion (`tools/checks/widgets.py`): the Bluetooth widget and System monitor in all sizes, a device that connects,
Quick controls in all sizes and as it is used, GitHub with other time ranges, square sizes and spacing at 100, 125 and 150%, the buttons of widgets that are not set up yet, Mica and Acrylic of boxes and widgets, what changes where the pointer
is, long lists as they scroll, and the light on a song's words, photographed as often as it goes on a desktop nobody sees. Look at the pictures in
`%TEMP%\deskboxes-widgets`.

```powershell
python tools\checks\widgets.py
```

For [#15](https://github.com/deskboxes/deskboxes/issues/15), run
`python tools\checks\widgets.py showdesktop clockresume above`. The first test minimizes
the overlay on a private desktop before it has acquired foreground focus. It checks that
the boxes return, the clock ticks, double-click works and the sidebar opens.

Settings that can get in each other's way (`tools/checks/combos.rs`): about 30,000 made-up desktops a
minute, each with its own settings, screen, boxes, icons, widgets and search. Checked: where titles, tabs,
icons, names, the search and the sidebar are, what a click on an icon is on, that all of it can be drawn, and
that a box's texts can be read. Nothing is shown and the graphics card is not used.

```powershell
cargo build -p deskboxes --features settings-check
```

```powershell
python tools\checks\combos.py 200000 6
```

`act` does 30 things at random to each desktop instead, as with a mouse and a keyboard (drags, menu entries,
settings, pages, tabs, widgets, undo): after each one every icon is in one place, boxes are on the screen and
no icon is under one. Now and then the pointer goes somewhere, and what is drawn again for that alone is
compared with the whole desktop drawn again. It reaches no file, no clipboard and no other program.

```powershell
python tools\checks\combos.py act 200000 6
```

`snap` drags a box, a widget and the search field across each desktop: they stay where they may be and
where they are let go, every line shown goes through what is dragged and through something on the page,
and none is left afterwards. `$env:DBX_PICTURES` = a folder: seven pictures of such
drags there, too. It also checks the ways back: Esc while a widget is moved or resized, the question before the
clipboard history is cleared, Undo for cleared tasks, a deleted page and the search field's place, and that
another language is shown at once. Its
pictures `snap-list-*` show the widgets' lists scrolled: a row that partly fits is there, cut off at the widget's edge,
and the last one ends at the bottom.

```powershell
python tools\checks\combos.py snap 9000 4
```

Fuzzing (`tools\fuzz.ps1`): what Deskboxes reads from outside, changed at random millions of times — layout,
settings, export and snapshot files, web answers, what is typed, file names, the installer's payload, and how a music player tells where the song is. Checked:
no crash, no endless loop, no absurd use of memory, and what each target promises (what is saved is read back
the same, every icon has one place, an address checked is the one connected to). Nothing is shown and nothing
needs installing. What it finds is made small and kept in `target\fuzz\<target>`; `-File` runs one such input
again. The targets are tests named `fuzz_*`, next to what they test; `cargo test` runs each briefly.

```powershell
.\tools\fuzz.ps1 -Seconds 60
```

Damaged files in the app itself: it is started twice, on a desktop nobody sees, on each file that once stopped
it and on layouts the fuzzer made.

```powershell
cargo build -p deskboxes
```

```powershell
python tools\checks\damaged.py 60 4
```

---

## B. Manual checklist

Run on the real desktop unless noted. Start with
`target\release\deskboxes-watchdog.exe --launch` (the Start menu's way: the watchdog starts the
core). Sign-in starts `deskboxes.exe --with-watchdog`, which starts the watchdog: after a sign-in,
`watchdog.log` says `attached`, and `deskboxes.log` `PHASE first_paint` and what
was waited for (`Explorer`). To test autostart itself, run `deskboxes --install-autostart` once, and undo it
afterwards with `deskboxes --uninstall`.

Note what you see, and for timings whether it *felt* instant. The diagnostics overlay
(Ctrl+Shift+F12, or `--diagnostics`) shows frame times, item counts and startup phases.

### B.1 Start, first paint, hiding (§3 items 2–4)
1. First start (no snapshot yet): Explorer's icons stay until our icons are drawn, then switch.
   No empty desktop at any moment, and both sets never show at once for more than a blink.
2. Second start: the switch happens within about 0.1 s of launch.
3. Your existing icon arrangement was kept: positions imported from Explorer on the first run.
4. Win+D, then Win+D again: our icons stay visible on the desktop.
5. Peek (hover the far right of the taskbar, if enabled): our icons behave like Explorer's.
6. Virtual desktops (Win+Tab → new desktop): icons are visible on each. *UNVERIFIED.*

### B.2 Safety net (§3 item 3)
7. Task Manager → end `deskboxes.exe`. Within about a second Explorer's icons come back, and
   then Deskboxes restarts (the watchdog). Repeat 4 times within a minute: after the 4th, it
   stays stopped with Explorer's icons visible.
8. `deskboxes --restore-icons`: everything stops and Explorer's icons are visible.
9. Explorer restart: `taskkill /f /im explorer.exe`, then `start explorer.exe`. Our icons come
   back on the new desktop, Explorer's stay hidden, and no empty desktop remains.
10. Sign out and back in (autostart installed): no flash of Explorer's icons at logon. The picture
    of the last desktop gives way to the live one without a visible change; icons and menus work.
11. Disable Deskboxes from the background menu: icons are restored, and it does not come back
    after sign-in.

### B.3 Icons and labels (§3 item 5)
12. Icons match Explorer's: type icons, shortcut arrows, program icons, folder icons, OneDrive
    status overlays.
13. Labels: two lines with an ellipsis; the full name when selected; Polish diacritics correct.
14. Light/dark switch (Settings → Personalization → Colors): box Mica tint and text follow.
    *Light theme is UNVERIFIED.*
15. Change the wallpaper: the box background (blurred wallpaper) follows.

### B.4 Selection and keyboard (§3 item 6)
16. Click, Ctrl+click, Shift+click, rubber band (also from inside a box), Ctrl+A.
17. Arrows, Home/End, Enter (opens), F2 (rename in place), Delete (to the Recycle Bin),
    Shift+Delete (Windows asks), Ctrl+Z / Ctrl+Y, Ctrl+C / X / V.
18. Type-to-select (typing a name's first letters). *Not implemented in Phase 1.*

### B.5 Drag and drop (§3 item 7)
19. Drag icons on the grid, into a box, out of a box, between boxes. Files are not moved:
    check in File Explorer.
20. Drag a file onto a folder icon: it moves into the folder. Onto a program: the program opens
    it. Onto the Recycle Bin: it is deleted.
21. Drag from File Explorer onto the desktop and into a box: the file is moved or copied as
    Windows would, and appears where it was dropped.
22. Drag from the desktop into File Explorer, an e-mail or a browser upload field.

### B.6 Context menus (§3 item 1, the most important)
23. Right-click a file, a folder, a shortcut, a picture, an `.exe`, several mixed items, and the
    desktop background. Compare each with Explorer's menu for the same item in a folder window:
    same entries, order, icons, accelerators and submenus.
    Check the corner at the transition between opening down and up, including a long menu
    that must scroll. The pointer should stay at a corner even on a repeated opening.
    On a 2560×1440 display at 100%, try
    `.\tools\menu-view-check.ps1 -Only desktop_background,txt -X 1864 -Y 900 -CheckPlacement`
    and repeat near the bottom right. The check allows for the native popup shadow.
    In Settings › General › Right-click menus, check each mode in a temporary profile.
    With Automatic (default), hold the right button on a box title, widget, search field
    or locked icon. The menu should open while held and stay open once on release.
    Over a movable icon or empty space, expect the menu on release. Drag an icon for
    the drop menu and drag a rectangle to select icons, including inside a box.
    On press opens all these menus immediately and disables right-button dragging.
    On release waits everywhere. Check that left-button dragging works in every mode
    and that the choice persists after restarting.
    In Appearance › Menus, verify that Open menus instantly starts on. Open a file menu
    with a command row and a widget menu without one. Check that the first visible frame
    is expanded. Release the mouse button and leave each menu open for at least a
    second, then dismiss it with Escape. Reopen on the desktop and verify that the
    same host is still running. Repeat with instant opening off.
    A right-click that replaces a menu already on screen still skips the transition.
24. Third-party entries on this PC: NanaZip, "Open in Terminal", the "App extensions" submenu
    and "Customize menu" (26H2).
25. "Show more options" / Shift+right-click: the classic menu with all shell extensions.
26. Menu key and Shift+F10 on a selection: the menu opens with access-key hints (KeyTips).
27. Run every entry once: Open, Open with, Copy as path, Compress to ZIP, Share, Properties,
    Cut/Copy/Paste, Rename, Delete, New → folder.
28. Speed: the menu opens as fast as Explorer's (REPORT §3 has the measured numbers).

### B.7 File operations (§3 item 8)
29. Create, rename and delete files in File Explorer while Deskboxes runs: the desktop
    updates within about 0.1 s.
30. Rename on the desktop (F2): the item keeps its place and its box.
31. OneDrive desktop: online-only files keep their cloud status and do not download.
    *UNVERIFIED: this PC's desktop is not on OneDrive.*

### B.8 Layout (§3 item 9)
32. Create a box (background menu → "Create box here"), rename it, move and resize it, roll it
    up (double-click the title), delete it (items go back to the desktop, files untouched).
33. Combine two boxes into tabs: Phase 1 has the model and the tab bar, and "Split tab" in the
    menu. Combining by drag is Phase 2.
34. Restart Deskboxes: boxes, tabs and positions are the same.
35. Change the display resolution or DPI: *UNVERIFIED in Phase 1* (re-layout needs a restart).
36. Monitor plug/unplug, sleep/resume: *UNVERIFIED.*

### B.9 Language (§3 item 10)
37. Polish Windows: Deskboxes' own entries ("Utwórz pole tutaj", "Wyłącz Deskboxes") are
    Polish, and Windows' entries are Windows' own Polish text.
38. English Windows, or `"language": "en"` in settings.json: English.

### B.10 Diagnostics to send back
39. On any menu difference, run these and send `docs\fidelity\` plus `%LOCALAPPDATA%\Deskboxes\logs\`:

```powershell
.\tools\menu-probe.ps1 -Desktop
```

```powershell
.\tools\menu-view-check.ps1
```

### B.11 The end user's PC (Polish Windows 11, about 779 desktop items)

Run B.1–B.9 there, plus:

40. Before the first start, note the Windows version (`winver`) and whether Settings →
    Personalization → Context menu exists. Without it (pre-26H2), menus must show **"Pokaż
    więcej opcji"** ("Show more options"), not "App extensions"/"Customize menu".
41. Kaspersky's entries ("Sprawdź…", "Sprawdź reputację w KSN" or similar) appear where
    Explorer shows them, and work.
42. "Open project in ChatGPT" (packaged extension) appears where Explorer shows it, and works.
43. "Pokaż więcej opcji" opens the classic menu with every extension, the same as Explorer's.
44. 779 items: the first start keeps the existing arrangement; the second start is instant;
    nothing is lost or duplicated (compare the item count with File Explorer).
45. Leave it running for a day of normal use; then send the logs folder.

### B.12 Round 4 additions (2026-11-19 night)

46. Title bar of a box with tabs: pointing at the magnifier opens it into a small "Search" field
    (text cursor); + and every tab (colored and open ones too) fade in a highlight; resting on
    search or + shows a tooltip, which a click hides.
47. + adds a tab that grows in. Right-click a tab: "Rename tab" and "Remove tab" at the top
    (not repeated in Box settings).
48. Move a box over loose icons: they step aside together to one side (the shorter way out),
    along their own rows or columns, in order; move it away and each goes back to its own cell.
49. A–Z box (Box settings › A–Z): see 57 (redesigned in round 5).
50. Background menu › Deskboxes › Privacy mode: icons become dashed outlines, names dashes, no
    name tooltips; the same entry turns it off. Settings › Privacy mode off removes
    the entry and turns privacy mode off.
51. Settings: switching pages slides the new page's cards in; the navigation marker glides.
52. Settings › Look › Little touches, each with a switch: smooth scrolling in boxes, a count
    next to the pointer when dragging several icons (nothing gets a shadow while it is moved),
    Ctrl + wheel stepping the icon size (small / medium / large).
53. Marquee from the wallpaper selects only loose icons; from inside a box, only that box's.
    Double-click a title: the box rolls up and stays up until the pointer leaves and returns.
54. Deleting an icon: it shrinks and fades out. Rolling a box out: its icons fade in with it.
    Drag a box, a widget and the search field near each other and near the
    screen's edges and middle: each glides the last few pixels and lines show what it is in line with.
    Shift held: no lines. A box over another's title: "Group with this box" and no lines.
55. Right-click a fixture folder in a box and choose Copy. Open the desktop menu and paste.
    Verify a second folder with the same contents appears. Repeat via Show more options,
    then Cut and paste into a different fixture folder and verify that the source moved.
    Copy a fixture file and open the background menu near both ends of the screen. Paste
    appears in the action row. With the Rosé Pine scheme, check that the purple outline stays
    on the outside and the line between the row and list matches the other dividers.
    Dismiss and reopen after copying a virtual file (such as an attachment), then plain text.
    Paste should follow what Windows can paste into the folder, including in a folder box.
    Check that New › Folder has the yellow folder icon, entries have no trailing "...", and
    the icons look as soft as Explorer's.

### B.13 Round 5 additions (2026-11-20)

56. Settings navigation: General, Look (opens to Title bar and tabs / Box colors / Little
    touches), Boxes, a "Features" heading, then Tabs, Roll-up, Sorting rules, A–Z index, Search,
    Locks, Privacy mode. Each feature page starts with an accent tile and a description.
57. A–Z box: a letter row under the title; the current letter is bright with an accent line
    under it, which glides while scrolling; clicking or dragging along the row jumps. The first
    icon of each letter has a small letter at its top left. Icons use the box's full width.
    Settings › A–Z index: Letter bar / Letter tags switches, and an A–Z switch per box.
58. Settings › Search › Search field on the desktop off: the field is gone until Ctrl+F or
    typing; Type to search off: typing on the desktop does nothing.
59. Background menu › New: Folder, Shortcut and the file types with no divider, as in Windows.

### B.14 Round 6 additions (2026-11-20)

60. Privacy mode on: box and tab titles are dashes; an A–Z box's letter row is dots.
61. Settings › Look › Icons › Icon tint: icons in boxes take the color (the box's own, or a
    preset); Tint strength changes how much.
62. Appearance › Blend into wallpaper. Use a wallpaper with both detail and gradients.
    Turn on Blend into wallpaper and Desktop icons too. Check that icons pick up the colors
    under them, retain their shading, and soften the wallpaper inside their silhouettes.
    Repeat on a moving wallpaper. Check transparent corners and gaps inside the icons
    for sharp edges around the blur. With Full color when pointed at enabled, hovering
    one loose icon restores just that icon. Move away and check that its blur fades back.
63. Turn off Boxes blend in too. Boxes using the default should keep their original surfaces.
    Right-click a title or tab and choose Box settings › Blend into wallpaper › Blend in.
    Even a solid yellow box with zero blur should now show a softened wallpaper and faint
    title and outline. Check that the names, title and tab labels remain light and readable
    across bright and dark areas, including while the pointer restores the yellow fill.
    In a tab group choose **Shared by all boxes in this group** › Blend into wallpaper.
    Switch and reorder tabs. The whole group should blend, with independent colors and
    icon tints. Change the choice from another tab, close Settings and restart. Try
    pasting a look, resetting to Use desktop setting and detaching a box after an edit.

### B.15 Round 7 additions (2026-11-20)

64. Box settings › Icon tint › a color: that box's icons take it; As all boxes follows Settings.
    Box settings › Blend into wallpaper › Don't blend in keeps that box in full color.
65. With Full color when pointed at on, move between boxes and loose icons. Check that the
    color crossfade follows the hover highlight in both directions, including after a quick
    reversal. Titles, shadows and names should follow the icons without flashing.
    With the Lift preset, color and size should settle together. With Windows animations off, check
    that the change is immediate. With Full color while you use the desktop on, clicking
    the desktop should restore every box.
66. Look › Titles only on pointing: no title until the pointer is on the box. Scroll bars only
    on pointing: the scroll bar likewise.
67. Copy box style on one box, Paste box style on another: same color, transparency, blur, tint
    and blending. Paste is greyed out until something was copied.

### B.16 Round 8 additions (2026-11-20)

68. In Settings › Desktop › Hide on double-click, choose which items to hide. Double-click
    an empty spot and check that only those items disappear. Double-click again or start
    a search to bring them back. With the switch off, double-clicking changes nothing.
69. Choose Stay visible for one box and one desktop widget. Check the right-click menus
    and their settings agree. Both stay on screen and respond while other items are hidden.
    Run `python tools/checks/combos.py hide` with the `settings-check` build for all 32 combinations.
70. Deskboxes › Saved layouts › Save the layout now; change something (A–Z off); Saved layouts ›
    the time: the box is back as it was. Undo takes the restore back.
71. Settings › Saved layouts: Save adds a row; the bin deletes it; a daily backup's "Go back to
    this" restores that day's layout; "In the desktop menu" off removes the submenu.

### B.17 Installer (2026-11-20)

Build it with `.\build.ps1 -Installer` (Release, everything). The result is
`out\Release\DeskboxesSetup.exe` (about 21 MB): one file, one optional administrator prompt (the desktop-menu package, Windows 11), English or
Polish following Windows' display language (`--lang pl|en` to force one).

72. Run `DeskboxesSetup.exe` on a PC without Deskboxes. The window looks like Settings (Mica,
    the accent color, light or dark like Windows). Install → progress → "Deskboxes is ready";
    with "Open Deskboxes now" on, Finish starts it and the boxes appear.
73. It goes to `%LOCALAPPDATA%\Programs\Deskboxes` (Change… picks another folder; a
    `Deskboxes` folder is made inside it). Start menu › Deskboxes starts it; it starts again
    after signing out and in (switch "Start with Windows").
74. Run the installer again: the title says "Update Deskboxes" (newer version) or "Deskboxes is
    already installed" (same version). It closes the running Deskboxes, replaces the files and
    starts it again. Your boxes stay.
75. Settings › Apps › Installed apps › Deskboxes › Uninstall: the uninstaller window. With
    "Also remove my boxes and settings" off, `%APPDATA%\Deskboxes` stays. Afterwards the
    desktop shows the usual icons, the install folder is gone (a few seconds after Close), and
    Deskboxes is gone from Start and from Installed apps.
76. Deskboxes › Turn off Deskboxes, then start it from Start: it is on again (`--enable`).
77. Quiet use (for scripts): `DeskboxesSetup.exe --quiet [--dir DIR] [--no-autostart]
    [--no-start-menu] [--launch]`; `uninstall.exe --uninstall --quiet [--remove-data]`. Exit
    codes 0 done, 1 failed, 2 Deskboxes could not be closed, 3 nothing to install. Log:
    `%TEMP%\deskboxes-setup.log`.

Tests here used a folder in the temp directory (`--dir`), a test data root (`--data-root`, so
"remove my boxes and settings" never touches the real `%APPDATA%\Deskboxes`) and
`DBX_SETUP_THEME=light|dark` to see both themes without changing Windows.

### B.18 Round 9 additions (2026-11-20)

78. Settings opens on Home: a picture banner, buttons (Sort the desktop now, Save the layout
    now, Sorting rules), a tile per feature with its picture; a tile's switch turns that
    feature on and off, the arrow opens its page. Each page shows a picture next to its text.
    Switch Windows to light mode (Settings › Personalization › Colors) and open Settings again:
    the pictures are the light versions (light wallpaper, light boxes).
79. Win+Shift+D: the boxes come over the open windows, which dim. Use a box (open an icon,
    right-click, rename, drag an icon onto a window). Esc, a click outside the boxes, or
    Alt+Tab puts them back behind the windows. Settings › Boxes above windows: pick another
    key or None; pick a corner and push the pointer into it; "Dim the windows" off.
80. Right-click a folder (not on the desktop itself, e.g. one inside Documents) › Show as a
    folder box, or Deskboxes › New folder box › Documents. The box lists the folder, folders
    first. Double-click a subfolder: it opens in the box and the title shows its name with a
    back arrow; the arrow or Backspace goes back.
81. Drag a desktop file onto the folder box: it moves into that folder (Ctrl: copied) and shows
    there. Dragging a file from the folder box onto the bare desktop is refused. Right-click the
    folder box's background: New makes the new item in that folder; Open in File Explorer.
    Delete the folder box: the folder and its files stay.
82. Settings › Look › Title bar and tabs: Title font, Title weight, Outline (and width) change
    every box at once; Faint / As desktop labels / Semibold are the look from before.
83. Title-bar buttons on: point at a box's title: a chevron and ⋯ appear left of the
    magnifier. The chevron rolls the box up (and opens it again); ⋯ opens the box's menu.

### B.19 Updates (2026-11-20)

84. Settings › General › Updates: "Update automatically" is on. In a build-folder copy the card
    says the copy doesn't update itself and Check now is greyed out.
85. In an installed copy: Check now → "Checking…", then "You have the newest version (X)" with
    the time. Offline: "No connection to GitHub…".
86. After a newer release is published: within two minutes of starting (or Check now) the card
    shows "Version Y is ready" and Install now. Install now: Deskboxes closes, comes back as Y
    within a few seconds, boxes unchanged. Or quit and start Deskboxes: it updates first.
87. Update automatically off: no daily check (Check now still works).

Testing without publishing: `DBX_UPDATE_FEED=http://127.0.0.1:PORT/latest.json` (plain http only
on 127.0.0.1/localhost) and `DBX_UPDATE_DELAY=SECONDS` (first check; default 120) in the
environment of an installed copy; serve `latest.json` and the installer with
`python -m http.server --bind 127.0.0.1`. Make the newer installer with the workspace version
raised in `Cargo.toml` (`tools\release.ps1 -Version X` without `-Publish` writes both files).

### B.19 The usage ping (opt-in)

84. Setup shows "Share a daily usage ping?" after its first page: Share and Don't share, as wide and
    as plain as each other; either installs, Enter does nothing, a double-click on Next is no answer,
    Back goes back. (Debug builds: `DBX_SETUP_DRY=1` stops before installing and says the answer.)
    It isn't shown once it was answered. With `crates/shell/src/telemetry.rs` `URL` empty,
    nothing is sent.
85. After an update from 0.1.9: the question once, Share and Don't share alike and Enter not a yes.
    Don't share (or closing it): never again. In a fixture it needs `DBX_TELEMETRY_ASK=1` and a settings
    file without `telemetry.asked`.
86. Settings > General > Daily usage ping: turning it off removes `telemetry.id` from
    settings.json; turning it on makes a new one. "See what's sent" shows the message.
    `DBX_TELEMETRY_URL=http://127.0.0.1:<port>/...` sends to a test server on this PC.
87. The day's update check goes by the counter (`npx wrangler dev --local` in
    `out/telemetry-collector`, `DBX_UPDATE_COUNTER=http://127.0.0.1:<port>/update/`): one more in
    `update_checks` for the version. "Check now" adds none, nor does another check that day. With
    the counter stopped the check still finds the newest version.

### B.20 Explorer's wallpaper and live wallpapers (2026-12-02)

With several apps open, a clock showing seconds and a sidebar, click Show desktop at the
right edge of the taskbar. Repeat with Win+D, with Boxes above windows open and with a
hot corner configured there. Check every monitor immediately for boxes, clicks, sidebar
and clock updates. Repeat with a moving wallpaper and after resuming from sleep.

87. A still wallpaper: the desktop looks as before (boxes' glass, shadows, loose icons' labels).
    Change the wallpaper, fit and color in Settings > Personalization: the glass follows.
88. Wallpaper Engine (or Lively): start a wallpaper. Within a second `deskboxes.log` says
    `live wallpaper: <class> of <pid> at (...)`; the boxes and icons stay above it, and their glass
    blurs what moves. Stop it: `live wallpaper: none`, the still glass is back.
89. Start Deskboxes with the live wallpaper running already, and the other way round; switch the
    live wallpaper's monitor, pause it, and play a full-screen game (it pauses itself).
90. Restart Explorer with a live wallpaper running: our windows go back above it, and the blur behind
    boxes moves with the wallpaper again ("live glass on screen" in the log after "TaskbarCreated").
    With Explorer's icons hidden before the live wallpaper starts (a sign-in), the log says
    `its icons shown and hidden again`, and the live wallpaper shows, not the still one.
91. Windows 11 before 24H2 (icon view in a `WorkerW`): the same as 88–90.
92. Two monitors, the live wallpaper on one: only that one's glass is the live one.
    With the style Glass and a live wallpaper, also: Win+D twice, Task View, another virtual desktop, a full-screen
    game and back; the boxes are where they were, and clicks, drags and drops on them work. Quit the live wallpaper and
    start it again: nothing blinks.

### B.21 Data sources for the weather and stocks widgets (2026-12-02)

93. A new profile with a stocks widget: it says "Choose where prices come from" and nothing is asked
    (no `prices from` in the log). Clicking it opens Settings › Desktop › Widgets at Data sources.
94. Stock prices › Twelve Data: the widget asks for a key; paste a free key: prices with the day's
    line, and the change matches the official close before (Yahoo's or the exchange's), not the
    last 5-minute price. A wrong key: "The key was not accepted", and nothing more is asked until
    the key changes.
95. Finnhub with a free key: prices of US symbols, no line. Yahoo: as before, with indexes.
96. Weather › MET Norway: the same place's hours and days, °F when chosen; "Your own Open-Meteo
    server" with `https://api.open-meteo.com` works, `http://` on another host shows the warning.
97. The log never shows a key (`data sources: … (key given)`), and an export has no key; an import
    keeps this PC's keys.

### B.22 Settings: what is made and sent (2026-12-02)

Test hooks (debug or release host, environment of the app that starts the host):
`DBX_SETTINGS_TIMING=1` logs markup and read times, every value sent (`settings timing: sent`) and,
on a value refresh, what reading the page the old way would have set besides (`the markup's reading
missed`: should never appear). `DBX_SETTINGS_SHOTS=<folder>` walks every page once Settings opens
and saves each as `<page>.bmp` and the whole page as `<page>_all.bmp` (works on a hidden desktop);
`DBX_SETTINGS_SHOTS_PAGES=<tags>` (comma-separated) limits it to those pages.
Add `DBX_SETTINGS_SHOTS_EXPAND=1` to open the groups indexed by Settings search on those pages.
`DBX_SETTINGS_FLIP=1` then turns every switch and picks up to four choices of every list on each page, and puts
them back. After each change the page that is there is compared with its markup (`settings flip: page <tag>: <n>
changes, <n> wrong`, each with a `WRONG:` line); `settings: page <tag> changed, its cards made again` should never
appear. `DBX_SETTINGS_FLIP_ONLY=<name>` does one control and saves frames of the motion (`flipA*.bmp`,
`flipB*.bmp`). `DBX_SETTINGS_BAR=<text's key>` shows the Undo bar on each page, saves it coming and there, and logs
when it went.
For an Appearance review use `look,icons,blend,select,search,widgets,widgetsettings,sidebar,menus,window,touches`.
Use `welcome` for the first-run setup form and `widgetsettings` for the first widget in the fixture.

Select Appearance › Search and check that Desktop › Search is selected with the
Appearance preview and palette in view. Scroll back to the top and use the shortcut
again. Change the palette, leave the page and check it in Desktop › Search.

In General, click the arrow and the text in the Language and Right-click menus lists.
Hold the pointer still while the popup opens. Expect the arrow over the list, including
when opening a list immediately after changing pages.

In Now playing, seek well into a song in the player, then skip to another song.
Check that the bar starts near zero and keeps moving as the cover loads. Pause,
wait and resume. Check that the bar excludes the paused time. Seek in both the
player and the widget, then replay the song and check the bar again.

For AI usage, compare small, medium and large tiles with one and two apps enabled.
Check a usage sample without reset times and a service still loading. As each reading
arrives, the other app should keep its position. Check a sign-in error in one slot
while the other has data. The labels and bars should fit even with round corners.

In a temporary profile, open Setup from General. Apply stays disabled until you choose a layout.
Pick one empty box, Paper and a clock, then close the window. Reopen Setup and verify that
the choices were discarded. Repeat and apply. Expect one new box and one clock. Reopen Setup
and choose to keep the current layout. Existing items and custom styles should stay intact.

Open Box settings from Desktop › Boxes. With both windows open, choose Box looks in Settings.
The box editor should keep its title and controls. On Desktop › Widgets, check that the list and the
desktop menu open the same widget editor. Search for “clock size” and “note size”. Each result
should open its widget and highlight Size. Check the names and destinations with two clocks.
Check that Desktop › Search has an Appearance section with a live preview, that Ctrl+Space toggles one focused sample icon
in Selection, and that choosing a menu color preset leaves the box and search options untouched
unless the search bar explicitly follows menu colors.
`DBX_SETTINGS_DRAG=<slider names>` drags each named slider (`W95Radius`, `Box26Opacity`) once it is
on the page, 60 steps 10 ms apart.

98. Drag a box's opacity slider quickly from end to end: the box follows smoothly; with timing on,
    `sent box|<id>|opacity` lines are about 90 ms apart and the last one is the slider's value.
    Release: Settings shows the same value, and the page is not made again.
99. Expand Desktop. Boxes, Widgets and Widget sidebar should appear together. Check the right-click
    instructions in Boxes and Widgets against the actual menu commands. Customize one box and one
    widget background, leave another of each on defaults and check the labels in both lists.
    Change the shared background with Match box appearance on. The custom backgrounds should
    stay unchanged. A box whose current tab sets its color should say so in Boxes. Open Widget
    sidebar from Widgets and check that the matching navigation entry is selected.
100. Home with a box dragged on the desktop: only the map changes (the log: `Home's map made again`),
     the page does not jump or flicker, and the wallpaper under the map does not fade in again.
101. Open Settings right after Deskboxes starts on a desktop with many icons: Home's icon count goes
     from 0 to the right number by itself once the icons are read.
102. Drag the color picker's ring (Boxes › a box › Color › custom): the box follows; Settings is not
     refreshed until the ring is let go.

### B.23 Reminders, clipboard, quick paste, the Space preview, lyrics (2026-12-23)

`cargo test -p deskboxes -- --ignored copied_things` puts text, a picture and files through a real clipboard of
its own (not yours). `DBX_CLIP_SAMPLES=1` (Debug) shows made-up clipboard rows, for pictures of the widget.

103. Type "Call mom <two minutes from now>" in a to-do list. The time shows at the row's end; a Windows
     notification comes at that minute, named Deskboxes, with Snooze and Dismiss. Again with the list on another
     desktop page. Again with Deskboxes closed over that minute: it comes at the next start, once.
104. A task with "every day 8:00": checked, it stays, with tomorrow's date, lit up for a moment.
105. Copy text, a file in Explorer and a screenshot: three rows. A click on each, then Ctrl+V in Word, Explorer and
     Paint. A password copied from a password manager does not show.
106. Widget settings › Quick paste shortcut › Alt + V. In Notepad, Alt+V, a few letters, Enter: pasted there. Esc
     and a click outside close it. With an app that has the shortcut, Settings says so.
107. Space on a picture, a PDF (wheel: its pages), a text, a video, a folder, a shortcut and the Recycle Bin; left
     and right go on; Space, Esc and Enter. A file only in OneDrive's cloud shows its icon and is not downloaded.
     Move it by its title, size it by every edge and corner, double-click the title, maximize, snap from the
     maximize button's flyout, pin, and drag to a screen with another scale.
108. A large Now playing widget with Lyrics on: the line changes with the song, also after seeking (it never goes back to
     where it was) and on the next song; the first line is at the top and they scroll from the middle on;
     the wheel looks around, and the round button (or 6 seconds) goes back. A remix shows the original's words with no line
     lit. A video in a browser shows the big cover and no message, with the browser's name (Firefox, not a
     number). Small and medium have no such switch, and no option changes a widget's size. Off: nothing is asked.
     Word by word: each word fills as it is sung, on a widget without a background too; skip far in the song: the
     words scroll all the way and the button stays on pause; click a line: the song goes on from there.
109. Mica and Acrylic on a box, a widget and the defaults, with a light and a dark theme. A box or widget that is Mica
     looks as Windows' Settings does beside it; it is a plain color with Windows' transparency effects off (at once) and
     with Energy saver on. Over a live wallpaper Acrylic moves with it, and Mica stays. In the sidebar the widgets
     are cards. In the settings of a widget, of a box and of all boxes, Transparency and
     Background blur show only for Custom. A box that blends into the wallpaper is its material again when pointed at.
110. Quick controls in each size, with two sound outputs or more: the row with the output's name opens the list, the
     arrow closes it (large: the list always shows); another one chosen plays at once and has the line before it, in
     Windows' sound settings too; unplug a headset with the list open. The speaker mutes, its waves follow the
     volume. A USB drive plugged in has a row with a button to eject it. The moon turns Windows, the taskbar and Deskboxes
     dark and light, and is lit in dark mode.
111. Every widget in its three sizes, in both languages and themes, beside Windows' own widgets board (Win+W): no title
     or number cut off that has room, text no smaller than Windows' smallest, rows of a list lined up with the header.
     Now playing's buttons have no pill until **Playback button style** is Grouped or Individual buttons.
112. Glass (Settings › Appearance › Desktop style): one click turns boxes, widgets, the search field and menus into glass, on every
     page, and Undo there or Ctrl+Z on the desktop brings back each one's own look. Then with a still and a live wallpaper,
     light and dark: **Frosting** from one end to the other changes it without a jump; the edges bend what is behind them,
     also while a box is dragged; a tab clicked far away: the pill glides there under the names; a button held swells;
     a full title still has room between + and the magnifier to move the box by; the field grows as it is opened, the
     results grow out of it and go back in without a jump. Every widget in the looks clear, dark and light (**Widget colors**). Each widget's own **Style** is another one than that of all.
     Energy saver on: plain colors. `python tools\checks\options.py dark glass` tries every option in this style.
113. Screen time, with a fresh fixture. In Chrome or Edge, open an installed web app such as YouTube and the
     same site in a normal tab. Alternate between them for ten seconds each. The large widget should show two
     names with separate times. The medium Glass widget should show the two different icons. Restart Deskboxes
     with the same fixture and check both entries again. Repeat with a second web app and a non-default profile.
