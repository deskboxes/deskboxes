# Settings design

How Settings' pages are made, so a new setting looks and works like the ones around it. The rules
follow Windows 11 Settings and the WinUI 3 guidance (linked at the end). The code is
`shellhost/Settings.cpp` (markup and wiring) and `shellhost/App.xaml` (shared styles).

The best existing examples: **Default box looks** (preview, style, then details) and **Saved layouts**
(an action, a list, a section per topic).

## Which control

| The setting is | Control | Helper |
| --- | --- | --- |
| On or off, applied at once | Toggle switch, with "On"/"Off" at its left | `Toggle` |
| A number people adjust by eye: size, width, rounding, strength, opacity, blur | Slider with its value, unit and reset | `NumSlider`, `Percent` |
| A number people know and type: days, MB | Number box with spin buttons and its unit | `NumberBox` in `RuleCard` |
| One of a few named choices | Drop-down | `Combo`, `ComboOf` |
| A color | Drop-down of swatches ending in "Custom color", with a picker button | `ColorField` (`ColorBox`, `PaletteBox`, `TintBox`, `SelColorBox`) |
| A font | Drop-down, each font in itself | `FontBox` |
| Text | Text box | `TextField` |
| A place or anything searched | Search box | `PlaceCard` |
| An action | Button that names the action | `Btn`; adds to the list above it: `AddButton`; a small action on a row: `IconButton` |
| A ready-made style | Picture tile | `TileGrid` |

- Choose by what the value *is*, not by what fits. Never pair a slider with a drop-down of presets
  for the same number, and never use a drop-down of Small/Medium/Large for a number.
- Named sizes that change the layout (a widget's Small, Medium and Large) are choices: a drop-down.
- A check box is only for an option inside a form that has its own button ("Every year" in a new event).
- Settings apply immediately. Setup is a form with one explicit Apply action. Keep its draft in
  the window until the user applies it. Closing the window discards the draft.

## Numbers

- `NumSlider` shows, left to right: the reset button, the value with its unit, the slider.
- Units: `%` without a space; `px` after a no-break space. Transparency, strength and darkness are percents. A background is set by its transparency (0% is solid), never by its opacity.
- Steps: 1 for `px` and fine percents, 0.5 for line widths, 5 for transparency and blur.
- The reset button shows only while the value is not the default and the slider is enabled. Defaults
  come from the core (`defaults` in `send_settings`), never from numbers typed in the page. A value
  that follows another setting until it is set (a widget's corners) is reset by sending `""`.
- A slider's label, reset button and enabled state are set in code (`PaintNum`), not in markup, so a
  drag never rebuilds the cards (see "Refreshing").

## Cards

- One setting per card: `Card(glyph, title, description, control)`. Icon 20, title Body, description
  Caption in the secondary color, control at the right and vertically centered.
- Title: a short noun phrase or a verb ("Show date"), sentence case, no end punctuation.
  Description: one sentence, only if it adds something the title does not say.
- Lists, text and search boxes are 260 wide (`kCtlW`). A slider with its value ends on the same right
  edge. Buttons are at least 120 wide. Icon buttons are 32 × 32.
- Text and status panels use `DbxPanelStyle`, not `Card`. Never copy a card's `Border` by hand.
- Open the same editor for a box or widget from its desktop menu and from Settings.
- For a group of related controls, `Group(…, rows)` turns cards into flat rows with separators.
  Keep cards separate.
- The same setting for each box: `EachBox(heading, control)`.

## Page layout

Top to bottom: the title (Title, fixed), the page's introduction (`hero` in `kPages`, with a picture
where there is one), the page's main cards, then sections.

- `Section(title)` starts a group with a strong heading, 24 above and 6 below. Use `Note` for a
  note under a heading, `WNote` in an expander and `Caption` under a picture or list.
- Cards are 4 apart. The page is at most 1000 wide with a 36 margin. Only the page scrolls.
- No separators between cards; the lines in an expander come with its rows.
- A page has at most one accent button: its main action.
- Put an action that removes something last.
- A page may have its own layout (Home's tiles, the gallery) if it uses these styles, spacing
  and corners: 4 for cards and controls, 8 for pictures and tiles.
- Home's feature tiles are at most three to a row (two below 840, one below 480), so a larger window
  makes the pictures larger. Their height fits the longest text at that width.

## Appearance

Use **Appearance** for shared desktop visuals. For a feature with its own visual options,
use an **Appearance** section on that feature's page. A `LookLink` takes users to shared options.
Each setting has one destination in Settings search.

| Feature | Behavior and content | Appearance |
| --- | --- | --- |
| Boxes and tabs | Desktop › Boxes or Tabs | Default box looks sets defaults. Box settings › Appearance for this box holds local overrides. |
| Icons | General controls the Ctrl+wheel shortcut | Default icon tint, Blend into wallpaper and Selection |
| Search | Desktop › Search controls activation, results and placement | Place the Search shortcut last under Appearance, with the link glyph at the far right, aligned with the group chevrons. It jumps to the Appearance section on Desktop › Search. Keep the preview and controls there. |
| Widgets | Desktop › Widgets lists individual widgets and shared defaults. Widget settings edits one instance. | Widget settings › Appearance includes the widget's size, text and background. |
| Sidebar | Desktop › Widget sidebar controls opening and placement | Appearance on that page controls the background, outline and spacing. |
| Visual feedback | Desktop pages, Privacy mode, A–Z index and Boxes above windows control their features | Motion and effects |
| Menus and Settings | General selects the menu provider | Menus and Settings window |

Keep Boxes, Widgets and Widget sidebar together under Desktop. In the introductions for Boxes
and Widgets, name the right-click command that opens each item's editor. Explain inheritance
where people change the defaults. Use the same rule as the desktop to identify custom styles
in the list. Tabs group independent boxes. List every box by its own name. Color, icon tint,
icon locks and view belong to each box. Put blending, position and size locks, tab locks,
visibility and edge behavior under **Shared by all boxes in this group**. Grouping preserves
each box’s own blending preference for detaching. Editing the shared choice applies it to
every member. Tab accent changes only the tab in the title bar. Use `App::SETTINGS_GLYPH`
for context menu commands that open a settings editor.

Start with a short introduction in `kPages`. Where a visual example helps, follow it with a
compact sample over a photograph (`PreviewBack`, with `Frost` for blur), with real icons
(`SelIcon`). No glyphs on a gradient: a choice is shown by a picture the desktop drew of it
(`PictureTile`, made by `tools/art/gallery.py`) or by a live sample. Give the primary choices a **Style** heading. Use tiles
for a short list of distinct designs and a labeled palette dropdown for colors. Apply the same
swatch order across pages with `PaletteDots`. Keep the sample responsive to slider changes.

Use `Appearance::Customize` to start each group of detailed controls. It adds the **Customize**
heading once and indexes the cards in the group. Register the group names in `RememberGroups`
to preserve their state across refreshes. Use `Finish()` before adding any reset or bulk action.
Index each widget's editor under Widgets. Use its ID when opening the editor from a search result.
Number repeated names consistently in the list, results and editor title. Bind navigation and
control handlers with `Here` so they operate on the window that created the control.

## Styles (`App.xaml`)

| Style | For |
| --- | --- |
| `DbxCardStyle` | A setting's card (at least 68 tall, padding 16,12) |
| `DbxRowStyle` | A setting's row in an expander (at least 53 tall, padding 16,6); `Group` sets it |
| `DbxPanelStyle` | A card of text or a status (padding 20,16) |
| `DbxTilePanelStyle`, `DbxTileButtonStyle` | Picture surfaces and tiles |
| `DbxPresetButtonStyle`, `DbxPresetPreviewStyle` | Preset tiles, built with `PresetTile` |
| `DbxBack_look`, `_icons`, `_select`, `_menus`, `_search` | The photograph behind each page's samples, one brush for all its tiles |
| `DbxIconButtonStyle` | Icon-only buttons |
| `DbxSectionTextStyle` | Headings |
| `DbxCaptionTextStyle`, `DbxNoteTextStyle` | Descriptions and notes |

Use theme brushes only. Fixed colors are for pictures of the desktop (the previews), which look the
same in both themes. Sizes are in DIPs, so they follow the display scale.

## Icons

Segoe Fluent Icons, 20 on cards, 14 in buttons, 12 for chevrons. One meaning, one glyph: color
`E790`, strength `E706`, corners `E71A`, outline `E739`, width `E7A8`, animation `E768`, size
`E740`, remove `E74D`, box `E8A9`, reset `E777`, add `E710`.

## Narrow windows

The window goes down to 640 × 500. Tags on grids say how they adapt (`Reflow`):

- `CardW` (a wide control): the control goes under the text below 560. `Card` adds it by itself.
- `CardB` (a button): the same below 476. `Card` adds it by itself.
- `Flow` or `Flow|w`: things side by side go under one another below 600 (or `w`).
- `Tiles|n|w`: pictures, n to a row, or as few as fit at w each (`TileGrid`).

A wide page is never touched. Text wraps; it is not cut off, except names that come from the user.

## Dependent settings

- A setting that another one locks stays in its place, grayed out, and says what it needs: "Set “Size”
  to “Large” first" (Lyrics). Never leave it out, and never leave one on that does nothing.
- `Need need(locked, why);` does it for every card made while it lives; the outermost reason counts.
  The reasons: `NeedOn`, `NeedOff`, `NeedPick`, `NeedNot`, `NeedAbove`, `NeedBelow`, with the other
  setting's title key (and the page it is on, when that is another one).
- Left out are only what this PC or this thing does not have: other screens, a group's rows for a box
  that is in none, a saved key to remove. A button that only opens a page is never locked.

## Words, tooltips and dialogs

- Icon-only buttons have a tooltip that says what they do (it is also their name). Other controls
  have none; what people must know is in the description.
- Every text is in the language tables (`crates/i18n`), in English and Polish. Polish is longer:
  check that it fits.
- Use a dialog only for what cannot be undone or needs an answer. The button repeats the verb
  ("Delete page"), the safe choice is Cancel, at the right. What Ctrl+Z undoes has no dialog.
- The same thing has the same name on every page: Transparency, Background blur, Corner rounding,
  Outline, Outline width, Color palette.
- A state that needs attention is an `InfoBar` under the card it is about.
- What was removed or reset is offered back on the Undo bar (`OnConfirm`, `ShowUndoBar`), in the window
  it was done in. It is the desktop's bar (`undobar.rs`): icon, text, Undo at the right end, a line
  for the 8 s it stays, held by the pointer. Its color is the window's own, taken away from the page's
  until it stands out (`PaintUndoBar`).

## Accessibility

- `Card` gives its controls the title as name and the description as help text. A control outside a
  card needs its own `AutomationProperties.Name`.
- Headings have heading levels (page 1, section 2, inside an expander 3).
- Rows in lists that hold a swatch or a font have a name.
- Everything works with the keyboard alone, in reading order. When a button disappears after use,
  move the focus to what it changed.

## Refreshing

The core sends the settings again after a change (a number or a color picker's drag: once the
changes pause). `Refresh` compares the new markup with the shown one: nothing happens when it is
the same; when only values differ (`IsOn`, `IsSelected`, `Value`, `Text` of a named text…) they are
read from the markup and set in place, and nothing is made (`SyncValues`). When cards come, go or
are locked, only those change (`PatchPage`): the markup before and after is compared as a tree, new
cards open and old ones close in place, and every other control stays the one it was. Only what it
cannot match (a live sample, Home) rebuilds the page. What changes with a value (a frame, a swatch,
a label) is set in code, not written into the markup. A new kind of value control must be added to
`Shape` and `SyncValues`, and checked with `DBX_SETTINGS_FLIP` (`TESTING.md` B.22).
With `DBX_SETTINGS_TIMING=1` every value refresh also reads the page the old way and logs what the
markup's reading missed: it should never log.

Sending: a value repeated for the same setting goes at most every 90 ms, the last one always, and
any other change sends the waiting ones first (`Send`). A slider can be dragged as fast as it likes;
the core does the work about 11 times a second.

Closed lazy groups have no cards in the markup, only an empty `…Lazy` panel:
`FillGroup` makes them from the page's markup when the group opens, and again when it opens after
being closed (what they show may have changed). Their names are found through `FindLazy`. A group
open when the page is made has its cards in the markup as before.

Home's map of the desktop is a part of its own (`PutMap`): a box moved changes only the map, and the
wallpaper under it is read once while it is the same picture.

Keep pages cheap: no element per item that is not shown, no picker or flyout before it is asked for
(`PickColor`), no timers, no effects on cards. Repaint only what changed (`PaintColors` and
`PaintPresets` compare first).

## Adding a setting

1. Pick the control from the first table and add the `Card` in its page's function, in the section
   it belongs to.
2. Add the texts to `settings_strings` in `crates/i18n/src/lib.rs`.
3. Send the value in `send_settings`, and a number's default in `defaults`; handle the change in
   `apply_setting` (`crates/desktop/src/app.rs`).
4. Wire it in `Wire` with `OnToggle`, `OnCombo`, `OnSlider`, `WireColor`, `OnText` or `OnClick`.
5. Check it in light and dark, in Polish, at 640 wide, with the keyboard, and by dragging.

## Sources

The cross-platform design guidance used here covers [familiarity and simplicity](https://developer.apple.com/design/human-interface-guidelines/design-principles),
[layout](https://developer.apple.com/design/human-interface-guidelines/layout),
[settings](https://developer.apple.com/design/human-interface-guidelines/settings),
[accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility),
[color](https://developer.apple.com/design/human-interface-guidelines/color),
[typography](https://developer.apple.com/design/human-interface-guidelines/typography) and
[widgets](https://developer.apple.com/design/human-interface-guidelines/widgets).
Use Windows conventions for controls, input and window behavior.

- [Guidelines for app settings](https://learn.microsoft.com/windows/apps/design/app-settings/guidelines-for-app-settings)
- [Slider](https://learn.microsoft.com/windows/apps/develop/ui/controls/slider), [toggle switch](https://learn.microsoft.com/windows/apps/develop/ui/controls/toggles), [combo box](https://learn.microsoft.com/windows/apps/develop/ui/controls/combo-box), [dialogs](https://learn.microsoft.com/windows/apps/develop/ui/controls/dialogs-and-flyouts/dialogs)
- [Content basics](https://learn.microsoft.com/windows/apps/design/basics/content-basics), [typography](https://learn.microsoft.com/windows/apps/design/signature-experiences/typography)
- [SettingsCard and SettingsExpander](https://learn.microsoft.com/dotnet/communitytoolkit/windows/settingscontrols/settingscard)
