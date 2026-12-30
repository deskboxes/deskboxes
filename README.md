<div align="center">

<img src="docs/media/readme-icon.png" alt="" width="96">

# Deskboxes

**Your Windows desktop, sorted into boxes.**

A desktop organizer for Windows 11 and an alternative to Fences. Free for personal use.

<a href="https://github.com/deskboxes/deskboxes/releases/latest/download/DeskboxesSetup.exe"><img src="docs/media/download.svg" alt="Download for Windows" height="52"></a>

[Features](docs/FEATURES.md) · [Release notes](https://github.com/deskboxes/deskboxes/releases) · [Discussions](https://github.com/deskboxes/deskboxes/discussions) · [Report a bug](https://github.com/deskboxes/deskboxes/issues/new/choose)

<br>

</div>

<p align="center">
  <img src="docs/media/deskboxes.webp" alt="A click in Settings sorts a messy desktop into boxes, then a box rolls up at the screen edge and the desktop switches to another page" width="900">
</p>

Deskboxes only changes how your icons are shown. **Your files stay where they are**, in the Desktop folder, and every other program sees them as before.

## It can sort itself

New files go into the right box by type, name, date or size. Games from Steam, Epic, GOG and other stores get a box of their own. Keep several groups in one box and switch between them with tabs.

<p align="center">
  <picture><source media="(prefers-color-scheme: light)" srcset="res/settings/rules_l.jpg"><img src="res/settings/rules.jpg" alt="Spreadsheets and documents going into boxes of their own" width="49%"></picture>
  <picture><source media="(prefers-color-scheme: light)" srcset="res/settings/tabs_l.jpg"><img src="res/settings/tabs.jpg" alt="A box with the tabs Apps, Work and Library" width="49%"></picture>
</p>

## Out of the way until you need it

Roll a box up to its title and it opens when you point at it. Working in a window? **Win+Shift+D** brings your boxes above it, without minimizing anything.

<p align="center">
  <picture><source media="(prefers-color-scheme: light)" srcset="res/settings/rollup_l.jpg"><img src="res/settings/rollup.jpg" alt="One open box and one rolled up to its title" width="49%"></picture>
  <picture><source media="(prefers-color-scheme: light)" srcset="res/settings/above_l.jpg"><img src="res/settings/above.jpg" alt="Boxes shown above an open window" width="49%"></picture>
</p>

## Start typing to find anything

Type on the desktop and the icon you want stands out, even in a box or on another page. Turn on the A–Z index to jump through a full box by letter.

<p align="center">
  <picture><source media="(prefers-color-scheme: light)" srcset="res/settings/search_l.jpg"><img src="res/settings/search.jpg" alt="Searching the desktop for photo" width="49%"></picture>
  <picture><source media="(prefers-color-scheme: light)" srcset="res/settings/az_l.jpg"><img src="res/settings/az.jpg" alt="A box in name order with a letter bar" width="49%"></picture>
</p>

## Make it yours

Give each box its own color, transparency and blur. Or let the icons take on your wallpaper's colors until you point at them.

<p align="center">
  <picture><source media="(prefers-color-scheme: light)" srcset="res/settings/colors_l.jpg"><img src="res/settings/colors.jpg" alt="A violet box over a waterfall wallpaper" width="49%"></picture>
  <picture><source media="(prefers-color-scheme: light)" srcset="res/settings/blend_l.jpg"><img src="res/settings/blend.jpg" alt="Two boxes over a sunset wallpaper" width="49%"></picture>
</p>

## Widgets on your wallpaper

Clock, calendar, weather, photos, stocks, notes, to-do list, system monitor, now playing, quick controls, clipboard history, screen time, AI usage and GitHub.

<p align="center">
  <picture><source media="(prefers-color-scheme: light)" srcset="docs/media/widgets_l.jpg"><img src="docs/media/widgets.jpg" alt="A clock, a sticky note, a calendar and a to-do list on the wallpaper" width="900"></picture>
</p>

## And also

- **Desktop pages:** more desktops side by side, each with its own boxes
- **Folder boxes:** any folder's files in a box, subfolders included
- **Several monitors:** boxes and pages on every screen
- **Undo:** Ctrl+Z for moved boxes, and for moved, renamed and deleted files
- **Saved layouts:** go back to one you saved, or to any of the last seven days
- **Preview:** select an icon and press Space to see the file without opening it
- **Hide on double-click** lets you hide everything or choose icons, boxes, widgets, the sidebar and the search field. Individual boxes and widgets can stay visible.
- **Privacy mode:** hide icons, names and the contents of widgets

[See everything Deskboxes does](docs/FEATURES.md)

<a id="-installation"></a>

## Installation

[Download the installer](https://github.com/deskboxes/deskboxes/releases/latest/download/DeskboxesSetup.exe) and run it on 64-bit Windows 11. Deskboxes installs for your account only and keeps itself up to date.

Windows asks for administrator permission once, to add **Turn on Deskboxes** to the desktop menu for when Deskboxes is off. If you say no, everything else installs the same.

> [!NOTE]
> The installer isn't code-signed yet, so Windows may warn you. Choose **More info › Run anyway**. Each [release](https://github.com/deskboxes/deskboxes/releases/latest) lists the SHA-256 hash to check your download against.

**Want new features early?** Turn on **Settings › Updates › Get beta versions**. Betas are unfinished and always send a daily ping with crash counts.

<details>
<summary><b>Turn off, uninstall, or bring the Windows icons back</b></summary>
<br>

- **Turn off:** right-click the desktop › **Deskboxes › Turn off Deskboxes**. To turn it back on, right-click the desktop › **Turn on Deskboxes**.
- **Uninstall:** Windows **Settings › Apps › Installed apps › Deskboxes**. The Windows icons come back as they were.
- **Icons gone?** This command brings them back:

  ```powershell
  & "$env:LOCALAPPDATA\Programs\Deskboxes\deskboxes.exe" --restore-icons
  ```

</details>

<details>
<summary><b>Windows 10 and older graphics cards</b></summary>
<br>

Deskboxes also installs on Windows 10, where some parts may not work or look right. Without a Direct3D 11 graphics card it uses Windows' software renderer.

</details>

## Privacy

Nothing about your desktop or files is ever sent anywhere. The daily update check is counted by version, without an ID. A usage ping is sent only if you share it, or if you use a beta. Some widgets go online for their data. [What is sent, where and when](docs/PRIVACY.md)

## Help and contributing

Found a bug? [Report it](https://github.com/deskboxes/deskboxes/issues/new/choose). Have an idea or a question? [Start a discussion](https://github.com/deskboxes/deskboxes/discussions). To build Deskboxes or send a change, read the [contributing guide](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md).

## License

Deskboxes is source-available under the [PolyForm Strict License 1.0.0](LICENSE.md): read, build and use it for noncommercial purposes, but don't redistribute it or publish changed versions. It also uses [third-party components](THIRD_PARTY_NOTICES.md).
