//! A box's title in the style "Glass" (measured on pictures of real windows): a channel from side to side, 28 high. The tabs in it are as wide as each other, their names in
//! the middle, thin lines between those that are closed. The open one is a lighter pill, 2 inside the channel, with a
//! bright edge. The buttons beside it are on circles of their own, as high as the channel and 4 apart.

use crate::app::{ease_out, App, Hit, TAB_ANIM_S};
use crate::pace::{LARGE, NORMAL, QUICK};
use crate::widgets::gfx::rf;
use deskboxes_core::model::BoxModel;
use deskboxes_core::{Pt, Rect};
use deskboxes_render::{self as r, rgba, Color, Dc, Paint, Shape};
use std::time::{Duration, Instant};

/// How long the pill glides from one tab to another.
pub const GLIDE_S: f32 = LARGE;
/// The room between the channel and the pill in it.
pub const INSET: f32 = 2.0;
/// The room between the channel and the buttons, and between those.
pub const GAP: f32 = 4.0;
/// What stays free of a title that is full of tabs: there the box is taken hold of.
pub const GRAB: f32 = 22.0;
/// The room around a tab's name, both sides together.
pub const PAD: f32 = 24.0;
/// The least of it that keeps tabs as wide as each other.
pub const SNUG: f32 = 12.0;

fn smooth(from: f32, to: f32, t: f32) -> f32 {
    let k = ((t - from) / (to - from)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// The pill at `t` (0 to 1) of its way from `a` to `b`: it starts and arrives softly.
fn on_its_way(a: Rect, b: Rect, t: f32) -> Rect {
    let e = smooth(0.0, 1.0, t.clamp(0.0, 1.0).powf(0.72));
    Rect::new(a.x + (b.x - a.x) * e, b.y, a.w + (b.w - a.w) * e, b.h)
}

/// Something of glass that is pressed: a button of a box's title, a tab.
#[derive(Clone, Copy, PartialEq)]
pub struct Press {
    pub id: u32,
    pub what: Pressed,
    since: Instant,
    until: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pressed {
    /// As in `App::hdr_btn`.
    Title(u8),
    /// As in `App::title_btn_hover`.
    Right(u8),
    Tab,
}

/// How far something of glass is lifted that is pressed since `since`, and was let go at `until`.
pub fn lifted(since: Instant, until: Option<Instant>) -> f32 {
    let up = ease_out(since.elapsed().as_secs_f32() / NORMAL);
    let down = until.map_or(0.0, |t| {
        let from = t.max(since + Duration::from_secs_f32(QUICK));
        smooth(0.0, 1.0, Instant::now().saturating_duration_since(from).as_secs_f32() / LARGE)
    });
    up * (1.0 - down)
}

impl Press {
    /// How far it is lifted. (A quick click shows all of it, too.)
    fn much(&self) -> f32 {
        lifted(self.since, self.until)
    }

    fn over(&self) -> bool {
        self.until.is_some_and(|t| t.elapsed().as_secs_f32() > LARGE + QUICK)
    }
}

impl App {
    /// The mouse button goes down at `p`: what of glass is under it swells and lights up until it is let go.
    pub fn glass_down(&mut self, p: Pt) {
        let title = self.hdr_btn.map(|(id, k, _)| (id, Pressed::Title(k)));
        let at = title.or_else(|| self.title_btn_at(p).map(|(id, k)| (id, Pressed::Right(k))));
        let at = at.or_else(|| match self.hit_test(p) {
            Hit::Header { id, tab: Some(_), add: false } => Some((id, Pressed::Tab)),
            _ => None,
        });
        let glass = at.filter(|(id, _)| crate::pages::windows_animates() && self.box_by_id(*id).is_some_and(|b| self.glass_title(b)));
        self.pressed = glass.map(|(id, what)| Press { id, what, since: Instant::now(), until: None });
    }

    /// It is let go. (Also when the pointer moves with no button down: let go where nobody told.)
    pub fn glass_up(&mut self) {
        if let Some(p) = self.pressed.as_mut().filter(|p| p.until.is_none()) {
            p.until = Some(Instant::now());
        }
    }

    pub fn glass_held(&self) -> bool {
        self.pressed.is_some_and(|p| p.until.is_none())
    }

    /// Before a frame: what was pressed and is as it was.
    pub fn glass_settle(&mut self) {
        self.pressed = self.pressed.filter(|p| !p.over());
    }

    pub fn glass_moving(&self) -> bool {
        self.pressed.is_some_and(|p| p.until.is_some() || p.since.elapsed().as_secs_f32() < NORMAL)
    }

    pub fn glass_pressed(&self, id: u32, what: Pressed) -> f32 {
        self.pressed.filter(|p| p.id == id && p.what == what).map_or(0.0, |p| p.much())
    }

    /// Whether the title of `b` is in the style "Glass".
    pub fn glass_title(&self, b: &BoxModel) -> bool {
        self.tab_style_of(b) == "glass"
    }

    /// A button of it, on a circle of glass that lights up under the pointer, and grows and glows while it is pressed.
    pub fn glass_button(&self, dc: &Dc, at: Rect, light: bool, (hover, pressed): (f32, f32), glyph: &str, c: Color) -> r::R<()> {
        let at = at.inflate(1.5 * pressed);
        raised(dc, at, light, c.a)?;
        self.glass_sign(dc, at, light, (hover, pressed), glyph, c)
    }

    /// Two that belong together are on one capsule, a line between them.
    pub fn glass_pair(&self, dc: &Dc, [a, b]: [Rect; 2], light: bool, much: f32) -> r::R<()> {
        raised(dc, Rect::new(a.x, a.y, b.right() - a.x, a.h), light, much)?;
        let x = (((a.right() + b.x) / 2.0 - 0.5) * self.scale).round() / self.scale;
        r::fill_rect(dc, rf(Rect::new(x, a.y + 7.0, 1.0, a.h - 14.0)), line(light, much))
    }

    /// The sign of a button, and the light on it.
    pub fn glass_sign(&self, dc: &Dc, at: Rect, light: bool, (hover, pressed): (f32, f32), glyph: &str, c: Color) -> r::R<()> {
        let a = (0.09 * hover + 0.10 * pressed) * c.a;
        if a > 0.0 {
            r::fill_round(dc, rf(at), at.h / 2.0, if light { rgba(0, 0, 0, 0.7 * a) } else { rgba(255, 255, 255, a) })?;
        }
        let k = 1.0 + 0.14 * pressed;
        if k == 1.0 {
            return self.title_glyph(dc, glyph, at, c);
        }
        crate::widgets::gfx::scaled(dc, at.x + at.w / 2.0, at.y + at.h / 2.0, k, k, || self.title_glyph(dc, glyph, at, c))
    }

    pub fn glass_tabs(&self, b: &BoxModel) -> bool {
        b.tabs.len() > 1 && self.glass_title(b)
    }

    /// How long the change of a tab that is going on takes.
    pub fn tab_anim_len(&self) -> f32 {
        let glass = self.tab_anim.and_then(|(id, _)| self.box_by_id(id)).is_some_and(|b| self.glass_tabs(b));
        if glass { GLIDE_S } else { TAB_ANIM_S }
    }

    /// Where the pill of `b` is among its `tabs`.
    pub fn glass_pill(&self, b: &BoxModel, tabs: &[Rect]) -> Option<Rect> {
        let to = *tabs.get(b.active_tab)?;
        let way = self.tab_anim.filter(|(id, _)| *id == b.id).and_then(|(_, t0)| Some((*tabs.get(self.tab_from)?, t0.elapsed().as_secs_f32() / GLIDE_S)));
        Some(way.map_or(to, |(from, t)| on_its_way(from, to, t)))
    }

    /// The channel the tabs of `b` are in.
    pub fn glass_channel(&self, dc: &Dc, b: &BoxModel, light: bool, much: f32) -> r::R<()> {
        let mut at = self.tabs_strip(b);
        // (A name being typed takes more room than its tab.)
        if let Some((field, ..)) = self.box_edit.as_ref().filter(|e| e.id == b.id).and_then(|_| self.box_edit_layout()) {
            at.w = at.w.max(field.right() - at.x);
        }
        let at = at.inflate(INSET);
        // (On dark glass lighter than that, with a faint edge: it has to be seen that it is as high as the buttons.)
        r::fill_round(dc, rf(at), at.h / 2.0, if light { rgba(0, 0, 0, 0.105 * much) } else { rgba(255, 255, 255, 0.09 * much) })?;
        if light {
            return Ok(());
        }
        let edge = Paint::linear(at.x, at.y, at.x, at.bottom(), &[(0.0, rgba(255, 255, 255, 0.17 * much)), (0.5, rgba(255, 255, 255, 0.07 * much)), (1.0, rgba(255, 255, 255, 0.15 * much))]);
        dc.stroke(Shape::Round(rf(at.inflate(-0.5)), at.h / 2.0 - 0.5), edge, 1.0, None)
    }

    /// The pill of the open tab, in the color of the tab if it has one.
    pub fn glass_rest(&self, dc: &Dc, at: Rect, light: bool, own: Option<Color>, much: f32) -> r::R<()> {
        raised(dc, at, light, much)?;
        own.map_or(Ok(()), |c| r::fill_round(dc, rf(at), at.h / 2.0, Color { a: c.a * much, ..c }))
    }
}

/// The thin line between two closed tabs, and between two buttons on one capsule.
pub fn line(light: bool, much: f32) -> Color {
    if light { rgba(0, 0, 0, 0.12 * much) } else { rgba(255, 255, 255, 0.13 * much) }
}

/// What lies on the glass of a title, the pill and the buttons: lighter than it, with a thin bright edge. The light
/// comes from the top left and goes out at the bottom right: there the edge is brightest.
fn raised(dc: &Dc, at: Rect, light: bool, much: f32) -> r::R<()> {
    let (rad, white) = (at.h.min(at.w) / 2.0, |a: f32| rgba(255, 255, 255, a * much));
    let (body, near, side, far) = if light { (0.70, 1.0, 0.35, 0.9) } else { (0.15, 0.46, 0.09, 0.36) };
    if light {
        // (On white only its shadow tells it from what is around it.)
        r::fill_round(dc, rf(at.inflate(0.5).offset(0.0, 0.5)), rad + 0.5, rgba(0, 0, 0, 0.05 * much))?;
    }
    r::fill_round(dc, rf(at), rad, white(body))?;
    // (Along the diagonal of the round ends, whatever is between them: the long sides are as bright as those ends.)
    let (mx, my, half) = (at.x + at.w / 2.0, at.y + at.h / 2.0, at.h * 0.36);
    let edge = Paint::linear(mx - half, my - half, mx + half, my + half, &[(0.0, white(near)), (0.42, white(side)), (0.58, white(side)), (1.0, white(far))]);
    dc.stroke(Shape::Round(rf(at.inflate(-0.5)), rad - 0.5), edge, 1.0, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_glides_from_tab_to_tab() {
        let (a, b) = (Rect::new(10.0, 6.0, 60.0, 24.0), Rect::new(150.0, 6.0, 80.0, 24.0));
        assert_eq!((on_its_way(a, b, 0.0), on_its_way(a, b, 1.0)), (a, b));
        // Always on, never beyond either, never in a jump.
        let mut was = a;
        for i in 1..=100 {
            let at = on_its_way(a, b, i as f32 / 100.0);
            assert!(at.x >= was.x && at.x - was.x < 6.0 && at.right() <= b.right() + 0.01, "{i}: {was:?} {at:?}");
            was = at;
        }
    }
}
