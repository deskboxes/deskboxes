//! Windows' look for widgets, drawn by us: the sizes, colors and states of WinUI's controls
//! (Microsoft, MIT license: `microsoft-ui-xaml`, its theme resources) and the layout of Microsoft's
//! guide for Windows widgets. No WinUI is loaded for them.
//!
//! A widget is a header 48 high (its icon and its name, small and plain), then what it shows, 16 in
//! from its edges. All text begins at `TEXT`. The accent color is for what is on, never for words.

use super::{
    gfx::{alpha, mix, Face},
    icons::Icon,
    Ground, Look,
};
use crate::app::App;
use deskboxes_core::Rect;
use deskboxes_render::{self as r, rgba, Color, Dc, Paint, Shape};

/// The height of a widget's header. (Tighter than Windows' 48 and 16: the room is for what it shows.)
pub const HEADER: f32 = 44.0;
/// The room between a widget's edge and its text, icons and figures.
pub const EDGE: f32 = 16.0;
/// The room between a widget's edge and a tile (a card, a filled row), and in the tile before what is on it: so
/// that stands under the text outside tiles. (As a notification in Windows' notification center.)
pub const TILE: f32 = 8.0;
/// The right edge of a list's scroll bar: on the frame, as everything else in the widget. (Not in the
/// empty margin beside it.) `tiles`: it lies on their right side, inside them.
pub fn bar_edge(rc: Rect, tiles: bool) -> f32 {
    rc.w - if tiles { TILE + 4.0 } else { EDGE }
}
/// The room rows leave for it at their right while there is more than fits.
pub const BAR_ROOM: f32 = 12.0;
/// Where the text of the header and of every row begins: after an icon, 20 wide, in the middle of
/// `ICON`.
pub const TEXT: f32 = 44.0;
/// The middle of the icons before it.
pub const ICON: f32 = 26.0;
/// A button that is only an icon.
pub const BUTTON: f32 = 28.0;

/// The text sizes of Windows (its type ramp) that are in use.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Type {
    /// 12 regular: the header, and what is said about something.
    Caption,
    /// 12 semibold: what is over a column.
    Label,
    /// 14 regular: nearly everything.
    Body,
    /// 14 semibold: the title of what is under it.
    Strong,
    /// 13 regular: what is in a list of much to read. (Not one of Windows'.)
    Item,
    /// 20, 28 and 68 semibold: a figure, the larger the more it is what the widget is about.
    Subtitle,
    Title,
    Display,
    /// 64 light: the same on glass.
    Large,
}

impl Type {
    fn font(self) -> (Face, f32, i32) {
        match self {
            Type::Caption => (Face::Small, 12.0, 400),
            Type::Label => (Face::Small, 12.0, 600),
            Type::Body => (Face::Text, 14.0, 400),
            Type::Strong => (Face::Text, 14.0, 600),
            Type::Item => (Face::Text, 13.0, 400),
            Type::Subtitle => (Face::Display, 20.0, 600),
            Type::Title => (Face::Display, 28.0, 600),
            Type::Display => (Face::Display, 68.0, 600),
            Type::Large => (Face::Display, 64.0, 300),
        }
    }

}

/// Colors of WinUI's theme (`Common_themeresources`), on dark or on light.
fn on(light: bool, dark: (u8, f32), bright: (u8, f32)) -> Color {
    let (v, a) = if light { bright } else { dark };
    rgba(v, v, v, a)
}

/// Text, second and third (`TextFillColorPrimary`, `Secondary`, `Tertiary`).
pub fn text_colors(light: bool) -> [Color; 3] {
    [on(light, (255, 1.0), (0, 0.894)), on(light, (255, 0.773), (0, 0.62)), on(light, (255, 0.529), (0, 0.447))]
}

/// `TextFillColorDisabled`: also the days of the months around the one shown.
pub fn faint(light: bool) -> Color {
    on(light, (255, 0.365), (0, 0.361))
}

/// `ControlFillColorDefault`, `Secondary` and the line around it: a button at rest, pointed at.
pub fn control(light: bool, hot: f32) -> Color {
    let (rest, over) = if light { (rgba(255, 255, 255, 0.7), rgba(249, 249, 249, 0.5)) } else { (rgba(255, 255, 255, 0.059), rgba(255, 255, 255, 0.082)) };
    mix(rest, over, hot)
}

/// `ControlStrongFillColorDefault`: a slider's track.
pub fn strong(light: bool) -> Color {
    on(light, (255, 0.545), (0, 0.447))
}

/// `SubtleFillColorSecondary`: a row or an icon button pointed at.
pub fn subtle(light: bool) -> Color {
    on(light, (255, 0.059), (0, 0.035))
}

/// A battery's ring on glass: full enough, or `low`. (Shapes this large need no contrast as letters do.)
pub fn ring_color(light: bool, low: bool) -> Color {
    match (low, light) {
        (true, _) => rgba(0xFF, 0x4B, 0x42, 1.0),
        (false, false) => rgba(0x3D, 0xD6, 0x65, 1.0),
        (false, true) => rgba(0x22, 0xB0, 0x4B, 1.0),
    }
}

/// `c` as it shows on this glass: a bar as orange as the wallpaper behind it would be gone.
fn shown_on(look: &Look, c: Color) -> Color {
    crate::appearance::toward_text(c, look.fg, look.tint, 1.9)
}

/// The line around a text box: Windows' (as wide as said), one of the user's own (its width), or none.
#[derive(Clone, Copy)]
pub enum BoxLine {
    Usual(f32),
    Own(Color, f32),
    None,
}

/// A slider's round thumb, and the dot in it as it is: at rest, pointed at, held (`SliderInnerThumb`).
const THUMB: f32 = 18.0;
const DOT: f32 = 12.0;
const DOT_REST: f32 = 0.86;
const DOT_HOT: f32 = 1.167;
const DOT_HELD: f32 = 0.71;

/// The room for what a widget shows, under its header.
pub fn content(rc: Rect) -> Rect {
    Rect::new(EDGE, HEADER, rc.w - 2.0 * EDGE, rc.h - HEADER - EDGE)
}

/// The same for tiles.
pub fn tiles(rc: Rect) -> Rect {
    Rect::new(TILE, HEADER, rc.w - 2.0 * TILE, rc.h - HEADER - TILE)
}

/// The same as wide as the widget, for what stands in the middle.
pub fn under_header(rc: Rect) -> Rect {
    Rect::new(0.0, HEADER, rc.w, rc.h - HEADER - EDGE)
}

/// The button `i` from the right in the header: its icon ends where everything does.
pub fn head_button(rc: Rect, i: usize) -> Rect {
    Rect::new(rc.w - EDGE + 6.0 - BUTTON - i as f32 * (BUTTON + 4.0), (HEADER - BUTTON) / 2.0, BUTTON, BUTTON)
}

/// The same in the style Glass: as far from the right as from the top, one beside the other.
pub fn head_button_on(rc: Rect, i: usize, glass: bool) -> Rect {
    if !glass {
        return head_button(rc, i);
    }
    Rect::new(rc.w - HEADER / 2.0 - BUTTON / 2.0 - i as f32 * BUTTON, (HEADER - BUTTON) / 2.0, BUTTON, BUTTON)
}

/// What a button that is only a sign is on glass.
#[derive(Clone, Copy, PartialEq)]
pub enum Sign {
    /// Something small beside what the widget shows (refresh, eject), or one of several on a tray: only its sign.
    Bare,
    /// What belongs to the widget itself: on a disc.
    Disc,
    /// The same that is on or off: filled while it is on.
    Lit(bool),
}

/// The disc of such a button, and its sign.
pub const DISC: f32 = 26.0;
pub const SIGN: f32 = 16.0;

/// A thumb of glass that is held: how far it has grown (a little more than it will be, on the way), and how far it is
/// clear. White at rest.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Lens {
    pub grown: f32,
    pub clear: f32,
}

/// One that is held or was just let go.
#[derive(Clone, Copy, Debug)]
pub struct Grip {
    since: std::time::Instant,
    from: Lens,
    held: bool,
    moves: bool,
}

/// From 0 to 1, a tenth further on the way.
fn over(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + u * u * (2.7 * u + 1.7)
}

impl Grip {
    pub fn new(held: bool, was: Option<Grip>, moves: bool) -> Grip {
        Grip { since: std::time::Instant::now(), from: was.map(|g| g.lens()).unwrap_or_default(), held, moves }
    }

    fn passed(&self) -> f32 {
        if self.moves { self.since.elapsed().as_secs_f32() } else { 1.0 }
    }

    pub fn lens(&self) -> Lens {
        self.lens_after(self.passed())
    }

    fn lens_after(&self, s: f32) -> Lens {
        use crate::pace::{LARGE, NORMAL, QUICK};
        let to = if self.held { 1.0 } else { 0.0 };
        // (Clear at once. White again a little slower, as it shrinks.)
        let clear = smooth(s / if self.held { QUICK } else { NORMAL });
        Lens { grown: self.from.grown + (to - self.from.grown) * over(s / LARGE), clear: self.from.clear + (to - self.from.clear) * clear }
    }

    /// What is left of how far it was pulled past the end.
    pub fn pulled(&self, by: f32) -> f32 {
        if self.held { by } else { by * (1.0 - over(self.passed() / crate::pace::LARGE)) }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The line a thumb of glass is on: from where to where, how far it is filled, how thick, its two colors.
struct Line {
    from: f32,
    to: f32,
    at: f32,
    h: f32,
    full: Color,
    rest: Color,
}

/// How much of a clear thumb's width bends what is under it, at each end.
const LENS_END: f32 = 0.15;

/// How large a thumb on glass is.
const GLASS_THUMB: (f32, f32) = (21.5, 14.0);

/// The scroll bar of a list from `y` to `y + h` of widget `w`. On glass it lies over the list, beside its text, and
/// ends before the round corner.
pub fn track(w: &deskboxes_core::Widget, rc: Rect, tiles: bool, (y, h): (f32, f32), max: f32, s: f32) -> Option<crate::scrollbar::Track> {
    use crate::scrollbar::Track;
    if !super::is_glass(w) {
        return Track::right(bar_edge(rc, tiles), y, h, h, max, s);
    }
    let inner = (super::widget_radius(w) - OVER).max(0.0);
    let corner = super::widget_radius(w) - (super::widget_radius(w).powi(2) - inner.powi(2)).max(0.0).sqrt();
    Track::over(rc.w - OVER, y, (rc.h - corner - 3.0 - y).min(h + EDGE).max(24.0), h, max, s)
}
/// How far from the widget's edge it is there.
const OVER: f32 = 3.0;

/// How high the rows of a list are: four fill the small and the medium widget, nine the large one.
pub fn row_h(rc: Rect) -> f32 {
    let room = content(rc).h;
    room / (room / if room < 160.0 { 26.0 } else { 31.0 }).floor().max(3.0)
}

/// Where on a slider's track `at` (its middle line, all the way) the thumb's middle is.
fn thumb_x(at: Rect, value: f32) -> f32 {
    at.x + THUMB / 2.0 + (at.w - THUMB) * value.clamp(0.0, 1.0)
}

/// How far a slider's line can be pulled past its end.
pub const PULL: f32 = 7.0;

/// How far it is, with the pointer at `x`.
pub fn pull(at: Rect, x: f32) -> f32 {
    let past = if x > at.right() { x - at.right() } else { (x - at.x).min(0.0) };
    past.signum() * PULL * (1.0 - (-past.abs() / 36.0).exp())
}

/// Where the line of a slider at `at` begins and ends then: the end that is pulled goes along, the other a third of it.
pub fn pulled_line(at: Rect, pull: f32) -> (f32, f32) {
    let (near, far) = if pull < 0.0 { (pull, 0.35 * pull) } else { (0.35 * pull, pull) };
    (at.x + near, at.right() + far)
}

/// The value (0 to 1) of one on glass, where its line ends at `x`.
pub fn line_value(at: Rect, x: f32) -> f32 {
    ((x - at.x) / at.w.max(1.0)).clamp(0.0, 1.0)
}

/// The value (0 to 1) with the thumb's middle at `x`.
pub fn slider_value(at: Rect, x: f32) -> f32 {
    ((x - at.x - THUMB / 2.0) / (at.w - THUMB).max(1.0)).clamp(0.0, 1.0)
}

/// The line around a flyout or a tooltip (`SurfaceStrokeColorFlyout`).
pub fn flyout_line(light: bool) -> Color {
    rgba(0, 0, 0, if light { 0.059 } else { 0.2 })
}

/// A small surface that lies over everything for a moment (the undo bar, a page's name, a tooltip):
/// WinUI's flyout, solid as those are without transparency. (Its look for what is on it.)
pub fn flyout(dc: &Dc, at: Rect, rad: f32, light: bool) -> r::R<Look> {
    super::gfx::soft_shadow(dc, at, rad, if rad > 4.0 { 14 } else { 5 }, 1.0)?;
    let bg = if light { rgba(0xFC, 0xFC, 0xFC, 1.0) } else { rgba(0x2C, 0x2C, 0x2C, 1.0) };
    r::fill_round(dc, super::rf(at), rad, bg)?;
    flyout_look(dc, at, rad, light, bg)
}

/// The line around a flyout whose surface (about `bg`) is there already, and the look for what is on it.
pub fn flyout_look(dc: &Dc, at: Rect, rad: f32, light: bool, bg: Color) -> r::R<Look> {
    r::stroke_round(dc, super::rf(at.inflate(-0.5)), rad - 0.5, flyout_line(light), 1.0)?;
    let (ar, ag, ab) = crate::app::accent_on(light);
    let accent = rgba(ar, ag, ab, 1.0);
    Ok(super::controls_look(light, bg, rgba(0, 0, 0, 1.0), accent, crate::appearance::ink(accent), false))
}

impl App {
    /// `s` in one of Windows' sizes, in the middle of the line `cy`: from `x` on (`align` 0), or up
    /// to it (1). Its width.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn win_text(&self, dc: &Dc, s: &str, t: Type, x: f32, cy: f32, align: f32, max_w: f32, c: Color) -> r::R<f32> {
        let (face, size, weight) = t.font();
        self.text(dc, s, face, size, weight, x, cy + size * 0.35, align, max_w, c)
    }

    pub(crate) fn win_width(&self, s: &str, t: Type) -> f32 {
        let (face, size, weight) = t.font();
        self.text_width(s, face, size, weight)
    }

    /// `s` small, over up to `most` lines `width` wide, all of them in the middle of `cy`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn win_lines(&self, dc: &Dc, s: &str, x: f32, cy: f32, width: f32, most: usize, c: Color) -> r::R<()> {
        let lines = self.win_wrap(s, Type::Caption, width, most);
        let top = cy - (lines.len() as f32 - 1.0) * 8.0;
        for (i, l) in lines.iter().enumerate() {
            self.win_text(dc, l, Type::Caption, x, top + i as f32 * 16.0, 0.0, width, c)?;
        }
        Ok(())
    }

    /// `s` in lines of at most `width`, `most` of them.
    pub(crate) fn win_wrap(&self, s: &str, t: Type, width: f32, most: usize) -> Vec<String> {
        let mut lines: Vec<String> = vec![];
        for word in s.split_whitespace() {
            match lines.last_mut() {
                Some(l) if self.win_width(&format!("{l} {word}"), t) <= width => {
                    l.push(' ');
                    l.push_str(word);
                }
                _ => lines.push(word.into()),
            }
        }
        // (What does not fit in the last line is cut off there.)
        if lines.len() > most {
            let rest = lines.split_off(most - 1).join(" ");
            lines.push(rest);
        }
        lines
    }

    /// What a widget says in place of its contents, in the middle of `at`: an icon, what is so and,
    /// where there is something to do about it, that.
    pub(crate) fn win_empty(&self, dc: &Dc, at: Rect, icon: &Icon, title: &str, more: &str, look: &Look) -> r::R<()> {
        let width = at.w - 2.0 * EDGE;
        let title = self.win_wrap(title, Type::Body, width, 3);
        let mut more = self.win_wrap(more, Type::Caption, width, 2);
        let high = |more: &Vec<String>| 28.0 + 20.0 * title.len() as f32 + if more.is_empty() { 0.0 } else { 4.0 + 16.0 * more.len() as f32 };
        // (What there is no room for is left out whole.)
        if high(&more) > at.h + 1.0 {
            more.clear();
        }
        let (cx, mut y) = (at.x + at.w / 2.0, at.y + ((at.h - high(&more)) / 2.0).max(0.0));
        self.icon(dc, icon, cx, y + 10.0, look.icon.unwrap_or(look.fg2))?;
        y += 28.0;
        for l in &title {
            self.win_text(dc, l, Type::Body, cx, y + 10.0, 0.5, width, look.fg)?;
            y += 20.0;
        }
        for l in &more {
            self.win_text(dc, l, Type::Caption, cx, y + 12.0, 0.5, width, look.fg2)?;
            y += 16.0;
        }
        Ok(())
    }

    /// Where the parts of `win_ask` go in `at`: the lines of its title, its top, whether there is room
    /// for the icon, and the button.
    pub(crate) fn win_ask_places(&self, at: Rect, title: &str, button: &str) -> (Vec<String>, f32, bool, Rect) {
        const GAP: f32 = 12.0;
        let title = self.win_wrap(title, Type::Body, at.w - 2.0 * EDGE, 3);
        let under = 20.0 * title.len() as f32 + GAP + BUTTON;
        let icon = 28.0 + under <= at.h + 1.0;
        let high = if icon { 28.0 + under } else { under };
        let y = at.y + ((at.h - high) / 2.0).max(0.0);
        let w = self.win_button_w(button).min(at.w - 2.0 * EDGE);
        (title, y, icon, Rect::new(at.x + (at.w - w) / 2.0, y + high - BUTTON, w, BUTTON))
    }

    /// What a widget says in place of its contents where there is something to do about it: an icon,
    /// what is so, and the button for that (its place: `win_ask_places`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn win_ask(&self, dc: &Dc, at: Rect, icon: &Icon, title: &str, button: &str, hot: f32, look: &Look) -> r::R<()> {
        let (lines, mut y, has_icon, b) = self.win_ask_places(at, title, button);
        let cx = at.x + at.w / 2.0;
        if has_icon {
            self.icon(dc, icon, cx, y + 10.0, look.icon.unwrap_or(look.fg2))?;
            y += 28.0;
        }
        for l in &lines {
            self.win_text(dc, l, Type::Body, cx, y + 10.0, 0.5, at.w - 2.0 * EDGE, look.fg)?;
            y += 20.0;
        }
        self.win_text_button(dc, button, b, hot, look)
    }

    /// Something that belongs together, on a card.
    pub(crate) fn win_card(&self, dc: &Dc, at: Rect, hot: f32, look: &Look) -> r::R<()> {
        self.win_card_round(dc, at, look.tile_rad(at), hot, look)
    }

    /// One of several under each other: a card, or on glass only a thin line over it (not over the `first`), to the
    /// widget's edge.
    pub(crate) fn win_list_card(&self, dc: &Dc, at: Rect, hot: f32, first: bool, look: &Look) -> r::R<()> {
        if !look.glass {
            return self.win_card(dc, at, hot, look);
        }
        if !first {
            self.glass_line(dc, at.x + TILE, at.right() + TILE, at.y - 2.0, look)?;
        }
        if hot > 0.0 { r::fill_round(dc, super::rf(at), look.tile_rad(at), alpha(look.fg, 0.08 * hot * look.fg.a)) } else { Ok(()) }
    }

    /// The thin line between two things on glass.
    pub(crate) fn glass_line(&self, dc: &Dc, x: f32, right: f32, y: f32, look: &Look) -> r::R<()> {
        r::fill_rect(dc, super::rf(Rect::new(x, r::on_pixel(y, self.scale), right - x, 1.0)), alpha(look.fg, 0.14 * look.fg.a))
    }

    /// The same with corners of its own.
    pub(crate) fn win_card_round(&self, dc: &Dc, at: Rect, rad: f32, hot: f32, look: &Look) -> r::R<()> {
        if look.glass {
            // (A lighter shade of the glass, no line around it.)
            let (rest, more) = if look.white() { ((0, 0.045), (0, 0.035 * hot)) } else { ((255, 0.34), (255, 0.2 * hot)) };
            r::fill_round(dc, super::rf(at), rad, on(look.light, (255, 0.10), rest))?;
            return if hot > 0.0 { r::fill_round(dc, super::rf(at), rad, on(look.light, (255, 0.07 * hot), more)) } else { Ok(()) };
        }
        let (fill, line) = super::card(look.light);
        // (On Glass as much of a card as keeps it glass.)
        let fill = if look.ground.liquid().is_some() { Color { a: if look.light { 0.26 } else { 0.085 }, ..fill } } else { fill };
        r::fill_round(dc, super::rf(at), rad, fill)?;
        if hot > 0.0 {
            r::fill_round(dc, super::rf(at), rad, alpha(subtle(look.light), hot))?;
        }
        r::stroke_round(dc, super::rf(at.inflate(-0.5)), rad - 0.5, line, 1.0)
    }

    /// How far something is, along the line `cy`: WinUI's ProgressBar.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn win_bar(&self, dc: &Dc, x: f32, cy: f32, w: f32, part: f32, c: Color, look: &Look) -> r::R<()> {
        let (snap, wide) = (|v: f32| (v * self.scale).round() / self.scale, w * part.clamp(0.0, 1.0));
        if look.glass {
            const H: f32 = 5.0;
            r::fill_round(dc, r::rect(x, cy - H / 2.0, w, H), H / 2.0, on(look.light, (255, 0.2), (0, 0.12)))?;
            return if wide > 0.0 { r::fill_round(dc, r::rect(x, cy - H / 2.0, wide.max(H), H), H / 2.0, shown_on(look, c)) } else { Ok(()) };
        }
        let y = snap(cy - 0.5);
        if w - wide > 0.5 {
            r::fill_rect(dc, r::rect(x + wide, y, w - wide, snap(1.0).max(1.0 / self.scale)), strong(look.light))?;
        }
        if wide > 0.0 {
            // (Something, however little, can be seen.)
            r::fill_round(dc, r::rect(x, y - 1.0, wide.max(3.0), 3.0), 1.5, c)?;
        }
        Ok(())
    }

    /// How much of something there is, as a ring around `(cx, cy)`: from the top, the way a clock goes.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn glass_ring(&self, dc: &Dc, (cx, cy, rad): (f32, f32, f32), wide: f32, part: f32, c: Color, look: &Look) -> r::R<()> {
        use std::f32::consts::TAU;
        dc.stroke(Shape::Circle(cx, cy, rad), on(look.light, (255, 0.2), (0, 0.12)), wide, None)?;
        let (part, c) = (part.clamp(0.0, 1.0), shown_on(look, c));
        if part >= 0.999 {
            return dc.stroke(Shape::Circle(cx, cy, rad), c, wide, None);
        }
        if part <= 0.0 {
            return Ok(());
        }
        let n = (part * (rad * 2.2).max(24.0)).ceil().max(2.0);
        let pts: Vec<(f32, f32)> = (0..=n as usize).map(|i| TAU * (part * i as f32 / n - 0.25)).map(|a| (cx + rad * a.cos(), cy + rad * a.sin())).collect();
        dc.stroke(Shape::Path(super::gfx::polyline(&self.gpu.factory, &pts, false)?), c, wide, Some(&self.shapes()?.round))
    }

    /// WinUI's switch, 40 by 20. `lit`: how far it is on.
    pub(crate) fn win_switch(&self, dc: &Dc, at: Rect, lit: f32, (hot, down): (f32, f32), look: &Look) -> r::R<()> {
        let rad = at.h / 2.0;
        if look.glass {
            // (A thumb wider than it is high, in a track without a line.)
            r::fill_round(dc, super::rf(at), rad, mix(on(look.light, (255, 0.24), (0, 0.16)), if look.mono { alpha(look.fg, 0.5) } else { super::glass::color(super::glass::GREEN, look.light) }, lit))?;
            let (tw, room) = (at.h * 1.28, 2.0);
            let x = at.x + room + (at.w - tw - 2.0 * room) * lit;
            return self.glass_thumb(dc, (x + tw / 2.0, at.y + rad), (tw, at.h - 2.0 * room), 1.0, Lens { grown: down, clear: down }, None, look);
        }
        r::fill_round(dc, super::rf(at), rad, alpha(on(look.light, (0, 0.1), (0, 0.024)), 1.0 - lit))?;
        r::stroke_round(dc, super::rf(at.inflate(-0.5)), rad - 0.5, alpha(strong(look.light), 1.0 - lit), 1.0)?;
        r::fill_round(dc, super::rf(at), rad, alpha(look.accent, lit * (1.0 - 0.1 * hot)))?;
        let x = at.x + rad + (at.w - 2.0 * rad) * lit;
        dc.fill(Shape::Circle(x, at.y + rad, 6.0 + hot), mix(look.fg2, look.on_accent, lit))
    }

    /// The white thumb of a switch or a slider on glass, `size` large around (`cx`, `cy`), with the shadow it throws
    /// (`there`: how far it is there). While it is held it is half as large again and clear: what is under it shows
    /// through, the ends of the line it is on go out along its edge, in blue and orange as through any thick lens.
    #[allow(clippy::too_many_arguments)]
    fn glass_thumb(&self, dc: &Dc, (cx, cy): (f32, f32), size: (f32, f32), there: f32, lens: Lens, line: Option<Line>, look: &Look) -> r::R<()> {
        let k = (0.55 + 0.45 * there) * (1.0 + 0.54 * lens.grown);
        let (w, h, clear) = (size.0 * k, size.1 * k, lens.clear.clamp(0.0, 1.0));
        let (at, rad) = (Rect::new(cx - w / 2.0, cy - h / 2.0, w, h), h / 2.0);
        for (grow, down, a) in [(1.5, 1.5, 0.06), (0.75, 1.0, 0.10)] {
            r::fill_round(dc, super::rf(Rect::new(at.x - grow, at.y - grow + down, at.w + 2.0 * grow, at.h + 2.0 * grow)), rad + grow, rgba(0, 0, 0, a * there * (1.0 - 0.7 * clear)))?;
        }
        if clear > 0.0 {
            let glass = |top: f32, foot: f32| Paint::linear(cx, at.y, cx, at.bottom(), &[(0.0, rgba(255, 255, 255, top * clear)), (1.0, rgba(255, 255, 255, foot * clear))]);
            super::gfx::fill_round_b(dc, at, rad, &if look.light { glass(0.45, 0.25) } else if look.mono { glass(0.08, 0.15) } else { glass(0.05, 0.08) })?;
            if let Some(l) = &line {
                // (In the middle of the lens the line is as it is.)
                let deep = at.w * LENS_END;
                r::push_clip(dc, r::rect(at.x + deep, cy - l.h, at.w - 2.0 * deep, 2.0 * l.h));
                let inside = if l.at > l.from + 0.5 { r::fill_round(dc, r::rect(l.from, cy - l.h / 2.0, (l.at - l.from).max(l.h), l.h), l.h / 2.0, alpha(l.full, l.full.a * clear)) } else { Ok(()) };
                r::pop_clip(dc);
                inside?;
                for side in [-1.0, 1.0] {
                    self.lens_end(dc, at, side, l, clear)?;
                }
            }
        }
        r::fill_round(dc, super::rf(at), rad, rgba(255, 255, 255, there * (1.0 - clear)))?;
        if clear <= 0.0 {
            return Ok(());
        }
        // (Its edge is brightest below, and as thin as a line can be.)
        let thin = 1.0 / self.scale.max(1.0);
        let rim = |a: f32| if look.light { rgba(0, 0, 0, 0.45 * a * clear) } else { rgba(255, 255, 255, a * clear) };
        let edge = Paint::linear(cx, at.y, cx, at.bottom(), &[(0.0, rim(0.2)), (0.5, rim(0.45)), (1.0, rim(0.62))]);
        dc.stroke(Shape::Round(super::rf(at.inflate(-thin / 2.0)), rad - thin / 2.0), edge, thin, None)
    }

    /// Where line `l` goes into the lens `at` on one `side` (-1 left, 1 right).
    fn lens_end(&self, dc: &Dc, at: Rect, side: f32, l: &Line, clear: f32) -> r::R<()> {
        let rim = at.x + at.w / 2.0 + side * at.w / 2.0;
        if (side < 0.0 && rim < l.from + 1.0) || (side > 0.0 && rim > l.to - 1.0) {
            return Ok(());
        }
        const N: usize = 8;
        let (rad, deep) = (at.h / 2.0, at.w * LENS_END);
        // (From the edge in: how high the line is there, never more than the lens. Around the middle of the edge: the
        // same shapes wherever the lens is.)
        let half = |i: usize, more: f32| {
            let u = i as f32 / N as f32;
            let d = u * deep;
            (l.h / 2.0 * (1.0 + 1.7 * more * (1.0 - u).powf(2.2))).min(((rad * rad - (rad - d).powi(2)).max(0.0)).sqrt() - 0.3).max(0.0)
        };
        let x = |i: usize| -side * i as f32 / N as f32 * deep;
        let shape = |a: &dyn Fn(usize) -> f32, b: &dyn Fn(usize) -> f32| -> r::R<_> {
            let pts: Vec<(f32, f32)> = (0..=N).map(|i| (x(i), a(i))).chain((0..=N).rev().map(|i| (x(i), b(i)))).collect();
            super::gfx::polyline(&self.gpu.factory, &pts, true)
        };
        // (What is left of a faint line there is a little lighter than it, and its colors are faint too.)
        let filled = l.at > rim;
        let (c, much) = if filled { (l.full, 0.8) } else { (alpha(l.rest, (l.rest.a * 2.2).min(1.0)), 0.3) };
        let (blue, orange) = (rgba(0x3A, 0x9B, 0xFF, much * clear), rgba(0xFF, 0xA8, 0x3A, much * clear));
        let (above, below) = if side < 0.0 { (blue, orange) } else { (orange, blue) };
        r::translated(dc, rim, at.y + rad, || {
            super::gfx::fill_c(dc, &shape(&|i| -half(i, 1.7), &|i| -half(i, 1.0))?, above)?;
            super::gfx::fill_c(dc, &shape(&|i| half(i, 1.0), &|i| half(i, 1.7))?, below)?;
            super::gfx::fill_c(dc, &shape(&|i| -half(i, 1.0), &|i| half(i, 1.0))?, alpha(c, c.a * clear))
        })
    }

    /// A slider on glass: white as far as it goes, the rest a little darker than the glass. Its thumb is there only
    /// while it is pointed at or held. Pulled `pull` past an end, the line goes along and gets thinner.
    pub(crate) fn glass_slider(&self, dc: &Dc, at: Rect, value: f32, hot: f32, (lens, pull): (Lens, f32), look: &Look) -> r::R<()> {
        let (from, to) = pulled_line(at, pull);
        let (cy, h, w) = (at.y + at.h / 2.0, 4.0 * (1.0 - 0.04 * pull.abs().min(8.0)), GLASS_THUMB.0);
        let x = from + (to - from) * value.clamp(0.0, 1.0);
        let rest = if look.mono && !look.light { rgba(0, 0, 0, 0.26) } else { on(look.light, (255, 0.17), (0, 0.11)) };
        let full = if look.light { alpha(look.fg, 0.8) } else { rgba(255, 255, 255, 1.0) };
        r::fill_round(dc, r::rect(from, cy - h / 2.0, to - from, h), h / 2.0, rest)?;
        if x > from + 0.5 {
            r::fill_round(dc, r::rect(from, cy - h / 2.0, (x - from).max(h), h), h / 2.0, full)?;
        }
        let there = hot.max(lens.clear).max(lens.grown).min(1.0);
        if there <= 0.01 {
            return Ok(());
        }
        // (Never past the ends of the line at rest.)
        let cx = x.clamp(from + w / 2.0, to - w / 2.0);
        self.glass_thumb(dc, (cx, cy), GLASS_THUMB, there, lens, Some(Line { from, to, at: x, h, full, rest }), look)
    }

    /// WinUI's button with words on it.
    pub(crate) fn win_text_button(&self, dc: &Dc, text: &str, at: Rect, hot: f32, look: &Look) -> r::R<()> {
        let light = look.light;
        let rad = look.button_rad(at);
        if look.glass {
            r::fill_round(dc, super::rf(at), rad, on(light, (255, 0.16 + 0.08 * hot), (0, 0.08 + 0.05 * hot)))?;
            return self.win_text(dc, text, Type::Strong, at.x + at.w / 2.0, at.y + at.h / 2.0, 0.5, at.w - 16.0, look.fg).map(|_| ());
        }
        r::fill_round(dc, super::rf(at), rad, control(light, hot))?;
        let (near, far) = (on(light, (255, 0.094), (0, 0.161)), on(light, (255, 0.071), (0, 0.059)));
        let edge = if light { Paint::linear(at.x, at.bottom(), at.x, at.bottom() - 3.0, &[(0.33, near), (1.0, far)]) } else { Paint::linear(at.x, at.y, at.x, at.y + 3.0, &[(0.33, near), (1.0, far)]) };
        dc.stroke(Shape::Round(super::rf(at.inflate(-0.5)), (rad - 0.5).max(0.0)), edge, 1.0, None)?;
        self.win_text(dc, text, Type::Body, at.x + at.w / 2.0, at.y + at.h / 2.0, 0.5, at.w - 16.0, look.fg).map(|_| ())
    }

    /// The same for what is most likely wanted: filled with the accent color (`AccentButtonStyle`).
    pub(crate) fn win_accent_button(&self, dc: &Dc, text: &str, at: Rect, hot: f32, look: &Look) -> r::R<()> {
        if look.glass {
            r::fill_round(dc, super::rf(at), look.button_rad(at), alpha(look.accent, 1.0 - 0.1 * hot))?;
            return self.win_text(dc, text, Type::Strong, at.x + at.w / 2.0, at.y + at.h / 2.0, 0.5, at.w - 16.0, look.on_accent).map(|_| ());
        }
        r::fill_round(dc, super::rf(at), 4.0, alpha(look.accent, 1.0 - 0.1 * hot))?;
        let (near, far) = (rgba(0, 0, 0, if look.light { 0.4 } else { 0.137 }), rgba(255, 255, 255, 0.078));
        dc.stroke(Shape::Round(super::rf(at.inflate(-0.5)), 3.5), Paint::linear(at.x, at.bottom(), at.x, at.bottom() - 3.0, &[(0.33, near), (1.0, far)]), 1.0, None)?;
        self.win_text(dc, text, Type::Body, at.x + at.w / 2.0, at.y + at.h / 2.0, 0.5, at.w - 16.0, look.on_accent).map(|_| ())
    }

    /// WinUI's text box, without its text: `ControlFillColorDefault` (typed into:
    /// `ControlFillColorInputActive`), a line around it that is strong at its bottom, and the accent
    /// color there while it is typed into. `line`: another line in place of the usual one.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn win_text_box(&self, dc: &Dc, at: Rect, rad: f32, hot: f32, focused: bool, own: bool, line: BoxLine, look: &Look) -> r::R<()> {
        let light = look.light;
        if look.glass {
            // (A shade of its own on the glass, no line: what is typed and the caret say that it is typed into.)
            return r::fill_round(dc, super::rf(at), rad, on(light, (255, 0.10 + 0.04 * hot), (0, 0.075 + 0.03 * hot)));
        }
        let fill = match (focused, own) {
            (false, false) => control(light, hot),
            // (In a color scheme, a shade of its colors: white or gray would take them out of it.)
            (false, true) if light => rgba(255, 255, 255, 0.35 - 0.1 * hot),
            (false, true) => alpha(look.accent, 0.07 + 0.03 * hot),
            (true, true) => on(light, (0, 0.3), (255, 0.6)),
            (true, false) => on(light, (0x1E, 0.7), (255, 1.0)),
        };
        r::fill_round(dc, super::rf(at), rad, fill)?;
        match line {
            BoxLine::None => {}
            BoxLine::Own(c, w) => r::stroke_round(dc, super::rf(at.inflate(-w / 2.0)), (rad - w / 2.0).max(0.0), c, w)?,
            BoxLine::Usual(w) => {
                let (side, bottom) = (on(light, (255, 0.071), (0, 0.059)), on(light, (255, 0.545), (0, 0.447)));
                let edge = Paint::linear(at.x, at.bottom(), at.x, at.bottom() - w - 1.0, &[(0.5, if focused { side } else { bottom }), (1.0, side)]);
                dc.stroke(Shape::Round(super::rf(at.inflate(-w / 2.0)), (rad - w / 2.0).max(0.0)), edge, w, None)?;
            }
        }
        if focused {
            r::push_clip(dc, r::rect(at.x, at.bottom() - 2.0, at.w, 2.0));
            let line = r::fill_round(dc, super::rf(at), rad, look.accent);
            r::pop_clip(dc);
            line?;
        }
        Ok(())
    }

    /// A filter of Windows Search: a pill, `at` its place; the chosen one in the accent color, coming in by `part`.
    pub(crate) fn win_pill(&self, dc: &Dc, text: &str, at: Rect, hot: bool, chosen: bool, part: f32, look: &Look) -> r::R<()> {
        let (light, rad, hot) = (look.light, at.h / 2.0, f32::from(hot));
        if look.glass {
            r::fill_round(dc, super::rf(at), rad, on(light, (255, 0.12 + 0.07 * hot), (0, 0.06 + 0.04 * hot)))?;
        } else {
            r::fill_round(dc, super::rf(at), rad, control(light, hot))?;
            r::stroke_round(dc, super::rf(at.inflate(-0.5)), rad - 0.5, on(light, (255, 0.071), (0, 0.078)), 1.0)?;
        }
        if chosen {
            r::fill_round(dc, super::rf(at), rad, alpha(look.accent, (1.0 - 0.1 * hot) * part))?;
        }
        let ink = if chosen && part > 0.5 { look.on_accent } else { look.fg };
        self.win_text(dc, text, Type::Body, at.x + at.w / 2.0, at.y + at.h / 2.0, 0.5, at.w, ink).map(|_| ())
    }

    /// How wide a button with `text` on it is.
    pub(crate) fn win_button_w(&self, text: &str) -> f32 {
        self.win_width(text, Type::Body) + 24.0
    }

    /// A widget's icon and its name, up to `right`.
    pub(crate) fn win_header(&self, dc: &Dc, icon: &Icon, title: &str, right: f32, look: &Look) -> r::R<()> {
        if look.glass {
            // (Its name alone, where everything else begins.)
            return self.win_text(dc, title, Type::Strong, EDGE, HEADER / 2.0, 0.0, right - EDGE, look.fg).map(|_| ());
        }
        self.head_icon(dc, icon, HEADER / 2.0, look)?;
        self.win_text(dc, title, Type::Caption, TEXT, HEADER / 2.0, 0.0, right - TEXT, look.fg).map(|_| ())
    }

    /// The icon before a widget's name: its drawing starts where everything in the widget does. (By its square's
    /// middle they started 2 to 5 further in, each somewhere else.)
    pub(crate) fn head_icon(&self, dc: &Dc, icon: &Icon, cy: f32, look: &Look) -> r::R<()> {
        self.icon_from(dc, icon, EDGE, cy, look.icon.unwrap_or(look.fg))
    }

    /// A button that is only an icon: nothing around it until it is pointed at, the accent color
    /// under it while what it stands for is on.
    pub(crate) fn win_button(&self, dc: &Dc, at: Rect, icon: &Icon, hot: f32, lit: bool, look: &Look) -> r::R<()> {
        // (`AccentFillColorSecondary` pointed at: nine tenths of it.)
        let over = if look.glass { on(look.light, (255, 0.16), (0, 0.08)) } else { subtle(look.light) };
        let fill = if lit { alpha(look.accent, 1.0 - 0.1 * hot) } else { alpha(over, hot) };
        r::fill_round(dc, super::rf(at), look.button_rad(at), fill)?;
        self.icon(dc, icon, at.x + at.w / 2.0, at.y + at.h / 2.0, if lit { look.on_accent } else { look.fg })
    }

    /// A button on glass that is only a sign, each drawn as what it is (`Sign`): it lights up under the pointer, and
    /// swells while it is pressed.
    pub(crate) fn win_sign(&self, dc: &Dc, (id, part): (u32, super::Part), at: Rect, icon: &Icon, kind: Sign, look: &Look) -> r::R<()> {
        let (hot, down) = (self.widget_hot(id, part), self.widget_pressed(id, part));
        let (cx, cy, k) = (at.x + at.w / 2.0, at.y + at.h / 2.0, 1.0 + 0.07 * down);
        let lit = kind == Sign::Lit(true);
        let plate = if lit { 0.95 - 0.08 * hot } else { (if kind == Sign::Bare { 0.0 } else { 0.17 }) + 0.08 * hot + 0.12 * down };
        if plate > 0.0 {
            // (Black needs less than white to be seen.)
            let a = plate * if look.light && !lit { 0.55 } else { 1.0 } * look.fg.a;
            dc.fill(Shape::Circle(cx, cy, DISC / 2.0 * k), alpha(look.fg, a))?;
        }
        let ink = match (lit, look.light) {
            (true, _) if look.mono => look.on_accent,
            (true, true) => rgba(255, 255, 255, 1.0),
            (true, false) => rgba(0x1C, 0x1C, 0x1E, 1.0),
            _ if kind == Sign::Bare => mix(look.fg2, look.fg, hot.max(down)),
            _ => look.fg,
        };
        if k > 1.0 { super::gfx::scaled(dc, cx, cy, k, k, || self.icon_sized(dc, icon, SIGN, cx, cy, ink)) } else { self.icon_sized(dc, icon, SIGN, cx, cy, ink) }
    }

    /// What several of them that belong together are on (`first` at the left, `last` at the right).
    pub(crate) fn glass_tray(&self, dc: &Dc, first: Rect, last: Rect, much: f32, look: &Look) -> r::R<()> {
        let at = Rect::new(first.x + (first.w - DISC) / 2.0, first.y + (first.h - DISC) / 2.0, last.right() - first.x - (first.w - DISC), DISC);
        r::fill_round(dc, super::rf(at), DISC / 2.0, alpha(look.fg, if look.light { 0.085 } else { 0.15 } * much * look.fg.a))
    }

    /// What scrolls, `off` of `max` down, in `view` of a widget `h` high: cut off at its ends, or on glass going out
    /// softly under the header, and at the widget's foot while there is more.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn scrolling(&self, dc: &Dc, view: Rect, h: f32, off: f32, max: f32, look: &Look, draw: impl FnOnce() -> r::R<()>) -> r::R<()> {
        if !look.glass {
            return super::gfx::cut_off(dc, view, draw);
        }
        let all = Rect::new(view.x, view.y, view.w, (h - view.y).max(view.h));
        super::gfx::faded_by(dc, all, off.clamp(0.0, 14.0), if max - off > 0.5 { 22.0 } else { 0.0 }, draw)
    }

    /// What is behind a row pointed at, and one that is chosen (with the accent's line before it).
    pub(crate) fn win_row(&self, dc: &Dc, row: Rect, hot: f32, chosen: bool, look: &Look) -> r::R<()> {
        let k = if chosen { 1.0 } else { hot };
        let over = if look.glass { on(look.light, (255, 0.11), if look.white() { (0, 0.05) } else { (255, 0.4) }) } else { subtle(look.light) };
        r::fill_round(dc, super::rf(row), if look.glass { look.tile_rad(row) } else { look.button_rad(row) }, alpha(over, k))?;
        if chosen && !look.glass {
            r::fill_round(dc, r::rect(row.x, row.y + row.h / 2.0 - 8.0, 3.0, 16.0), 1.5, look.accent)?;
        }
        Ok(())
    }

    /// A slider along the middle of `at`. `hot`: how far it is pointed at; `held`: how far it is
    /// held.
    pub(crate) fn win_slider(&self, dc: &Dc, at: Rect, value: f32, hot: f32, held: f32, look: &Look) -> r::R<()> {
        let (cy, x) = (at.y + at.h / 2.0, thumb_x(at, value));
        // (The accent color a little fainter as it is pointed at and held.)
        let accent = alpha(look.accent, 1.0 - 0.1 * hot.max(held) - 0.1 * held);
        let track = |x0: f32, x1: f32, c: Color| if x1 - x0 > 0.5 { r::fill_round(dc, r::rect(x0, cy - 2.0, x1 - x0, 4.0), 2.0, c) } else { Ok(()) };
        // (The two meet under the thumb: neither shows through the other.)
        r::push_clip(dc, r::rect(x, cy - 2.0, at.right() - x, 4.0));
        let rest = track(at.x, at.right(), strong(look.light));
        r::pop_clip(dc);
        rest?;
        track(at.x, x, accent)?;
        let light = look.light;
        // `ControlSolidFillColorDefault`, its edge brighter at the top on dark and darker at the
        // bottom on light (`ControlElevationBorderBrush`).
        dc.fill(Shape::Circle(x, cy, THUMB / 2.0), if light { rgba(255, 255, 255, 1.0) } else { rgba(0x45, 0x45, 0x45, 1.0) })?;
        let (near, far) = (on(light, (255, 0.094), (0, 0.161)), on(light, (255, 0.071), (0, 0.059)));
        let (top, bottom) = (cy - THUMB / 2.0, cy + THUMB / 2.0);
        let edge = if light { Paint::linear(x, bottom, x, bottom - 3.0, &[(0.33, near), (1.0, far)]) } else { Paint::linear(x, top, x, top + 3.0, &[(0.33, near), (1.0, far)]) };
        dc.stroke(Shape::Circle(x, cy, THUMB / 2.0 - 0.5), edge, 1.0, None)?;
        let k = DOT_REST + (DOT_HOT - DOT_REST) * hot;
        dc.fill(Shape::Circle(x, cy, DOT / 2.0 * (k + (DOT_HELD - k) * held)), accent)
    }
}

/// WinUI's text colors, on what they are made for: its materials and cards.
pub(super) fn set_text(look: &mut Look) {
    if look.ground != Ground::Glass {
        let [a, b, c] = text_colors(look.light);
        (look.fg, look.fg2, look.fg3) = (a, b, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held it is larger and clear, let go it is white and as large as before; nothing jumps when it is let go at once.
    #[test]
    fn a_thumb_of_glass_grows_and_comes_back() {
        let held = Grip::new(true, None, true);
        assert_eq!(held.lens_after(0.0), Lens::default());
        assert_eq!(held.lens_after(1.0), Lens { grown: 1.0, clear: 1.0 });
        let most = (0..100).map(|i| held.lens_after(i as f32 / 200.0).grown).fold(0.0, f32::max);
        assert!((1.05..1.15).contains(&most), "a little further on the way: {most}");
        let gone = Grip { from: Lens { grown: 0.4, clear: 0.7 }, held: false, ..held };
        assert_eq!(gone.lens_after(0.0), Lens { grown: 0.4, clear: 0.7 });
        assert_eq!(gone.lens_after(1.0), Lens::default());
        // (Without motion it is there at once.)
        assert_eq!(Grip::new(true, None, false).lens(), Lens { grown: 1.0, clear: 1.0 });
    }

    /// The line of a slider goes along a little when it is pulled past an end, and never far.
    #[test]
    fn a_line_is_pulled_only_past_its_ends() {
        let at = Rect::new(35.0, 40.0, 200.0, 24.0);
        assert_eq!((pull(at, 35.0), pull(at, 120.0), pull(at, 235.0)), (0.0, 0.0, 0.0));
        assert_eq!(pulled_line(at, 0.0), (35.0, 235.0));
        let (some, far) = (pull(at, 245.0), pull(at, 2000.0));
        assert!(some > 0.5 && some < far && far <= PULL && pull(at, -2000.0) >= -PULL);
        let (from, to) = pulled_line(at, far);
        assert!(from > 35.0 && to - 235.0 > from - 35.0);
        assert_eq!((line_value(at, 35.0), line_value(at, 135.0), line_value(at, 400.0)), (0.0, 0.5, 1.0));
    }

    /// The buttons of a header on glass are as far from the right as from the top.
    #[test]
    fn header_buttons_on_glass_are_in_the_corner_evenly() {
        let rc = Rect::new(0.0, 0.0, 344.0, 164.0);
        let b = head_button_on(rc, 0, true);
        let disc = b.inflate((DISC - BUTTON) / 2.0);
        assert_eq!((disc.y, rc.w - disc.right()), (9.0, 9.0));
        assert_eq!(head_button_on(rc, 1, true).right(), b.x);
        assert_eq!(head_button_on(rc, 0, false), head_button(rc, 0));
    }

    #[test]
    fn a_slider_ends_with_its_thumb_inside_its_track() {
        let at = Rect::new(48.0, 100.0, 240.0, 32.0);
        assert_eq!((thumb_x(at, 0.0), thumb_x(at, 1.0)), (57.0, 279.0));
        for v in [0.0, 0.01, 0.37, 0.5, 1.0] {
            assert!((slider_value(at, thumb_x(at, v)) - v).abs() < 1e-4);
        }
        assert_eq!((slider_value(at, 0.0), slider_value(at, 999.0)), (0.0, 1.0));
    }

    #[test]
    fn rows_fill_a_widget_of_each_height() {
        let h = |h: f32| row_h(Rect::new(0.0, 0.0, 344.0, h));
        assert_eq!((h(164.0) * 4.0, h(224.0) * 5.0, h(344.0) * 9.0), (104.0, 164.0, 284.0));
    }

    #[test]
    fn what_comes_fast_ends_where_it_goes() {
    }
}
