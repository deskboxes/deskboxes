//! Windows' look for widgets, drawn by us: the sizes, colors and states of WinUI's controls
//! (Microsoft, MIT license: `microsoft-ui-xaml`, its theme resources) and the layout of Microsoft's
//! guide for Windows widgets. No WinUI is loaded for them.
//!
//! A widget is a header 48 high (its icon and its name, small and plain), then what it shows, 16 in
//! from its edges. All text begins at `TEXT`. The accent color is for what is on, never for words.

use super::{
    gfx::{alpha, Face},
    icons::Icon,
    Ground, Look,
};
use crate::app::App;
use deskboxes_core::Rect;
use deskboxes_render::{self as r, rgba, Color, Dc, Paint, Shape};

/// The height of a widget's header.
pub const HEADER: f32 = 48.0;
/// The room at its other edges.
pub const EDGE: f32 = 16.0;
/// Where the text of the header and of every row begins: after an icon, 20 wide, in the middle of
/// `ICON`.
pub const TEXT: f32 = 44.0;
/// The middle of the icons before it.
pub const ICON: f32 = 24.0;
/// A button that is only an icon.
pub const BUTTON: f32 = 32.0;

/// The text sizes of Windows (its type ramp) that are in use.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Type {
    /// 12 regular: the header, and what is said about something.
    Caption,
    /// 14 regular: nearly everything.
    Body,
}

impl Type {
    fn font(self) -> (Face, f32, i32) {
        match self {
            Type::Caption => (Face::Small, 12.0, 400),
            Type::Body => (Face::Text, 14.0, 400),
        }
    }
}

/// How WinUI's controls come to where they go: `ControlFastOutSlowInKeySpline`, cubic-bezier(0, 0, 0, 1).
pub fn fast_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (3.0 * t.powf(2.0 / 3.0) - 2.0 * t).clamp(0.0, 1.0)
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

/// `ControlStrongFillColorDefault`: a slider's track.
fn strong(light: bool) -> Color {
    on(light, (255, 0.545), (0, 0.447))
}

/// `SubtleFillColorSecondary`: a row or an icon button pointed at.
fn subtle(light: bool) -> Color {
    on(light, (255, 0.059), (0, 0.035))
}

/// A slider's round thumb, and the dot in it as it is: at rest, pointed at, held (`SliderInnerThumb`).
const THUMB: f32 = 18.0;
const DOT: f32 = 12.0;
const DOT_REST: f32 = 0.86;
const DOT_HOT: f32 = 1.167;
const DOT_HELD: f32 = 0.71;

/// Where on a slider's track `at` (its middle line, all the way) the thumb's middle is.
fn thumb_x(at: Rect, value: f32) -> f32 {
    at.x + THUMB / 2.0 + (at.w - THUMB) * value.clamp(0.0, 1.0)
}

/// The value (0 to 1) with the thumb's middle at `x`.
pub fn slider_value(at: Rect, x: f32) -> f32 {
    ((x - at.x - THUMB / 2.0) / (at.w - THUMB).max(1.0)).clamp(0.0, 1.0)
}

impl App {
    /// `s` in one of Windows' sizes, in the middle of the line `cy`: from `x` on (`align` 0), or up
    /// to it (1). Its width.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn win_text(&self, dc: &Dc, s: &str, t: Type, x: f32, cy: f32, align: f32, max_w: f32, c: Color) -> r::R<f32> {
        let (face, size, weight) = t.font();
        self.text(dc, s, face, size, weight, x, cy + size * 0.35, align, max_w, c)
    }

    pub(super) fn win_width(&self, s: &str, t: Type) -> f32 {
        let (face, size, weight) = t.font();
        self.text_width(s, face, size, weight)
    }

    /// `s` small, over up to `most` lines `width` wide, all of them in the middle of `cy`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn win_lines(&self, dc: &Dc, s: &str, x: f32, cy: f32, width: f32, most: usize, c: Color) -> r::R<()> {
        let mut lines: Vec<String> = vec![];
        for word in s.split_whitespace() {
            match lines.last_mut() {
                Some(l) if self.win_width(&format!("{l} {word}"), Type::Caption) <= width => {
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
        let top = cy - (lines.len() as f32 - 1.0) * 8.0;
        for (i, l) in lines.iter().enumerate() {
            self.win_text(dc, l, Type::Caption, x, top + i as f32 * 16.0, 0.0, width, c)?;
        }
        Ok(())
    }

    /// A widget's icon and its name, up to `right`.
    pub(super) fn win_header(&self, dc: &Dc, icon: &Icon, title: &str, right: f32, look: &Look) -> r::R<()> {
        self.icon(dc, icon, ICON, HEADER / 2.0, look.fg)?;
        self.win_text(dc, title, Type::Caption, TEXT, HEADER / 2.0, 0.0, right - TEXT, look.fg).map(|_| ())
    }

    /// A button that is only an icon: nothing around it until it is pointed at, the accent color
    /// under it while what it stands for is on.
    pub(super) fn win_button(&self, dc: &Dc, at: Rect, icon: &Icon, hot: f32, lit: bool, look: &Look) -> r::R<()> {
        // (`AccentFillColorSecondary` pointed at: nine tenths of it.)
        let fill = if lit { alpha(look.accent, 1.0 - 0.1 * hot) } else { alpha(subtle(look.light), hot) };
        r::fill_round(dc, super::rf(at), 4.0, fill)?;
        self.icon(dc, icon, at.x + at.w / 2.0, at.y + at.h / 2.0, if lit { look.on_accent } else { look.fg })
    }

    /// What is behind a row pointed at, and one that is chosen (with the accent's line before it).
    pub(super) fn win_row(&self, dc: &Dc, row: Rect, hot: f32, chosen: bool, look: &Look) -> r::R<()> {
        let k = if chosen { 1.0 } else { hot };
        r::fill_round(dc, super::rf(row), 4.0, alpha(subtle(look.light), k))?;
        if chosen {
            r::fill_round(dc, r::rect(row.x, row.y + row.h / 2.0 - 8.0, 3.0, 16.0), 1.5, look.accent)?;
        }
        Ok(())
    }

    /// A slider along the middle of `at`. `hot`: how far it is pointed at; `held`: how far it is
    /// held.
    pub(super) fn win_slider(&self, dc: &Dc, at: Rect, value: f32, hot: f32, held: f32, look: &Look) -> r::R<()> {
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
    fn what_comes_fast_ends_where_it_goes() {
        assert_eq!((fast_out(0.0), fast_out(1.0), fast_out(3.0)), (0.0, 1.0, 1.0));
        assert!(fast_out(0.2) > 0.6 && (1..100).all(|i| fast_out(i as f32 / 100.0) >= fast_out((i - 1) as f32 / 100.0)));
    }
}
