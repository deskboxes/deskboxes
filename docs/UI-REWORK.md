# UI rework (round 35)

What changed in how Deskboxes is set up and configured, and why. Brainstormed with Codex: its inventory of every setting and menu entry is the source of the mapping below.

## Problems

- 27 Settings pages in three groups. The same switch sometimes appeared on two pages and in a menu.
- Box settings, widget settings and widget adding lived in long right-click submenus.
- The Welcome page described features but set nothing up.

## One window, four faces

The host has a single WinUI window. Its state (`g` in `Settings.cpp`) drives the page builders and the wiring, so the window shows one of four faces:

| Face | Opened from | Size |
| --- | --- | --- |
| **Settings** | Tray, desktop menu, search | As before |
| **Box settings** | The box's right-click menu (its only Deskboxes entry), the box list in Settings | Compact, beside the box |
| **Widgets** (gallery) | Desktop menu › Widgets…, a widget's or the sidebar's menu | Medium |
| **Setup** | First start, the one-time offer, Settings › App › Run setup again | Medium, fixed |

Asking for another face while the window is open switches it, and the window moves and resizes for that face. Every face uses the same cards, controls and styles (docs/SETTINGS-DESIGN.md), so they look like one app.

*Why not four separate windows:* every handler reads the one `g`. Separate windows would need a state object per window threaded through hundreds of lambdas, and that rewrite risks more bugs than it fixes.

## Settings: grouped navigation

The pages stay as they were, so every link from the core, the menus and search keeps working. The navigation groups them:

- **Home**, with the one-time setup offer for existing users.
- **Desktop** (group): Boxes (one row per box, opening its Box settings), Tabs, Roll-up, A–Z index, Folder boxes, Locks, Boxes above windows, Hide all, Search, Privacy mode.
- **Appearance** (group): Looks (presets and fine-tuning), Box colors, Icons, Blend into wallpaper, Selection, Menus, Little touches.
- **Widgets**, with Widget sidebar under it. Its page opens the gallery instead of listing its own add buttons; each widget's options stay here.
- **Sorting rules.**
- **Layouts** (group): Desktop pages, Saved layouts.
- **App** (was General): Run setup, language, start with Windows, menus provider, usage data.
- Footer: Updates, Report a bug, About.

Per-box controls were removed from the Icons, Blend, Hide all and A–Z pages: each says where they are now (Box settings). The search index leaves the faces out.

*Why not merge pages into seven:* merging would have moved every existing card and link at once. Grouping gives the same short list in the navigation without that risk. Merging can follow once the faces have been tried.

## Box settings

The box's right-click menu has one Deskboxes entry, **Box settings…**, plus Windows' own entries (New, Paste…). A folder box keeps Up and Open in File Explorer on the box itself.

The window has these sections:

- **General:** name, tabs, move to page, remove.
- **Appearance:** color, transparency, blur, tint, blend, copy/paste style.
- **Behavior:** locks, stay visible.
- **View & sorting:** view, A–Z, sort, this tab's rules.
- **Folder:** for folder boxes.

Controls send the same commands the menu entries sent (scope `cmd`, run by the core's `on_command`), so behavior is unchanged. **All settings** at the bottom goes back to Settings › Boxes. The window closes when its box is removed.

## Widgets

- **Desktop menu › Widgets…** opens the gallery: categories, a tile per widget, and **Add**. Dragging a tile out onto the desktop or the sidebar places it there. The core follows the pointer until the button is released, so no OLE is needed across processes.
- Each tile also has **Add to the sidebar**. **Widget settings** at the bottom opens Settings › Widgets, where each widget's options stay.
- A widget's menu keeps its everyday actions (refresh, add an event, next picture…) and **Customize widget**. The sidebar's menu starts with **Widgets…**.
- New widgets:
  - AI usage limits: Claude Code and Codex sign-ins, read-only, opt-in per service;
  - Quick controls;
  - Clipboard history;
  - Screen time;
  - GitHub.

## Looks presets

Looks presets set the global look and the default box style:

- **Windows** (the default for new installs);
- **Frosted glass**;
- **Paper**;
- **Night**;
- **Classic**.

Boxes that don't override the defaults follow the preset. A box's own colors stay its own. (Codex proposed per-box presets. That needs per-box title metrics through drawing and hit-testing, which was not attempted in this round.)

## Setup

A welcome, then four steps, about a minute:

1. **Look:** pick a preset. The desktop changes at once.
2. **Your desktop:** start with Windows, sort my icons into boxes now, roll up at the screen edges, hide all with a double-click.
3. **Widgets:** the gallery's tiles (Add, add to the sidebar, drag) and the sidebar switch.
4. **Try it:** five things to try on the desktop, and Open Settings.

Each choice applies when it is made, as on the Settings pages, so there is nothing to apply at the end and nothing lost if the window is closed. **Done** and **Not now** close the window and mark setup as offered. New installs get setup after the first sort of the desktop. Existing users see a one-time offer on Home (**Run setup** / **Not now**). Settings › App › Setup runs it again. It replaces the Welcome tour.

*Not done:* Try it does not tick items off by itself (the core would need to report each gesture), and "start with one empty box" was left out of step 2.
