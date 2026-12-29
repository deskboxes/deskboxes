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

/// One clock for the selection, the tints and the icons. Reversing the
/// clock at any point keeps all three where they were on the last frame.
pub fn progress(elapsed: f32) -> f32 {
    crate::pace::spring(elapsed / GLIDE_S)
}

pub fn start(now: Instant, reversing: Option<Instant>) -> Instant {
    let there = reversing.map_or(1.0, |then| progress(now.duration_since(then).as_secs_f32()));
    now - Duration::from_secs_f32(GLIDE_S * if there < 1.0 { crate::pace::spring_when(1.0 - there) } else { 0.0 })
}

/// Keep the names legible until the middle of the switch. The two sets
/// of labels only overlap briefly as one gives way to the other.
pub fn content_alpha(t: f32) -> f32 {
    smooth(0.39, 0.86, t)
}

/// A box's search field takes the place of its buttons: they are gone before its words show, which lay over each
/// other on the way. How much there is of the buttons and of the field, `out` of the way.
pub fn field_for_buttons(out: f32) -> (f32, f32) {
    (1.0 - smooth(0.0, 0.4, out), smooth(0.3, 0.85, out))
}

/// Make room before showing the buttons. Otherwise Add slides through
/// Search as the strip expands to fill the rolled-up box.
pub fn button_room(k: f32) -> f32 {
    smooth(0.0, 0.62, k)
}

pub fn button_alpha(k: f32) -> f32 {
    smooth(0.62, 1.0, k)
}

fn on_its_way(a: Rect, b: Rect, e: f32) -> Rect {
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
    pub fn glass_pill(&self, b: &BoxModel, tabs: &[Rect], t: f32) -> Option<Rect> {
        let to = *tabs.get(b.active_tab)?;
        Some(tabs.get(self.tab_from).map_or(to, |&from| on_its_way(from, to, t)))
    }

    /// The channel the tabs of `b` are in.
    pub fn glass_channel(&self, dc: &Dc, b: &BoxModel, light: bool, much: f32) -> r::R<()> {
        let mut at = self.tabs_strip(b);
        // (A name being typed takes more room than its tab.)
        if let Some((field, ..)) = self.box_edit.as_ref().filter(|e| e.id == b.id).and_then(|_| self.box_edit_layout()) {
            at.w = at.w.max(field.right() - at.x);
        }
        let at = at.inflate(INSET);
        // Only the active tab has an outline. The fill keeps the full height of the strip visible.
        r::fill_round(dc, rf(at), at.h / 2.0, rgba(0, 0, 0, channel_alpha(light) * much))
    }

    /// The clear selection above the tabs' own colors.
    pub fn glass_rest(&self, dc: &Dc, at: Rect, light: bool, much: f32) -> r::R<()> {
        raised(dc, at, light, much)
    }
}

pub fn channel_alpha(light: bool) -> f32 {
    if light { 0.10 } else { 0.18 }
}

/// The thin line between two closed tabs, and between two buttons on one capsule.
pub fn line(light: bool, much: f32) -> Color {
    if light { rgba(0, 0, 0, 0.12 * much) } else { rgba(255, 255, 255, 0.13 * much) }
}

/// Raised controls catch the same light from above and below as the sheet.
fn raised(dc: &Dc, at: Rect, light: bool, much: f32) -> r::R<()> {
    let (rad, white) = (at.h.min(at.w) / 2.0, |a: f32| rgba(255, 255, 255, a * much));
    let (top, bottom, rim) = if light { (0.84, 0.58, 0.36) } else { (0.24, 0.135, 0.20) };
    if light {
        // (On white only its shadow tells it from what is around it.)
        r::fill_round(dc, rf(at.inflate(0.5).offset(0.0, 0.5)), rad + 0.5, rgba(0, 0, 0, 0.05 * much))?;
    }
    let fill = Paint::linear(at.x, at.y, at.x, at.bottom(), &[(0.0, white(top)), (1.0, white(bottom))]);
    dc.fill(Shape::Round(rf(at), rad), fill)?;
    let edge = Paint::linear(at.x, at.y, at.x, at.bottom(), &[(0.0, white(rim)), (0.42, white(0.0)), (0.58, white(0.0)), (1.0, white(rim))]);
    dc.stroke(Shape::Round(rf(at.inflate(-0.375)), rad - 0.375), edge, 0.75, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversing_a_switch_keeps_the_selection_and_icons_in_place() {
        let now = Instant::now();
        for ms in 0..=250 {
            let since = now - Duration::from_millis(ms);
            let back = start(now, Some(since));
            let (a, b) = (progress((now - since).as_secs_f32()), progress((now - back).as_secs_f32()));
            assert!((a + b - 1.0).abs() < 0.0002);
            assert!((content_alpha(a) - content_alpha(1.0 - b)).abs() < 0.001);
            assert!(content_alpha(a) + content_alpha(b) > 0.2);
        }
    }

    #[test]
    fn add_and_search_only_show_when_both_fit() {
        for step in 0..=100 {
            let k = step as f32 / 100.0;
            assert!(button_alpha(k) == 0.0 || button_room(k) == 1.0);
        }
        assert_eq!((button_alpha(1.0), button_room(0.0)), (1.0, 0.0));
    }

    #[test]
    fn the_pill_glides_from_tab_to_tab() {
        let (a, b) = (Rect::new(10.0, 6.0, 60.0, 24.0), Rect::new(150.0, 6.0, 80.0, 24.0));
        assert_eq!((on_its_way(a, b, 0.0), on_its_way(a, b, 1.0)), (a, b));
        // Always on, never beyond either, never in a jump.
        let mut was = a;
        for i in 1..=100 {
            let at = on_its_way(a, b, progress(GLIDE_S * i as f32 / 100.0));
            assert!(at.x >= was.x && at.x - was.x < 6.0 && at.right() <= b.right() + 0.01, "{i}: {was:?} {at:?}");
            was = at;
        }
    }
}
