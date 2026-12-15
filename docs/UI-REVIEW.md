# Deskboxes UI review

The strongest parts of Deskboxes are the familiar Windows controls and direct access to
settings from the desktop. The largest consistency problem was finding the same kind of
choice in different places. The largest remaining accessibility gap is operating the
custom-drawn desktop with assistive technology.

This review uses Apple's [design principles](https://developer.apple.com/design/human-interface-guidelines/design-principles)
as a way to evaluate a Windows app. Deskboxes keeps WinUI controls, Windows input conventions
and its existing appearance options. The navigation choices below are specific to Deskboxes.

## What changed

| Area | Finding and change |
| --- | --- |
| [Layout](https://developer.apple.com/design/human-interface-guidelines/layout) | Box looks put its description below the preview. Icons used a large illustration. Selection exposed every adjustment at once. They now follow the same order with an introduction, compact preview, Style and expandable Customize groups. Narrow grids balance the last row. |
| [Settings](https://developer.apple.com/design/human-interface-guidelines/settings) | Search and widget pages mixed behavior and appearance. Feature pages now link to their visual controls. The [settings map](SETTINGS-DESIGN.md#appearance) explains where to find each option. Box settings still provides a local override for one box. |
| [Color](https://developer.apple.com/design/human-interface-guidelines/color) and [menus](https://developer.apple.com/design/human-interface-guidelines/menus) | A long menu palette grid pushed manual settings down the page. A dropdown with named swatches retains the choices. Changing a menu palette still replaces manual menu colors, and the card now says so. |
| [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility) | Selection's sample icons responded only to the pointer. They now use focusable buttons with localized names. Selected samples and presets expose their state to UI Automation. |
| [Widgets](https://developer.apple.com/design/human-interface-guidelines/widgets) and [search](https://developer.apple.com/design/human-interface-guidelines/searching) | Content and placement stay with the widget. An appearance shortcut targets its matching group. Settings search uses the widget type to distinguish controls like Clock size and Note size. Multiple widgets of the same type still share one search result per setting. |
| [Motion](https://developer.apple.com/design/human-interface-guidelines/motion) | Visual feedback for page changes, privacy mode and raised boxes now lives in Motion and effects. The feature pages link directly to the relevant group. |

## Remaining work in priority order

1. **Desktop and installer accessibility.** The [desktop automation tree](../crates/desktop/src/uia.rs)
   exposes boxes and icons. It lacks widget and sidebar controls and returns no control patterns.
   The [installer](../crates/setup/src/ui.rs) handles keyboard input and DPI changes, but its
   drawn controls lack a corresponding automation tree. Test actual task completion with Narrator.
2. **Legibility under user customization.** The [menu model](../crates/core/src/menulook.rs)
   permits 10-pixel text. Shortcut text can reach 9 pixels in the [menu view](../shellhost/MenuView.cpp).
   Test increased Windows text size and contrast themes before deciding whether to change those
   limits. Preserve user choices where possible. See [typography](https://developer.apple.com/design/human-interface-guidelines/typography)
   and [dark mode](https://developer.apple.com/design/human-interface-guidelines/dark-mode).
3. **Preview fidelity.** The icon samples illustrate tint and fading. The search sample uses the
   actual size and colors. Neither reproduces the full desktop compositor, wallpaper sampling or
   live blur. Check contrast on real backgrounds separately.

## Verification scope

The Settings checks used generated fixture data on a hidden desktop, English in dark mode
and Polish in light mode at 640 pixels wide. The [capture procedure](../TESTING.md)
also exercises expanded groups. Captures check rendering and navigation structure.
Live Explorer menus, installation, screen reader interaction, high contrast and enlarged
system text still need hands-on verification.
