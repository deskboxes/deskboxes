//! A box's tabs in the style "Glass": names side by side, the open one on a soft, lighter capsule and white, the others
//! gray. (As the switch between Light, Dark and Auto on an iPhone, measured on a recording of iOS 27: no track under
//! them, no lines between them.) The capsule glides to the tab that is opened.

use crate::app::{ease_out, App, Hit, TAB_ANIM_S};
use crate::pace::{LARGE, NORMAL, QUICK};
use crate::widgets::gfx::rf;
use deskboxes_core::model::BoxModel;
use deskboxes_core::{Pt, Rect};
use deskboxes_render::{self as r, rgba, Color, Dc};
use std::time::{Duration, Instant};

/// How long the capsule glides from one tab to another.
pub const GLIDE_S: f32 = LARGE;
/// A tab's height.
pub const TAB_H: f32 = 24.0;
fn smooth(from: f32, to: f32, t: f32) -> f32 {
    let k = ((t - from) / (to - from)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// The capsule at `t` (0 to 1) of its way from `a` to `b`: it starts and arrives softly.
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

impl Press {
    /// How far it is lifted. (A quick click shows all of it, too.)
    fn much(&self) -> f32 {
        let up = ease_out(self.since.elapsed().as_secs_f32() / NORMAL);
        let down = self.until.map_or(0.0, |t| {
            let from = t.max(self.since + Duration::from_secs_f32(QUICK));
            smooth(0.0, 1.0, Instant::now().saturating_duration_since(from).as_secs_f32() / LARGE)
        });
        up * (1.0 - down)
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

    /// A button of it: only its sign, and a round light under the pointer, that grows and glows while it is pressed.
    pub fn glass_button(&self, dc: &Dc, at: Rect, light: bool, (hover, pressed): (f32, f32), glyph: &str, c: Color) -> r::R<()> {
        let at = at.inflate(2.0 * pressed);
        let a = 0.12 * hover + 0.10 * pressed;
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

    /// Where the capsule of `b` is among its `tabs`.
    pub fn glass_pill(&self, b: &BoxModel, tabs: &[Rect]) -> Option<Rect> {
        let to = *tabs.get(b.active_tab)?;
        let way = self.tab_anim.filter(|(id, _)| *id == b.id).and_then(|(_, t0)| Some((*tabs.get(self.tab_from)?, t0.elapsed().as_secs_f32() / GLIDE_S)));
        Some(way.map_or(to, |(from, t)| on_its_way(from, to, t)))
    }

    /// The capsule itself, in the color of the tab if it has one.
    pub fn glass_rest(&self, dc: &Dc, at: Rect, light: bool, own: Option<Color>, much: f32) -> r::R<()> {
        let rad = at.h / 2.0;
        r::fill_round(dc, rf(at), rad, if light { rgba(0, 0, 0, 0.085 * much) } else { rgba(255, 255, 255, 0.17 * much) })?;
        own.map_or(Ok(()), |c| r::fill_round(dc, rf(at), rad, Color { a: c.a * much, ..c }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_capsule_glides_from_tab_to_tab() {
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
