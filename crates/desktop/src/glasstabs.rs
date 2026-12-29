//! A box's tabs in the style "Glass": a track with the open one as a pill in it. When another is opened the pill
//! lifts off as a lens, goes there over the names between, and lands as a pill again, as the tab bar of an iPhone
//! (measured frame by frame on a recording of iOS 27: narrower and higher while it is fast, wider as it arrives).

use crate::app::{ease_out, App, Hit, TAB_ANIM_S};
use crate::pace::{LARGE, NORMAL, QUICK};
use crate::widgets::gfx::rf;
use deskboxes_core::model::BoxModel;
use deskboxes_core::{Pt, Rect};
use deskboxes_render::{self as r, rgba, Color, Dc};
use std::time::{Duration, Instant};

/// The way of the lens from one tab to another.
pub const LENS_S: f32 = crate::pace::SCREEN;
/// The room between the track and the pill in it.
pub const TRACK: f32 = 2.0;
/// A tab's height.
pub const TAB_H: f32 = 24.0;
/// How far the lens reaches past the pill it was.
const LIFTED: f32 = 5.0;

fn smooth(from: f32, to: f32, t: f32) -> f32 {
    let k = ((t - from) / (to - from)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// The pill at `t` (0 to 1) of its way from `a` to `b`, and how far it is a lens.
fn on_its_way(a: Rect, b: Rect, t: f32) -> (Rect, f32) {
    if t >= 1.0 {
        return (b, 0.0);
    }
    let lift = smooth(0.0, 0.14, t) * (1.0 - smooth(0.62, 1.0, t));
    // (There after two thirds of the time: the rest is for landing.)
    let e = ease_out((t / 0.66).min(1.0));
    let fast = (1.0 - e) * smooth(0.0, 0.1, t);
    let landing = (std::f32::consts::PI * ((t - 0.36) / 0.5).clamp(0.0, 1.0)).sin();
    let (cx, cy) = (a.x + a.w / 2.0 + (b.x + b.w / 2.0 - a.x - a.w / 2.0) * e, b.y + b.h / 2.0);
    let w = (a.w + (b.w - a.w) * e) * (1.0 - 0.14 * fast + 0.06 * landing);
    let h = b.h * (1.0 + 0.16 * fast - 0.05 * landing);
    (Rect::new(cx - w / 2.0, cy - h / 2.0, w, h), lift)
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

    /// Whether the title of `b` is in the style "Glass": round buttons on glass of their own.
    pub fn glass_title(&self, b: &BoxModel) -> bool {
        self.tab_style_of(b) == "glass"
    }

    /// The capsule under buttons that are beside each other (`much`: how far they are there).
    pub fn glass_group(&self, dc: &Dc, at: Rect, light: bool, much: f32) -> r::R<()> {
        r::fill_round(dc, rf(at), at.h / 2.0, if light { rgba(0, 0, 0, 0.075 * much) } else { rgba(255, 255, 255, 0.085 * much) })
    }

    /// One button on it: a round light under the pointer, that grows and glows while it is pressed.
    pub fn glass_button(&self, dc: &Dc, at: Rect, light: bool, (hover, pressed): (f32, f32), glyph: &str, c: Color) -> r::R<()> {
        let at = at.inflate(2.0 * pressed);
        let a = 0.07 * hover + 0.13 * pressed;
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
        if glass { LENS_S } else { TAB_ANIM_S }
    }

    /// Where the pill of `b` is among its `tabs`, and how far it is a lens.
    pub fn glass_pill(&self, b: &BoxModel, tabs: &[Rect]) -> Option<(Rect, f32)> {
        // (One that is held goes with the pointer.)
        let to = *tabs.get(b.active_tab)?;
        let held = self.glass_pressed(b.id, Pressed::Tab);
        let way = self.tab_anim.filter(|(id, _)| *id == b.id).and_then(|(_, t0)| Some((*tabs.get(self.tab_from)?, t0.elapsed().as_secs_f32() / LENS_S)));
        let (at, lift) = way.map_or((to, 0.0), |(from, t)| on_its_way(from, to, t));
        let lift = lift.max(held);
        Some((at.inflate(LIFTED * lift), lift))
    }

    /// The track of the tabs of `b`: a little larger and lighter while the pill in it is lifted.
    pub fn glass_track(&self, dc: &Dc, b: &BoxModel, light: bool, much: f32, lift: f32) -> r::R<()> {
        let mut strip = self.tabs_strip(b);
        // (A name being typed takes more room than its tab.)
        if let Some((field, ..)) = self.box_edit.as_ref().filter(|e| e.id == b.id).and_then(|_| self.box_edit_layout()) {
            strip.w = strip.w.max(field.right() - TRACK - strip.x);
        }
        self.glass_group(dc, strip.inflate(TRACK + 0.8 * lift), light, much * (1.0 + 0.4 * lift))
    }

    /// The pill at rest: what of it is no lens.
    pub fn glass_rest(&self, dc: &Dc, at: Rect, light: bool, own: Option<Color>, much: f32) -> r::R<()> {
        let rad = at.h / 2.0;
        r::fill_round(dc, rf(at), rad, if light { rgba(255, 255, 255, 0.72 * much) } else { rgba(255, 255, 255, 0.19 * much) })?;
        own.map_or(Ok(()), |c| r::fill_round(dc, rf(at), rad, Color { a: c.a * much, ..c }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lens_leaves_as_a_pill_and_lands_as_one() {
        let (a, b) = (Rect::new(10.0, 6.0, 60.0, 24.0), Rect::new(150.0, 6.0, 80.0, 24.0));
        let near = |x: Rect, y: Rect| (x.x - y.x).abs() + (x.y - y.y).abs() + (x.w - y.w).abs() + (x.h - y.h).abs() < 0.5;
        assert!(near(on_its_way(a, b, 0.0).0, a) && on_its_way(a, b, 0.0).1 == 0.0);
        assert!(near(on_its_way(a, b, 1.0).0, b) && on_its_way(a, b, 1.0).1 == 0.0);
        // Without a jump, never beyond the two tabs by more than it is lifted, and a lens in between.
        let mut was = a;
        for i in 1..=100 {
            let (at, lift) = on_its_way(a, b, i as f32 / 100.0);
            assert!((at.x - was.x).abs() < 14.0 && (at.h - was.h).abs() < 2.0, "{i}: {was:?} {at:?}");
            assert!(at.x > a.x - 12.0 && at.right() < b.right() + 14.0 && (0.0..=1.0).contains(&lift));
            was = at;
        }
        assert!(on_its_way(a, b, 0.4).1 > 0.95);
    }
}
