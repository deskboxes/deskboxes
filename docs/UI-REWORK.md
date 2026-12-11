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

## Settings: seven pages

1. **Desktop:**
   - the map and box list;
   - Boxes (new box, folder boxes, box list opening Box settings);
   - Search;
   - Gestures (roll-up, tabs, little touches);
   - Visibility and locking (hide, privacy, lock all);
   - Boxes above windows.
2. **Looks:**
   - presets (whole looks);
   - box defaults (title bar, tabs, colors, corners);
   - icon effects (tint, blend);
   - selection;
   - menus;
   - the Settings window.
3. **Widgets:** open the gallery, the sidebar, data sources, calendar data.
4. **Sorting rules:** sort now and the rules.
5. **Layouts:** desktop pages, saved layouts.
6. **App:** start with Windows, language, menus provider, usage data, run setup again.
7. **Updates & help:** updates, report a bug, about.

Old page tags (`rules`, `widgets`, `boxes`, `search`…) still open the page that now holds them, so links from the core and the menus keep working. Long feature sections are expanders. Each keeps its drawn picture at the top of its expander.

## Box settings

The box's right-click menu has one Deskboxes entry, **Box settings…**, plus Windows' own entries (New, Paste…). A folder box keeps Up and Open in File Explorer on the box itself.

The window has these sections:

- **General:** name, tabs, move to page, remove.
- **Appearance:** color, transparency, blur, tint, blend, copy/paste style.
- **Behavior:** locks, stay visible.
- **View & sorting:** view, A–Z, sort, this tab's rules.
- **Folder:** for folder boxes.

Controls send the same commands the menu entries sent (`boxcmd`), so behavior is unchanged.

## Widgets

- **Desktop menu › Widgets…** opens the gallery: categories, a tile per widget, and **Add**. Dragging a tile out onto the desktop or the sidebar places it there. The core follows the pointer until the button is released, so no OLE is needed across processes.
- **On my desktop** lists the widgets you have, each with its settings, the ones that were on the Widgets page.
- A widget's menu keeps its everyday actions (play, refresh, add task…) and **Widget settings…**.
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

Four steps, about 90 seconds:

1. **Look:** pick a preset.
2. **Desktop:** keep my arrangement, group icons by type, or start with one empty box.
3. **Widgets:** pick some, on the desktop or in the sidebar.
4. **Try it:** move a box, roll it up, open Box settings. Each item ticks itself off when the core reports it done.

Choices apply on **Finish**. **Finish later** leaves everything as it was. New installs get setup after the first scan. Existing users get a one-time offer the next time Settings opens. It replaces the Welcome page.
