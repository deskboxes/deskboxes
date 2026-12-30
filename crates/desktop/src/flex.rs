//! What is of Glass gives way. A button that is pressed comes up, with a light where it is touched, and stretches after
//! the pointer that pulls it. A thumb or a pill gets longer as it gets faster, and is pressed flat as it stops.
//!
//! The sizes, limits and springs are those of UiUi's `FlexInteraction`, `LiquidLensView`, `Slider` and `Switch` (ktiays,
//! MIT license, THIRD_PARTY_NOTICES.md), measured in its gallery frame by frame. They are a phone's, where a button is 44
//! high: `PHONE` times ours.

use crate::app::App;
use crate::beat::Gone;
use crate::pace::{Swing, LENS_DOWN, QUICK, THUMB_DOWN, THUMB_UP};
use crate::widgets::{win::Lens, Part};
use deskboxes_core::{Pt, Rect};
use deskboxes_render::{self as r, rgba, Dc, Paint, Shape};
use std::time::Instant;

pub const PHONE: f32 = 44.0 / 26.0;

/// It stays held for at least so long (seconds), so that a quick click shows, too.
const HANG: f32 = 0.22;
/// How far something can be pulled past the end of its way.
const PAST: f32 = 12.0 / PHONE;

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// `v` between `low` and `high`, or a little past them, harder and harder.
fn soft(v: f32, low: f32, high: f32) -> f32 {
    let tail = (high - low) / 3.0;
    if v < low {
        low + tail * (0.55 * (v - low) / tail).tanh()
    } else if v > high {
        high + tail * (0.55 * (v - high) / tail).tanh()
    } else {
        v
    }
}

/// How something is stretched by how it moves: longer as it gets faster, shorter and higher as it gets slower.
#[derive(Clone, Copy, Debug)]
pub struct Stretch {
    /// Where it was, how fast it went and how much faster it got, each smoothed.
    was: Option<(f32, f32, f32)>,
    wide: Swing,
    high: Swing,
    by: Swing,
}

impl Stretch {
    const SPRING: (f32, f32) = (0.444, 0.56);

    pub fn resting() -> Stretch {
        Stretch { was: None, wide: Swing::resting(1.0), high: Swing::resting(1.0), by: Swing::resting(0.0) }
    }

    /// `dt` seconds on, its middle at `x` now and `w` by `h` large. False: it is still.
    pub fn step(&mut self, x: f32, (w, h): (f32, f32), dt: f32) -> bool {
        if dt <= 0.0 {
            return true;
        }
        let x = x * PHONE;
        // (As much of each as in one of 120 frames a second.)
        let k = 1.0 - 0.7f32.powf(dt * 120.0);
        let (at, speed, more) = match self.was.filter(|_| dt < 0.05) {
            Some((at, speed, more)) => {
                let to = lerp(at, x, k);
                let v = lerp(speed, (to - at) / dt, k);
                (to, v, lerp(more, (v.abs() - speed.abs()) / dt, k))
            }
            None => (x, 0.0, 0.0),
        };
        self.was = Some((at, speed, more));
        let limits = |size: f32| ((1.0 - 10.0 / size).max(0.9), (1.0 + 10.0 / size).min(1.1));
        let ((low, high), (flat, tall)) = (limits(w * PHONE), limits(h * PHONE));
        let push = more / 2000.0;
        let (wide, up) = (soft(1.0 + push * (high - 1.0), low, high), soft(1.0 + push * (flat - 1.0), flat, tall));
        // (What gets longer does so at its back.)
        let by = (1.0 - wide) * w * 0.5 * if speed == 0.0 { 0.0 } else { speed.signum() };
        let moving = [self.wide.step(wide, Self::SPRING, dt, 1.0), self.high.step(up, Self::SPRING, dt, 1.0), self.by.step(by, Self::SPRING, dt, w)];
        moving.contains(&true) || speed.abs() > 1.0
    }

    /// `at` as it is stretched now.
    pub fn of(&self, at: Rect) -> Rect {
        let (w, h) = (at.w * self.wide.at, at.h * self.high.at);
        Rect::new(at.x + (at.w - w) / 2.0 + self.by.at * self.wide.at, at.y + (at.h - h) / 2.0, w, h)
    }
}

/// What a thumb of glass belongs to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ThumbOf {
    /// A widget's slider, or its switch.
    Slider(u32, u8),
    Switch(u32),
    /// "Hide the others" in the search panel.
    Others,
}

impl ThumbOf {
    fn widget(self) -> Option<u32> {
        match self {
            ThumbOf::Slider(id, _) | ThumbOf::Switch(id) => Some(id),
            ThumbOf::Others => None,
        }
    }
}

/// A thumb on its way. It goes after the pointer (or its value) on a spring.
#[derive(Clone, Copy, Debug)]
pub struct Thumb {
    of: ThumbOf,
    /// Its middle, from the beginning of its way, `way` long. Pulled, it is past it.
    x: Swing,
    to: f32,
    way: f32,
    size: (f32, f32),
    grown: Swing,
    clear: Swing,
    /// How far on it shows (a switch).
    lit: Swing,
    on: bool,
    stretch: Stretch,
    held: bool,
    up: Option<Instant>,
    last: Instant,
    moving: bool,
}

/// How far past its end something is that is pulled `by` past it.
fn past(by: f32) -> f32 {
    by.signum() * PAST * (1.0 - 1.0 / (0.55 * by.abs() / PAST + 1.0))
}

impl Thumb {
    fn new(of: ThumbOf, x: f32, way: f32, size: (f32, f32), on: bool) -> Thumb {
        let none = Swing::resting(0.0);
        Thumb { of, x: Swing::resting(x), to: x, way, size, grown: none, clear: none, lit: Swing::resting(f32::from(u8::from(on))), on, stretch: Stretch::resting(), held: false, up: None, last: crate::beat::now(), moving: true }
    }

    fn is_switch(&self) -> bool {
        !matches!(self.of, ThumbOf::Slider(..))
    }

    /// Where its middle is on its way (0 to `way`), and how far past an end of it.
    pub fn place(&self) -> (f32, f32) {
        let on = self.x.at.clamp(0.0, self.way);
        (on, past(self.x.at - on))
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn lens(&self) -> Lens {
        Lens { grown: self.grown.at, clear: self.clear.at.clamp(0.0, 1.0) }
    }

    pub fn lit(&self) -> f32 {
        self.lit.at.clamp(0.0, 1.0)
    }

    /// `at` as it is stretched now.
    pub fn stretched(&self, at: Rect) -> Rect {
        self.stretch.of(at)
    }

    /// `dt` seconds on. False: it is still.
    fn step(&mut self, dt: f32) -> bool {
        let up = self.held || self.up.is_some_and(|t| t.gone() < HANG);
        let end = if up { 1.0 } else { 0.0 };
        let follow = if self.is_switch() { (0.3, 1.0) } else { (0.4, 1.0) };
        let fades = if self.on { (0.68, 1.0) } else { (0.4, 1.0) };
        let moving = [
            self.x.step(self.to, follow, dt, 20.0),
            self.grown.step(end, if up { THUMB_UP } else { THUMB_DOWN }, dt, 1.0),
            self.clear.step(end, if up { THUMB_UP } else { LENS_DOWN }, dt, 1.0),
            self.lit.step(f32::from(u8::from(self.on)), fades, dt, 1.0),
        ];
        let (on, over) = self.place();
        let k = 1.0 + 0.55 * self.grown.at;
        let bends = self.stretch.step(on + over, (self.size.0 * k, self.size.1 * k), dt);
        self.moving = moving.contains(&true) || bends || (up && !self.held);
        self.moving || self.held
    }
}

/// Something of glass that is pressed: a button of a box's title, a tab, a button of a widget.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pressed {
    /// As in `App::hdr_btn`.
    Title(u8),
    /// As in `App::title_btn_hover`.
    Right(u8),
    /// The arrow back in a folder box's title.
    Back,
    Tab,
    /// A widget's.
    Part(Part),
    /// A button of the search panel, from the left.
    Panel(u8),
    /// The undo bar's.
    Undo,
}

/// How much of what a button does in the gallery ours do: with a mouse, on something so small, all of it is too much.
const LESS: f32 = 0.6;

/// How large the light on something pressed is, for the lower of its sides, and at most.
const LIGHT: (f32, f32) = (1.5, 160.0 / PHONE);

#[derive(Clone, Copy)]
pub struct Press {
    pub id: u32,
    pub what: Pressed,
    /// The piece of glass that gives way, and whether several buttons are on it.
    glass: Rect,
    tray: bool,
    /// What was pressed on it, where it was taken hold of, and where the pointer is.
    on: Rect,
    from: Pt,
    at: Pt,
    wide: Swing,
    high: Swing,
    x: Swing,
    y: Swing,
    light: Swing,
    spread: Swing,
    armed: Swing,
    left: bool,
    since: Instant,
    until: Option<Instant>,
    last: Instant,
    moving: bool,
}

/// How far a button comes up, how hard it is to pull, and how it springs (held, let go), `w` by `h` large.
fn gives(w: f32, h: f32) -> (f32, f32, (f32, f32), (f32, f32), f32) {
    let (w, h) = (w * PHONE, h * PHONE);
    if w.max(h) < 120.0 {
        return (16.0 / w.max(h), 2000.0, (0.262, 0.625), (0.4, 0.375), 1.0);
    }
    let part = |v: f32| ((v - 44.0) / 116.0).clamp(0.0, 1.0);
    let (t, s) = (part(w.min(h)), part(w.max(h)));
    (lerp(16.0, 4.0, t) / w.max(h), lerp(6000.0, 24000.0, t), (lerp(0.262, 0.314, s), 0.625), (lerp(0.4, 0.36, s), lerp(0.375, 0.6, s)), lerp(0.6, 0.3, t))
}

impl Press {
    fn new(id: u32, what: Pressed, glass: Rect, on: Rect, tray: bool, p: Pt) -> Press {
        let (one, none, now) = (Swing::resting(1.0), Swing::resting(0.0), crate::beat::now());
        Press { id, what, glass, tray, on, from: p, at: p, wide: one, high: one, x: none, y: none, light: none, spread: one, armed: none, left: false, since: now, until: None, last: now, moving: true }
    }

    fn held(&self) -> bool {
        self.until.is_none() || self.since.gone() < QUICK
    }

    /// Where it goes: how wide and how high it is, and how far to the side and down.
    fn target(&self) -> [f32; 4] {
        if !self.held() {
            return [1.0, 1.0, 0.0, 0.0];
        }
        let g = self.glass;
        let (lift, hard, ..) = gives(g.w, g.h);
        let within = Pt { x: self.at.x.clamp(g.x, g.right()), y: self.at.y.clamp(g.y, g.bottom()) };
        // (What is pulled inside of it counts a quarter. Far away it holds.)
        let pull = |all: f32, within: f32| {
            let v = (all.abs() - 0.75 * within.abs()).max(0.0) * PHONE / hard;
            all.signum() * if v > 0.2 { 0.2 + 0.1 * ((v - 0.2) / 0.1).tanh() } else { v }
        };
        let (x, y) = (pull(self.at.x - self.from.x, within.x - self.from.x), pull(self.at.y - self.from.y, within.y - self.from.y));
        [1.0 + LESS * (lift + x.abs() - y.abs()), 1.0 + LESS * (lift + y.abs() - x.abs()), LESS * g.w * x, LESS * g.h * y]
    }

    /// `dt` seconds on. False: it is still.
    fn step(&mut self, dt: f32) -> bool {
        let (g, held) = (self.glass, self.held());
        let (_, _, pulled, freed, _) = gives(g.w, g.h);
        let (to, how) = (self.target(), if held { pulled } else { freed });
        self.left |= (self.at.x - self.from.x).hypot(self.at.y - self.from.y) > 50.0 / PHONE;
        let quick = if self.left || !held { (0.5, 1.0) } else { (0.1, 1.0) };
        let light = if !held { 0.0 } else if self.left { 0.5 } else { 1.0 };
        let armed = if held && self.on.contains(self.at) { 1.0 } else { 0.0 };
        let moving = [
            self.wide.step(to[0], how, dt, 1.0),
            self.high.step(to[1], how, dt, 1.0),
            self.x.step(to[2], how, dt, 10.0),
            self.y.step(to[3], how, dt, 10.0),
            self.light.step(light, quick, dt, 1.0),
            self.spread.step(if !held { 4.0 } else if self.left { 2.0 } else { 1.0 }, quick, dt, 1.0) && held,
            self.armed.step(armed, (0.2, 1.0), dt, 1.0),
        ];
        // (The light getting larger alone is seen by nobody once it is out.)
        self.moving = moving.contains(&true) || (held && self.until.is_some());
        self.moving || held
    }
}

impl App {
    /// The mouse button goes down at `p`: what of glass is under it in a box's title comes up.
    pub fn glass_down(&mut self, p: Pt) {
        if self.search.panel && self.panel_at(p) {
            return;
        }
        let title = self.hdr_btn.map(|(id, k, _)| (id, Pressed::Title(k)));
        let at = title.or_else(|| self.title_btn_at(p).map(|(id, k)| (id, Pressed::Right(k)))).or_else(|| self.folder_back_at(p).map(|id| (id, Pressed::Back)));
        let at = at.or_else(|| match self.hit_test(p) {
            crate::app::Hit::Header { id, tab: Some(_), add: false } => Some((id, Pressed::Tab)),
            _ => None,
        });
        let Some((id, what)) = at else { return };
        let Some(b) = self.box_by_id(id).filter(|b| self.glass_title(b)) else { return };
        let on = match what {
            Pressed::Title(1) => self.header_search_rect(b),
            Pressed::Title(3) => self.box_field_x(b),
            Pressed::Title(_) => self.header_add_rect(b),
            Pressed::Right(k) => self.title_btn_rects(b).map_or(Rect::default(), |r| r[usize::from(k.min(1))]),
            Pressed::Back => self.folder_sign_rect(b),
            _ => Rect::default(),
        };
        // (The two at the right are on one capsule.)
        let pair = self.title_btn_rects(b).filter(|_| matches!(what, Pressed::Right(_)));
        let glass = pair.map_or(on, |[a, z]| Rect::new(a.x, a.y, z.right() - a.x, a.h));
        self.glass_press(id, what, glass, on, pair.is_some(), p);
    }

    /// `on` is pressed at `p`: `glass` gives way, with all that is on it if it is a `tray`.
    pub fn glass_press(&mut self, id: u32, what: Pressed, glass: Rect, on: Rect, tray: bool, p: Pt) {
        self.glass_up();
        if !crate::pages::windows_animates() {
            return;
        }
        // (Pressed again before it was still: it goes on from there.)
        let was = self.pressed.iter().position(|q| q.id == id && (q.what == what || (tray && q.tray))).map(|i| self.pressed.remove(i));
        let new = Press::new(id, what, glass, on, tray, p);
        self.pressed.push(was.map_or(new, |q| Press { wide: q.wide, high: q.high, x: q.x, y: q.y, armed: q.armed, ..new }));
        self.glass_frame(what, id);
    }

    fn glass_frame(&mut self, what: Pressed, id: u32) {
        // (Of a widget only that is drawn again.)
        if matches!(what, Pressed::Part(_)) {
            self.wid.damage.insert(id);
            crate::anim::request_widgets();
        } else {
            crate::anim::request_frame();
        }
    }

    /// The pointer that holds something is at `p` now. True: a button is held, and nothing else moves with it.
    pub fn glass_pull(&mut self, p: Pt) -> bool {
        let Some(q) = self.pressed.iter_mut().find(|q| q.until.is_none()) else { return false };
        (q.at, q.moving) = (p, true);
        let (what, id) = (q.what, q.id);
        self.glass_frame(what, id);
        what != Pressed::Tab
    }

    /// It is let go. (Also when the pointer moves with no button down: let go where nobody told.)
    pub fn glass_up(&mut self) {
        let mut told = None;
        for q in self.pressed.iter_mut().filter(|q| q.until.is_none()) {
            (q.until, q.moving) = (Some(crate::beat::now()), true);
            told = Some((q.what, q.id));
        }
        if let Some((what, id)) = told {
            self.glass_frame(what, id);
        }
    }

    pub fn glass_held(&self) -> bool {
        self.pressed.iter().any(|q| q.until.is_none())
    }

    /// The box whose open tab is held down.
    pub fn held_tab(&self) -> Option<u32> {
        self.pressed.iter().find(|q| q.what == Pressed::Tab && q.until.is_none()).map(|q| q.id)
    }

    /// Before a frame: all that gives way goes on.
    pub fn flex_step(&mut self) {
        let now = crate::beat::now();
        let since = |last: &mut Instant| now.saturating_duration_since(std::mem::replace(last, now)).as_secs_f32().min(0.05);
        self.pressed.retain_mut(|q| {
            let dt = since(&mut q.last);
            q.step(dt)
        });
        self.thumbs.retain_mut(|t| {
            let dt = since(&mut t.last);
            t.step(dt)
        });
    }

    /// Whether something gives way outside of the widgets.
    pub fn glass_moving(&self) -> bool {
        self.pressed.iter().any(|q| q.moving && !matches!(q.what, Pressed::Part(_))) || self.thumbs.iter().any(|t| t.moving && t.of.widget().is_none())
    }

    /// Whether something of widget `id` does.
    pub fn widget_flexing(&self, id: u32) -> bool {
        self.pressed.iter().any(|q| q.moving && q.id == id && matches!(q.what, Pressed::Part(_))) || self.thumbs.iter().any(|t| t.moving && t.of.widget() == Some(id))
    }

    fn press_of(&self, id: u32, what: Pressed) -> Option<&Press> {
        self.pressed.iter().find(|q| q.id == id && q.what == what && !q.tray)
    }

    /// How much of its sign shows while a button is pressed and would do something if it was let go here.
    pub fn sign_alpha(&self, id: u32, what: Pressed) -> f32 {
        1.0 - 0.4 * self.pressed.iter().find(|q| q.id == id && q.what == what).map_or(0.0, |q| q.armed.at.clamp(0.0, 1.0))
    }

    /// `draw` draws a button that is on glass of its own, `at` with corners of `rad`: as it is pressed and pulled now.
    pub fn flexed(&self, dc: &Dc, (id, what): (u32, Pressed), at: Rect, rad: f32, draw: impl FnOnce() -> r::R<()>) -> r::R<()> {
        self.given(dc, self.press_of(id, what), at, rad, draw)
    }

    /// The same for several buttons on one piece of glass.
    pub fn flexed_tray(&self, dc: &Dc, id: u32, part: bool, at: Rect, rad: f32, draw: impl FnOnce() -> r::R<()>) -> r::R<()> {
        self.given(dc, self.pressed.iter().find(|q| q.id == id && q.tray && matches!(q.what, Pressed::Part(_)) == part), at, rad, draw)
    }

    fn given(&self, dc: &Dc, q: Option<&Press>, at: Rect, rad: f32, draw: impl FnOnce() -> r::R<()>) -> r::R<()> {
        let Some(q) = q else { return draw() };
        let (cx, cy, k, h) = (at.x + at.w / 2.0, at.y + at.h / 2.0, q.wide.at, q.high.at);
        dc.moved(&windows_numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: h, M31: cx - k * cx + q.x.at * k, M32: cy - h * cy + q.y.at * h }, || {
            draw()?;
            let a = q.light.at.clamp(0.0, 1.0) * gives(at.w, at.h).4;
            if a <= 0.004 {
                return Ok(());
            }
            // (Where it is touched, from the middle of the glass.)
            let g = q.glass;
            let (x, y) = (cx + (q.at.x.clamp(g.x, g.right()) - g.x - g.w / 2.0), cy + (q.at.y.clamp(g.y, g.bottom()) - g.y - g.h / 2.0));
            let far = 1.5 * (LIGHT.0 * at.w.min(at.h)).min(LIGHT.1) * q.spread.at;
            let white = |v: f32| rgba(255, 255, 255, (0.36 * v + 0.05) * a);
            let light = Paint::radial(x, y, far, 0.0, 0.0, &[(0.0, white(1.0)), (0.167, white(0.905)), (0.333, white(0.67)), (0.5, white(0.407)), (0.667, white(0.202)), (0.833, white(0.082)), (1.0, white(0.0))]);
            dc.fill(Shape::Round(crate::widgets::gfx::rf(at), rad), light)
        })
    }

    // ---------------------------------------------------------------- thumbs

    /// The thumb of `of` while it is not at rest.
    pub fn thumb(&self, of: ThumbOf) -> Option<&Thumb> {
        self.thumbs.iter().find(|t| t.of == of)
    }

    fn thumb_or(&mut self, of: ThumbOf, x: f32, way: f32, size: (f32, f32), on: bool) -> &mut Thumb {
        let i = self.thumbs.iter().position(|t| t.of == of).unwrap_or_else(|| {
            self.thumbs.push(Thumb::new(of, x, way, size, on));
            self.thumbs.len() - 1
        });
        let t = &mut self.thumbs[i];
        (t.way, t.size) = (way, size);
        t
    }

    /// The thumb of `of`, `size` large and at `x` of its `way`, goes to `to` (also past its ends) and is `held` or not.
    #[allow(clippy::too_many_arguments)]
    pub fn thumb_go(&mut self, of: ThumbOf, x: f32, way: f32, size: (f32, f32), to: f32, held: bool, moves: bool) {
        // (A switch: on where it stands at its end.)
        let t = self.thumb_or(of, x, way, size, x > way / 2.0);
        if t.held && !held {
            t.up = t.up.or(Some(crate::beat::now()));
        } else if held && !t.held {
            t.up = Some(crate::beat::now());
        }
        (t.to, t.held, t.moving) = (to, held, true);
        if !moves {
            // (Without motion it is there at once.)
            t.up = None;
            t.step(10.0);
        }
        crate::anim::request_frame();
    }

    /// The switch `of` shows that it is on or off.
    pub fn thumb_lit(&mut self, of: ThumbOf, way: f32, size: (f32, f32), on: bool, moves: bool) {
        let was = if on { 0.0 } else { way };
        let t = self.thumb_or(of, was, way, size, !on);
        (t.on, t.moving) = (on, true);
        if !t.held {
            t.to = if on { way } else { 0.0 };
        }
        if !moves {
            t.step(10.0);
        }
        crate::anim::request_frame();
    }

    /// The thumb of `of` was clicked: it comes up for a moment.
    pub fn thumb_pop(&mut self, of: ThumbOf) {
        if let Some(t) = self.thumbs.iter_mut().find(|t| t.of == of) {
            t.up = Some(crate::beat::now());
        }
    }

    /// Nothing of widget `id` gives way any more: it is gone, or shows something else.
    pub fn flex_forget(&mut self, id: u32) {
        self.thumbs.retain(|t| t.of.widget() != Some(id));
        self.pressed.retain(|q| q.id != id || !matches!(q.what, Pressed::Part(_)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(w: f32, h: f32) -> Press {
        let g = Rect::new(100.0, 100.0, w, h);
        Press::new(1, Pressed::Undo, g, g, false, Pt { x: 100.0 + w / 2.0, y: 100.0 + h / 2.0 })
    }

    fn after(q: &mut Press, frames: u32) {
        (0..frames).for_each(|_| { q.step(1.0 / 144.0); });
    }

    /// The same numbers as in UiUi's gallery (a block of 90 by 70, pressed, then pulled 109 and 327 to the right).
    #[test]
    fn a_button_comes_up_and_stretches_as_in_the_gallery() {
        let mut q = press(90.0 / PHONE, 70.0 / PHONE);
        let all = |v: f32| 1.0 + (v - 1.0) / LESS;
        let shown = |q: &Press| (all(q.wide.at) * 90.0, all(q.high.at) * 70.0, q.x.at * PHONE);
        after(&mut q, 60);
        let (w, h, x) = shown(&q);
        assert!((w - 106.0).abs() < 1.5 && (h - 82.4).abs() < 1.5 && x == 0.0, "{w} {h} {x}");
        for (by, wide, high) in [(109.0, 109.0, 80.0), (327.0, 119.0, 72.0)] {
            q.at.x = q.from.x + by / PHONE;
            after(&mut q, 90);
            let (w, h, x) = shown(&q);
            assert!((w - wide).abs() < 2.0 && (h - high).abs() < 2.0 && x > 0.0, "{by}: {w} {h} {x}");
        }
        // Let go it swings back, a little smaller on the way, and is as it was.
        q.until = Some(crate::beat::now());
        q.since -= std::time::Duration::from_secs(1);
        let mut least = 200.0f32;
        for _ in 0..400 {
            if !q.step(1.0 / 144.0) {
                break;
            }
            least = least.min(q.wide.at);
        }
        assert!((0.88..0.99).contains(&least), "{least}");
        assert!(!q.moving && (q.wide.at, q.high.at, q.x.at) == (1.0, 1.0, 0.0));
    }

    #[test]
    fn a_button_pulled_across_the_screen_still_is_one() {
        for (w, h) in [(26.0, 26.0), (90.0, 28.0), (28.0, 28.0)] {
            for (x, y) in [(4000.0, 0.0), (0.0, -4000.0), (-3000.0, 3000.0)] {
                let mut q = press(w, h);
                (q.at.x, q.at.y) = (q.from.x + x, q.from.y + y);
                after(&mut q, 300);
                assert!(q.wide.at > 0.75 && q.high.at > 0.75 && q.wide.at < 1.8 && q.high.at < 1.8, "{} {}", q.wide.at, q.high.at);
                assert!(q.x.at.abs() <= 0.31 * w && q.y.at.abs() <= 0.31 * h);
            }
        }
    }

    /// Longer while it gets faster, shorter and higher as it stops, and then as it was, at any refresh rate.
    #[test]
    fn a_thumb_stretches_as_it_moves() {
        for hz in [60.0, 144.0, 240.0] {
            let mut t = Thumb::new(ThumbOf::Slider(1, 0), 0.0, 200.0, (21.5, 14.0), false);
            t.held = true;
            (0..hz as u32 / 2).for_each(|_| { t.step(1.0 / hz); });
            t.to = 200.0;
            let (mut longest, mut shortest, mut highest) = (0.0f32, 9.0f32, 0.0f32);
            for _ in 0..hz as u32 {
                t.step(1.0 / hz);
                let at = t.stretched(Rect::new(0.0, 0.0, 1.0, 1.0));
                (longest, shortest, highest) = (longest.max(at.w), shortest.min(at.w), highest.max(at.h));
            }
            assert!((1.08..1.25).contains(&longest) && (0.78..0.95).contains(&shortest) && (1.04..1.25).contains(&highest), "{hz}: {longest} {shortest} {highest}");
            assert!((t.place().0 - 200.0).abs() < 0.1 && !t.moving, "still once it is there");
        }
    }

    #[test]
    fn a_thumb_is_pulled_a_little_past_its_end() {
        let mut t = Thumb::new(ThumbOf::Switch(1), 0.0, 10.4, (25.6, 16.0), false);
        t.held = true;
        t.to = 400.0;
        (0..200).for_each(|_| { t.step(1.0 / 144.0); });
        let (on, over) = t.place();
        assert!(on == 10.4 && over > 0.9 * PAST && over <= PAST);
        (t.held, t.to) = (false, 0.0);
        while t.step(1.0 / 144.0) {}
        assert_eq!((t.place(), t.lens()), ((0.0, 0.0), Lens::default()));
    }

    #[test]
    fn a_limit_is_soft() {
        assert_eq!((soft(1.0, 0.9, 1.1), soft(0.9, 0.9, 1.1)), (1.0, 0.9));
        assert!(soft(5.0, 0.9, 1.1) <= 1.1 + 0.2 / 3.0 + 1e-6 && soft(-5.0, 0.9, 1.1) >= 0.9 - 0.2 / 3.0 - 1e-6);
    }
}
