//! The mark behind icons pointed at and selected (Settings › Look › Selection): its colors on
//! the desktop and in each box, its fades, the selection rectangle and the drop target.
//! Classic draws what Explorer does: square, gray, no fade.

use crate::app::{accent, App};
use crate::draw::{rf, Theme};
use deskboxes_core::select::{Ramp, SelectSettings, BASE_HOVER, BASE_STRENGTH};
use deskboxes_core::*;
use deskboxes_render::{self as r, rgba, Color};
use std::time::Instant;
use deskboxes_render::Dc;

/// How much the icon pointed at grows ("grow").
const GROW: f32 = 0.07;

/// How much of a shade is behind a selected icon in a box, of the one there is on the wallpaper.
const IN_BOX: f32 = 0.43;
/// The line around it on the wallpaper.
const EDGE: f32 = 0.24;

/// How far an icon is pointed at and selected, fading.
struct Level {
    hover: Ramp,
    sel: Ramp,
    /// The screen it is on (a fade there does not redraw the other screens).
    screen: usize,
}

/// The icons pointed at, selected, or fading back from that.
pub struct Highlights {
    map: deskboxes_core::fast::FastMap<ItemKey, Level>,
    /// Sampled once per frame in `update_highlights`.
    frame_now: Instant,
}

impl Default for Highlights {
    fn default() -> Self {
        Self { map: Default::default(), frame_now: Instant::now() }
    }
}

/// The mark's colors on the desktop or in one box.
#[derive(Clone, Copy)]
pub struct Mark {
    pub sel: Color,
    pub sel_line: Color,
    pub hover: Color,
    pub hover_line: Color,
    /// Added to a selected icon's mark while pointing at it.
    pub bright: f32,
    /// The mark is gray (white on dark, black on light).
    pub gray: bool,
    /// Else its color, all of it.
    pub pick: Option<Color>,
}

/// `color` at strength `a`.
fn at(c: Color, a: f32) -> Color {
    Color { a: a.clamp(0.0, 1.0), ..c }
}

/// `c`, darker where white letters on it would be hard to read.
fn under_white(c: Color) -> Color {
    let mut k = 1.0f32;
    while k > 0.2 && 1.05 / (crate::appearance::luminance(Color { r: c.r * k, g: c.g * k, b: c.b * k, a: 1.0 }) + 0.05) < 4.5 {
        k -= 0.01;
    }
    Color { r: c.r * k, g: c.g * k, b: c.b * k, a: 1.0 }
}

/// The gray at the theme's own strength, scaled.
fn gray(c: Color, k: f32) -> Color {
    at(c, c.a * k)
}

/// The mark's colors: `pick` and `hover_pick` None = the theme's grays.
pub fn mark_colors(s: &SelectSettings, grays: [Color; 3], pick: Option<Color>, hover_pick: Option<Color>) -> Mark {
    let [sel_fill, sel_border, hover_fill] = grays;
    let sel = match pick {
        None => gray(sel_fill, s.strength / BASE_STRENGTH),
        Some(c) => at(c, s.strength),
    };
    let hover = match hover_pick {
        None => gray(hover_fill, s.hover / BASE_HOVER),
        Some(c) => at(c, s.hover),
    };
    let sel_line = pick.map_or(sel_border, |c| at(c, 0.9));
    let hover_line = hover_pick.map_or(gray(sel_border, 0.6), |c| at(c, 0.55));
    Mark {
        sel,
        sel_line,
        hover,
        hover_line,
        bright: if s.brighten { pick.map_or(sel_fill.a * 0.3, |_| 0.08) } else { 0.0 },
        gray: pick.is_none(),
        pick,
    }
}

/// The two marks mixed: `h` pointed at, `s` selected (0..1 each). At the ends, one of them.
pub fn mix_mark(hover: Color, sel: Color, bright: f32, h: f32, s: f32) -> Color {
    let (ah, as_) = (hover.a * h * (1.0 - s), (sel.a + bright * h) * s);
    let a = ah + as_;
    if a <= 0.0 {
        return Color { a: 0.0, ..sel };
    }
    let m = |x: f32, y: f32| (x * ah + y * as_) / a;
    Color { r: m(hover.r, sel.r), g: m(hover.g, sel.g), b: m(hover.b, sel.b), a: a.min(1.0) }
}

impl App {
    /// A picked color ("" = none: gray) where `b` is (None: on the desktop).
    fn mark_pick(pick: &str, b: Option<&BoxModel>) -> Option<Color> {
        let acc = || {
            let (r, g, b) = accent();
            rgba(r, g, b, 1.0)
        };
        match pick {
            "" => None,
            "accent" => Some(acc()),
            "box" => Some(b.and_then(App::box_color).map(|c| rgba(c.r, c.g, c.b, 1.0)).unwrap_or_else(acc)),
            h => Some(crate::iconfx::hex(h).unwrap_or_else(acc)),
        }
    }

    pub fn mark_for(&self, grays: [Color; 3], b: Option<&BoxModel>) -> Mark {
        let s = &self.settings.select;
        mark_colors(s, grays, Self::mark_pick(&s.color, b), Self::mark_pick(s.hover_pick(), b))
    }

    /// The desktop is what is being used: it has the keyboard, or a menu or a drag of its own.
    pub fn desk_in_use(&self) -> bool {
        self.blend_motion.focused || self.menu.is_some() || !matches!(self.drag, crate::app::Drag::None)
    }

    /// Whether the label behind the name of `k` has its color now (else it is gray, or there is none).
    pub fn label_lit(&self, k: &ItemKey) -> bool {
        self.settings.select.apart() && self.sel.is_selected(k) && self.desk_in_use()
    }

    /// The label behind a selected name, and its letters.
    pub fn name_label(&self, k: &ItemKey, th: &Theme) -> (Color, Color) {
        match th.mark.pick.filter(|_| self.label_lit(k)) {
            Some(c) => (under_white(c), rgba(255, 255, 255, 1.0)),
            None => (rgba(220, 220, 220, 1.0), rgba(80, 80, 80, 1.0)),
        }
    }

    /// The shade behind an icon marked apart from its name.
    pub fn icon_shade(icon: Rect) -> Rect {
        icon.inflate((icon.w.max(icon.h) / 16.0).clamp(2.0, 4.0))
    }

    /// An icon marked apart from its name, pointed at by `h` and selected by `s`: a shade behind it with a thin line
    /// around, and the lines of its name on a label (`lines`: none, there is no name to see).
    #[allow(clippy::too_many_arguments)]
    pub fn paint_mark_apart(&self, dc: &Dc, k: &ItemKey, icon: Rect, lines: &[Rect], label: Color, th: &Theme, on_wall: bool, (h, s): (f32, f32)) -> r::R<()> {
        let (m, st) = (&th.mark, &self.settings.select);
        let shade = Self::icon_shade(icon);
        // (Darker on the wallpaper. In a box as its letters are, and fainter.)
        let (fill, line) = if on_wall {
            (rgba(0, 0, 0, st.strength), rgba(255, 255, 255, EDGE))
        } else {
            let c = Color { a: 1.0, ..th.text };
            (at(c, st.strength * IN_BOX), at(c, EDGE * IN_BOX))
        };
        let rad = self.mark_radius(shade);
        let c = mix_mark(m.hover, fill, m.bright, h, s);
        if c.a > 0.002 {
            r::fill_round(dc, rf(shade), rad, c)?;
        }
        if st.outline != "none" {
            let hl = if st.outline == "always" { m.hover_line } else { Color { a: 0.0, ..m.hover_line } };
            let (c, w) = (mix_mark(hl, line, 0.0, h, s), st.outline_w);
            if c.a > 0.002 {
                r::stroke_round(dc, rf(shade.inflate(w / 2.0)), rad + w / 2.0, c, w)?;
            }
        }
        if self.sel.focus.as_ref() == Some(k) && !self.sel.is_selected(k) {
            r::stroke_round(dc, rf(shade.inflate(0.5)), rad + 0.5, m.sel_line, 1.0)?;
        }
        if s > 0.0 && !lines.is_empty() {
            let shape = crate::widgets::gfx::stepped(&self.gpu.factory, lines, st.radius.min(8.0))?;
            crate::widgets::gfx::fill_c(dc, &shape, at(label, s))?;
        }
        Ok(())
    }

    /// Start the fades of icons pointed at, selected, or no longer (before a frame, with the
    /// screen in use current).
    pub fn update_highlights(&mut self, now: Instant) {
        if !self.settings.select.animates() {
            self.highlights.map.clear();
            return;
        }
        self.highlights.frame_now = now;
        let (hover, sel) = (self.hover.as_ref(), &self.sel);
        let cur = self.cur;
        let map = &mut self.highlights.map;
        let mut changed = false;
        for (k, l) in map.iter_mut() {
            let (h, s) = (level(hover == Some(k)), level(sel.is_selected(k)));
            if h > 0.0 || s > 0.0 {
                l.screen = cur;
            }
            changed |= h != l.hover.target() || s != l.sel.target();
            l.hover.go(h, now);
            l.sel.go(s, now);
        }
        map.retain(|_, l| l.hover.target() > 0.0 || l.sel.target() > 0.0 || l.hover.running(now) || l.sel.running(now));
        for k in sel.set.iter().chain(hover) {
            if !map.contains_key(k) {
                let mut l = Level { hover: Ramp::at(0.0, now), sel: Ramp::at(0.0, now), screen: cur };
                l.hover.go(level(hover == Some(k)), now);
                l.sel.go(level(sel.is_selected(k)), now);
                map.insert(k.clone(), l);
                changed = true;
            }
        }
        // Windows' animations off: there at once. (Asked only when something starts.)
        if changed && !crate::pages::windows_animates() {
            for l in map.values_mut() {
                l.hover = Ramp::at(l.hover.target(), now);
                l.sel = Ramp::at(l.sel.target(), now);
            }
        }
    }

    /// A mark on the screen being drawn is fading.
    pub fn highlight_animating(&self) -> bool {
        let now = self.highlights.frame_now;
        self.highlights.map.values().any(|l| l.screen == self.cur && (l.hover.running(now) || l.sel.running(now)))
    }

    /// How far an icon is pointed at and selected (0..1 each).
    pub fn highlight_of(&self, k: &ItemKey) -> (f32, f32) {
        if !self.settings.select.animates() {
            return (level(self.hover.as_ref() == Some(k)), level(self.sel.is_selected(k)));
        }
        let now = self.highlights.frame_now;
        self.highlights.map.get(k).map_or((0.0, 0.0), |l| (l.hover.value(now), l.sel.value(now)))
    }

    /// How big the icon is drawn, pointed at by `h`.
    pub fn highlight_grow(&self, h: f32) -> f32 {
        if self.settings.select.anim == "grow" {
            1.0 + GROW * h
        } else {
            1.0
        }
    }

    /// A mark's corner radius on something `rect` big.
    fn mark_radius(&self, rect: Rect) -> f32 {
        self.settings.select.radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0)
    }

    fn mark_fill(&self, dc: &Dc, rect: Rect, c: Color) -> r::R<()> {
        if c.a <= 0.002 {
            return Ok(());
        }
        match self.mark_radius(rect) {
            rad if rad > 0.0 => r::fill_round(dc, rf(rect), rad, c),
            _ => r::fill_rect(dc, rf(rect), c),
        }
    }

    fn mark_line(&self, dc: &Dc, rect: Rect, c: Color, w: f32) -> r::R<()> {
        if c.a <= 0.002 {
            return Ok(());
        }
        r::stroke_round(dc, rf(rect.inflate(-w / 2.0)), (self.mark_radius(rect) - w / 2.0).max(0.0), c, w)
    }

    /// The mark behind an icon pointed at by `h` and selected by `s`, and the keyboard focus.
    pub fn paint_mark(&self, dc: &Dc, k: &ItemKey, hit: Rect, th: &Theme, (h, s): (f32, f32)) -> r::R<()> {
        let (m, st) = (&th.mark, &self.settings.select);
        if h > 0.0 || s > 0.0 {
            self.mark_fill(dc, hit, mix_mark(m.hover, m.sel, m.bright, h, s))?;
            if st.outline != "none" {
                let hl = if st.outline == "always" { m.hover_line } else { Color { a: 0.0, ..m.hover_line } };
                self.mark_line(dc, hit, mix_mark(hl, m.sel_line, 0.0, h, s), st.outline_w)?;
            }
        }
        if self.sel.focus.as_ref() == Some(k) && !self.sel.is_selected(k) {
            self.mark_line(dc, hit, m.sel_line, 1.0)?;
        }
        Ok(())
    }

    /// The icon a drag would land on.
    pub fn paint_drop_mark(&self, dc: &Dc, hit: Rect, th: &Theme) -> r::R<()> {
        if !self.settings.select.drop {
            let (ar, ag, ab) = accent();
            r::fill_rect(dc, rf(hit), rgba(ar, ag, ab, 0.35))?;
            return r::stroke_round(dc, rf(hit.inflate(-0.5)), 0.0, rgba(ar, ag, ab, 0.9), 1.0);
        }
        let m = &th.mark;
        self.mark_fill(dc, hit, at(m.sel, m.sel.a.max(if m.gray { 0.22 } else { 0.35 })))?;
        self.mark_line(dc, hit, at(m.sel_line, if m.gray { 0.6 } else { 0.9 }), 1.0)
    }

    /// The selection rectangle, begun in `b` (None: on the desktop).
    pub fn paint_band_mark(&self, dc: &Dc, band: Rect, th: &Theme, b: Option<&BoxModel>) -> r::R<()> {
        let s = &self.settings.band;
        let pick = if s.color == "same" { &self.settings.select.color } else { &s.color };
        let (c, gray) = match Self::mark_pick(pick, b) {
            Some(c) => (c, false),
            None => (th.text, true),
        };
        // (Corners of a rectangle just begun stay in proportion.)
        let rad = s.radius.min(band.w / 2.0).min(band.h / 2.0).max(0.0);
        // (White or black reads stronger than a color.)
        r::fill_round(dc, rf(band), rad, at(c, if gray { s.strength * 0.5 } else { s.strength }))?;
        if !s.line {
            return Ok(());
        }
        if gray {
            // On any wallpaper: a hairline of the other shade around it.
            let other = 1.0 - c.r;
            r::stroke_round(dc, rf(band.inflate(1.0)), rad + 1.0, Color { r: other, g: other, b: other, a: 0.16 }, 1.0)?;
        }
        r::stroke_round(dc, rf(band), rad, at(c, if gray { 0.6 } else { 0.85 }), 1.0)
    }
}

fn level(on: bool) -> f32 {
    if on {
        1.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deskboxes_core::select::SELECT_PRESETS;

    const GRAYS: [Color; 3] = [Color { r: 1.0, g: 1.0, b: 1.0, a: 0.25 }, Color { r: 1.0, g: 1.0, b: 1.0, a: 0.38 }, Color { r: 1.0, g: 1.0, b: 1.0, a: 0.125 }];

    #[test]
    fn classic_is_the_themes_own_grays() {
        let s = SelectSettings::from(&SELECT_PRESETS[0]);
        let m = mark_colors(&s, GRAYS, None, None);
        assert_eq!((m.sel.a, m.sel_line.a, m.hover.a, m.bright), (0.25, 0.38, 0.125, 0.0));
        assert_eq!(mix_mark(m.hover, m.sel, m.bright, 1.0, 0.0), m.hover);
        assert_eq!(mix_mark(m.hover, m.sel, m.bright, 1.0, 1.0), m.sel);
        assert_eq!(mix_mark(m.hover, m.sel, m.bright, 0.0, 0.0).a, 0.0);
    }

    #[test]
    fn a_color_takes_the_strengths_and_brightens() {
        let s = SelectSettings::from(&SELECT_PRESETS[2]);
        let red = Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
        let m = mark_colors(&s, GRAYS, Some(red), Some(red));
        assert!((m.sel.a - 0.55).abs() < 1e-6 && (m.hover.a - 0.28).abs() < 1e-6);
        assert!(mix_mark(m.hover, m.sel, m.bright, 1.0, 1.0).a > m.sel.a);
        let half = mix_mark(m.hover, m.sel, m.bright, 0.0, 0.5);
        assert!((half.a - 0.275).abs() < 1e-6 && half.r == 1.0 && half.g == 0.0);
    }
}
