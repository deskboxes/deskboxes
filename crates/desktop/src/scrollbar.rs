//! The scroll bar, the same one wherever something scrolls: a box's, the widget sidebar's, the
//! search results', a widget's list, and those of our small windows (`PaneBar`). WinUI's, by its own numbers
//! (generic.xaml, `DefaultScrollBarStyle`): a thin thumb, clear of both ends; pointed at for a moment it
//! grows, on a track with an arrow at each end. Dragged, the list follows; a press beside the thumb brings it
//! there, one on an arrow scrolls by a row, on and on while it is held.
//! Also: a box that has fewer rows than it is scrolled to (an icon taken out of its
//! last row) glides back up.

use crate::app::{ease_out, App, Drag, Hit};
use deskboxes_core::{Pt, Rect};
use deskboxes_render::{self as r, Color, Dc, RectF};
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetCapture, SetFocus};

/// What a scroll bar scrolls.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bar {
    Box(u32),
    Side,
    Results,
    /// A widget's list.
    Widget(u32),
}

/// The scroll bars pointed at, or lately.
#[derive(Default)]
pub struct BarState(Vec<(Bar, Grow)>);

/// Its width, and where a thumb is in it: 3 from the edge, 2 wide at rest, 6 grown.
pub const ZONE_W: f32 = 12.0;
const INSET: f32 = 3.0;
const THIN: f32 = 2.0;
const WIDE: f32 = 6.0;
/// The buttons with the arrows, as high as it is wide, and the arrows.
const ARROW: f32 = 12.0;
const ARROW_SIZE: f32 = 8.0;
/// A thumb is never less high, with the 3 around it.
const LEAST: f32 = 30.0;
/// Between it and the ends of what it scrolls.
const MARGIN: f32 = 1.0;
/// How long the pointer is on it before it grows, off it before it is thin again (s), and how long that takes.
const GROW_WAIT: f32 = 0.4;
const THIN_WAIT: f32 = 0.5;
const GROW_S: f32 = crate::pace::NORMAL;
/// An arrow held: when it goes on by itself, and how often then (ms).
const HELD_MS: u32 = 500;
const AGAIN_MS: u32 = 50;
/// How far an arrow scrolls in a small window of ours (elsewhere: as a notch of the wheel does).
const STEP: f32 = 48.0;
/// Its timer.
pub const T_BARSTEP: usize = 70;

/// A bar growing, or getting thin again.
#[derive(Clone, Copy)]
struct Grow {
    on: bool,
    from: f32,
    start: Instant,
}

/// How far that is: the thumb, and the track with its arrows.
#[derive(Clone, Copy, Default)]
pub struct Grown {
    wide: f32,
    track: f32,
}

impl Grow {
    fn new(now: Instant) -> Self {
        Grow { on: false, from: 0.0, start: now }
    }

    /// 0 thin, 1 grown.
    fn phase(&self, now: Instant) -> f32 {
        let d = now.saturating_duration_since(self.start).as_secs_f32() / GROW_S;
        if self.on { (self.from + d).min(1.0) } else { (self.from - d).max(0.0) }
    }

    /// The pointer came or went (`held`: a press on it, which does not wait). True: that is new.
    fn turn(&mut self, on: bool, held: bool, now: Instant) -> bool {
        if on == self.on && !(held && self.phase(now) == 0.0) {
            return false;
        }
        self.from = self.phase(now);
        // (Back before it was thin again, or gone before it grew: nothing to wait for.)
        let wait = if held || (on && self.from > 0.0) || (!on && self.from == 0.0) { 0.0 } else if on { GROW_WAIT } else { THIN_WAIT };
        self.on = on;
        self.start = now + std::time::Duration::from_secs_f32(wait);
        true
    }

    fn moving(&self, now: Instant) -> bool {
        self.phase(now) != if self.on { 1.0 } else { 0.0 }
    }

    fn grown(&self, now: Instant) -> Grown {
        let p = self.phase(now);
        // (The track is there, or gone, in half the time.)
        Grown { wide: if self.on { ease_out(p) } else { 1.0 - ease_out(1.0 - p) }, track: if self.on { (2.0 * p).min(1.0) } else { (2.0 * p - 1.0).max(0.0) } }
    }
}

/// A scroll bar: where it can be grabbed, its track, what it scrolls (`view` of a list that goes
/// on for `max` more, now at `s`), and the edge its thumb is at (its right one, or its left one).
#[derive(Clone, Copy, Debug)]
pub struct Track {
    pub zone: Rect,
    pub y: f32,
    pub h: f32,
    pub view: f32,
    pub max: f32,
    pub s: f32,
    pub edge: f32,
    pub at_right: bool,
    /// As on glass: over the list, a round thumb and nothing else.
    pub glass: bool,
}

/// Such a thumb: at rest, pointed at.
const ROUND: (f32, f32) = (5.0, 7.0);

impl Track {
    /// The bar of a list that shows `view` of itself, from `y` for `h`, its thumb's right edge at `edge`.
    pub fn right(edge: f32, y: f32, h: f32, view: f32, max: f32, s: f32) -> Option<Track> {
        let (y, h) = (y + MARGIN, h - 2.0 * MARGIN);
        (max > 0.0 && h > 4.0).then(|| Track { zone: Rect::new(edge + INSET - ZONE_W, y, ZONE_W, h), y, h, view, max, s, edge, at_right: true, glass: false })
    }

    /// The same as on glass.
    pub fn over(edge: f32, y: f32, h: f32, view: f32, max: f32, s: f32) -> Option<Track> {
        Some(Track { glass: true, ..Track::right(edge, y, h, view, max, s)? })
    }

    /// Its track: all of it.
    fn all(&self) -> Rect {
        Rect::new(if self.at_right { self.edge + INSET - ZONE_W } else { self.edge - INSET }, self.y, ZONE_W, self.h)
    }

    /// How high its arrows are. (None in one too low for them and a thumb.)
    fn arrows(&self) -> f32 {
        if !self.glass && self.h >= 2.0 * ARROW + LEAST { ARROW } else { 0.0 }
    }

    /// The arrow under `p`: up (-1), down (1).
    fn arrow_at(&self, p: Pt) -> Option<f32> {
        let a = self.arrows();
        (a > 0.0 && self.zone.contains(p)).then_some(())?;
        if p.y < self.y + a { Some(-1.0) } else if p.y >= self.y + self.h - a { Some(1.0) } else { None }
    }

    /// Where the thumb can go, and how high it is with the room around it.
    fn room(&self) -> (f32, f32, f32) {
        let (y, h) = (self.y + self.arrows(), self.h - 2.0 * self.arrows());
        (y, h, (h * self.view / (self.view + self.max).max(1.0)).max(LEAST).min(h))
    }

    /// The thumb's top and height.
    pub fn thumb(&self) -> (f32, f32) {
        let (y, room, h) = self.room();
        let k = if self.max > 0.0 { (self.s / self.max).clamp(0.0, 1.0) } else { 0.0 };
        (y + (room - h) * k + INSET, (h - 2.0 * INSET).max(1.0))
    }

    /// Where the list is with the thumb's top at `top`.
    pub fn scroll_at(&self, top: f32) -> f32 {
        let (y, all, h) = self.room();
        let room = all - h;
        if room <= 0.5 {
            return 0.0;
        }
        ((top - INSET - y) / room * self.max).clamp(0.0, self.max)
    }
}

/// The bar of a small window of ours, which gets the pointer's messages itself.
#[derive(Default)]
pub struct PaneBar {
    grow: Option<Grow>,
    /// Held: how far down the thumb.
    grab: Option<f32>,
}

impl PaneBar {
    /// The pointer is at `p` (None: away). True: it came onto the bar or left it.
    pub fn hover(&mut self, t: Option<Track>, p: Option<Pt>) -> bool {
        let over = self.grab.is_some() || t.zip(p).is_some_and(|(t, p)| t.zone.contains(p));
        let now = crate::beat::now();
        self.grow.get_or_insert_with(|| Grow::new(now)).turn(over, self.grab.is_some(), now)
    }

    /// A press at `p`: where the list goes, if it was on the bar.
    pub fn press(&mut self, t: Option<Track>, p: Pt) -> Option<f32> {
        let t = t.filter(|t| t.zone.contains(p))?;
        if let Some(way) = t.arrow_at(p) {
            return Some((t.s + way * STEP).clamp(0.0, t.max));
        }
        let (top, h) = t.thumb();
        let on = p.y >= top && p.y <= top + h;
        self.grab = Some(if on { p.y - top } else { h / 2.0 });
        self.hover(Some(t), Some(p));
        self.drag(Some(t), p)
    }

    /// The pointer went to `p`: where the list goes, while the thumb is held.
    pub fn drag(&self, t: Option<Track>, p: Pt) -> Option<f32> {
        Some(t?.scroll_at(p.y - self.grab?))
    }

    pub fn held(&self) -> bool {
        self.grab.is_some()
    }

    /// The button was let go. True: the thumb was held.
    pub fn release(&mut self) -> bool {
        self.grab.take().is_some()
    }

    pub fn grown(&self) -> Grown {
        self.grow.map_or(Grown::default(), |g| g.grown(crate::beat::now()))
    }

    pub fn moving(&self) -> bool {
        self.grow.is_some_and(|g| g.moving(crate::beat::now()))
    }
}

impl App {
    /// A scroll bar where it is now (None: nothing to scroll, or not shown).
    pub fn bar_track(&self, bar: Bar) -> Option<Track> {
        match bar {
            Bar::Box(id) => {
                let b = self.box_by_id(id)?;
                let max = self.max_scroll(b);
                if max <= 0.0 || !self.fully_open(b) {
                    return None;
                }
                // (Where the box is drawn: gliding to a new size or snap, the bar goes with its edge.)
                let (c, s) = (Self::content_rect(b), self.shown_rect(b));
                let c = Rect::new(s.x, c.y + s.y - b.rect.y, s.w, (c.h + s.h - b.rect.h).max(0.0));
                // (Its end stays clear of a round corner.)
                let rad = crate::app::radius_of(b);
                let corner = (rad - (rad * rad - (rad - 2.0).max(0.0).powi(2)).sqrt()).max(0.0);
                let of = if b.style.surface() == deskboxes_core::model::Surface::Liquid { Track::over } else { Track::right };
                of(c.right() - MARGIN - INSET, c.y, c.h - corner, c.h, max, self.shown_scroll(id))
            }
            Bar::Side => self.side_track(),
            Bar::Results => self.search_track(),
            Bar::Widget(id) => self.widget_track(id),
        }
    }

    /// The scroll bar under `p` (of what is on top there).
    pub fn bar_at(&self, p: Pt) -> Option<Bar> {
        let bar = if self.panel_at(p) {
            Bar::Results
        } else if let Some(id) = self.widget_bar_at(p) {
            Bar::Widget(id)
        } else if self.side_covers(p) {
            Bar::Side
        } else {
            match self.hit_test(p) {
                Hit::BoxBody { id } | Hit::Edge { id, .. } | Hit::Item { in_box: Some(id), .. } => Bar::Box(id),
                _ => return None,
            }
        };
        self.bar_track(bar).filter(|t| t.zone.contains(p)).map(|_| bar)
    }

    /// A press of the left button on a scroll bar: the thumb grabbed (beside it: it comes there).
    pub fn bar_down(&mut self, p: Pt) -> bool {
        let Some((bar, t)) = self.bar_at(p).and_then(|b| Some((b, self.bar_track(b)?))) else { return false };
        if bar != Bar::Results {
            self.end_rename(true);
        }
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
            SetCapture(self.hwnd);
        }
        let now = crate::beat::now();
        self.bar_grow(bar).turn(true, true, now);
        if let Some(way) = t.arrow_at(p) {
            self.drag = Drag::Bar { bar, grab: 0.0, step: way, at: p };
            self.bar_step(HELD_MS);
            return true;
        }
        let (top, h) = t.thumb();
        let on = p.y >= top && p.y <= top + h;
        self.drag = Drag::Bar { bar, grab: if on { p.y - top } else { h / 2.0 }, step: 0.0, at: p };
        if !on {
            self.bar_move(p);
        }
        self.invalidate();
        true
    }

    /// An arrow pressed, or held on: its list goes a row, as with a notch of the wheel there. `next`: when again.
    pub fn bar_step(&mut self, next: u32) {
        let held = match self.drag {
            Drag::Bar { bar, step, at, .. } if step != 0.0 => self.bar_track(bar).map(|_| (step, at)),
            _ => None,
        };
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
            if held.is_some() {
                SetTimer(Some(self.msg_hwnd), T_BARSTEP, next, None);
            } else {
                let _ = KillTimer(Some(self.msg_hwnd), T_BARSTEP);
            }
        }
        if let Some((way, at)) = held {
            self.on_wheel(at, (-120.0 * way) as i16, false);
            self.invalidate();
        }
    }

    pub fn bar_step_again(&mut self) {
        self.bar_step(AGAIN_MS);
    }

    /// The pointer moved with a thumb held: the list follows. True if one is held.
    pub fn bar_move(&mut self, p: Pt) -> bool {
        let Drag::Bar { bar, grab, step, .. } = self.drag else { return false };
        if step != 0.0 {
            return true;
        }
        if let Some(t) = self.bar_track(bar) {
            let s = t.scroll_at(p.y - grab);
            match bar {
                Bar::Box(id) => {
                    self.scroll.insert(id, s);
                    self.scroll_from.remove(&id);
                    self.az_after_scroll(id);
                }
                Bar::Side => self.side_scroll_set(s, false),
                Bar::Results => self.search_scroll_jump(s),
                Bar::Widget(id) => self.widget_scroll_jump(id, s),
            }
        }
        self.invalidate();
        true
    }

    fn bar_grow(&mut self, bar: Bar) -> &mut Grow {
        let i = self.bars.0.iter().position(|b| b.0 == bar).unwrap_or_else(|| {
            self.bars.0.push((bar, Grow::new(crate::beat::now())));
            self.bars.0.len() - 1
        });
        &mut self.bars.0[i].1
    }

    /// The pointer is at `p` (None: away): the scroll bar there grows, the others get thin again.
    pub fn bar_hover(&mut self, p: Option<Pt>) {
        let at = match self.drag {
            Drag::Bar { bar, .. } => Some(bar),
            _ => p.and_then(|p| self.bar_at(p)),
        };
        let now = crate::beat::now();
        let mut turned = at.is_some_and(|bar| self.bar_grow(bar).turn(true, false, now));
        for (_, g) in self.bars.0.iter_mut().filter(|b| Some(b.0) != at) {
            turned |= g.turn(false, false, now);
        }
        self.bars.0.retain(|(bar, g)| Some(*bar) == at || g.moving(now));
        if turned {
            crate::anim::set(true);
            self.invalidate_local();
        }
    }

    pub fn bars_animating(&self) -> bool {
        let now = crate::beat::now();
        self.bars.0.iter().any(|b| b.1.moving(now))
    }

    /// How far a scroll bar is on its way (0 thin, 1 grown): something to draw again when it changes.
    pub(crate) fn bar_hot(&self, bar: Bar) -> f32 {
        self.bars.0.iter().find(|b| b.0 == bar).map_or(0.0, |b| b.1.phase(crate::beat::now()))
    }

    pub(crate) fn bar_grown(&self, bar: Bar) -> Grown {
        self.bars.0.iter().find(|b| b.0 == bar).map_or(Grown::default(), |b| b.1.grown(crate::beat::now()))
    }

    /// The bar `t`, over what is written in `c`, at `a`, `dy` below where it is laid out.
    pub(crate) fn paint_scroll(&self, dc: &Dc, t: &Track, k: Grown, c: Color, a: f32, dy: f32) -> r::R<()> {
        // (`AcrylicInAppFillColorDefault`'s solid one, and `ControlStrongFillColorDefault`: on dark, on light.)
        let light = crate::widgets::gfx::lum(c) < 0.5;
        let strong = Color { a: if light { 0.447 } else { 0.545 } * a, ..c };
        if t.glass {
            let w = ROUND.0 + (ROUND.1 - ROUND.0) * k.wide;
            let (y, h) = t.thumb();
            let x = if t.at_right { t.edge - w } else { t.edge };
            return r::fill_round(dc, RectF { left: x, top: y + dy, right: x + w, bottom: y + dy + h }, w / 2.0, Color { a: (0.45 + 0.15 * k.wide) * a, ..c });
        }
        let all = t.all().offset(0.0, dy);
        if k.track > 0.0 {
            let ground = if light { r::rgba(0xF9, 0xF9, 0xF9, 1.0) } else { r::rgba(0x2C, 0x2C, 0x2C, 1.0) };
            r::fill_round(dc, crate::widgets::gfx::rf(all), ZONE_W / 2.0, Color { a: 0.95 * k.track * a, ..ground })?;
            if t.arrows() > 0.0 {
                // (Each button has 4 more at its end: its arrow is nearer to the thumb.)
                let mid = ARROW / 2.0 + 1.0;
                for (glyph, y) in [("\u{EDDB}", all.y + mid), ("\u{EDDC}", all.bottom() - mid)] {
                    self.glyph(dc, glyph, ARROW_SIZE, all.x + ZONE_W / 2.0, y, Color { a: strong.a * k.track, ..strong })?;
                }
            }
        }
        let w = THIN + (WIDE - THIN) * k.wide;
        let (y, h) = t.thumb();
        let x = if t.at_right { t.edge - w } else { t.edge };
        r::fill_round(dc, RectF { left: x, top: y + dy, right: x + w, bottom: y + dy + h }, w / 2.0, strong)
    }

    /// A scroll bar in `c`, at `a`, `dy` below where it is laid out.
    pub fn paint_bar(&self, dc: &Dc, bar: Bar, c: Color, a: f32, dy: f32) -> r::R<()> {
        let Some(t) = self.bar_track(bar) else { return Ok(()) };
        self.paint_scroll(dc, &t, self.bar_grown(bar), c, a, dy)
    }

    /// Before a frame: no box stays scrolled past its end (icons taken out of its last row, the
    /// box made larger): it glides back. (While a search hides icons it has fewer rows only until
    /// that ends.)
    pub fn scrolls_settle(&mut self) {
        if self.search_hiding() {
            return;
        }
        let past: Vec<(u32, f32)> = self
            .scroll
            .iter()
            .filter(|(_, s)| **s > 0.0)
            .filter_map(|(id, s)| {
                let b = self.box_by_id(*id)?;
                // (No icons at all: a folder box may still be reading its folder.)
                if b.active().is_none_or(|t| self.shown_items(b, t).is_empty()) {
                    return None;
                }
                let max = self.max_scroll(b);
                (*s > max + 0.5).then_some((*id, max))
            })
            .collect();
        for (id, max) in past {
            self.scroll_to(id, max);
            self.az_after_scroll(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(max: f32, s: f32) -> Track {
        Track { zone: Rect::new(0.0, 10.0, ZONE_W, 200.0), y: 10.0, h: 200.0, view: 200.0, max, s, edge: ZONE_W, at_right: true, glass: false }
    }

    #[test]
    fn thumb_shows_where_the_list_is() {
        // (Clear of both ends: an arrow, and 3 more.)
        assert_eq!(track(200.0, 0.0).thumb(), (25.0, 82.0));
        assert_eq!(track(200.0, 200.0).thumb(), (113.0, 82.0));
        // (Scrolled past its end for a moment: still in its track.)
        assert_eq!(track(200.0, 300.0).thumb(), (113.0, 82.0));
        // A very long list: still large enough to grab.
        assert_eq!(track(100_000.0, 0.0).thumb().1, LEAST - 2.0 * INSET);
    }

    #[test]
    fn dragging_the_thumb_brings_the_list_there() {
        for s in [0.0, 37.0, 120.0, 200.0] {
            let t = track(200.0, s);
            assert!((t.scroll_at(t.thumb().0) - s).abs() < 0.01);
        }
        let t = track(200.0, 50.0);
        assert_eq!(t.scroll_at(-500.0), 0.0);
        assert_eq!(t.scroll_at(5000.0), 200.0);
    }

    #[test]
    fn a_small_windows_bar_is_grabbed_and_let_go() {
        let (t, mut b) = (Some(track(200.0, 0.0)), PaneBar::default());
        let on = |y: f32| Pt { x: 6.0, y };
        assert_eq!(b.press(t, Pt { x: 40.0, y: 50.0 }), None, "beside the bar");
        assert!(!b.held() && b.drag(t, on(60.0)).is_none());
        // On the thumb: the list stays until the pointer goes; as far down as the pointer went.
        assert_eq!(b.press(t, on(30.0)), Some(0.0));
        assert_eq!(b.drag(t, on(74.0)), Some(100.0));
        // Held, the pointer may leave the bar.
        assert!(!b.hover(t, Some(Pt { x: 300.0, y: 80.0 })) && b.grow.unwrap().on);
        assert!(b.release() && !b.release());
        assert!(b.hover(t, None) && !b.grow.unwrap().on);
        // Beside the thumb: it comes there. On an arrow: a step that way, and nothing is held.
        assert_eq!(b.press(t, on(197.0)), Some(200.0));
        assert!(b.release());
        assert_eq!((b.press(t, on(205.0)), b.press(t, on(12.0)), b.held()), (Some(STEP), Some(0.0), false));
    }

    #[test]
    fn a_track_with_no_room_stays_at_the_top() {
        let t = Track { h: 20.0, ..track(200.0, 0.0) };
        assert_eq!(t.scroll_at(100.0), 0.0);
    }

    #[test]
    fn a_bar_grows_after_a_moment_and_is_thin_again_after_another() {
        let t0 = Instant::now();
        let at = |s: f32| t0 + std::time::Duration::from_secs_f32(s);
        let mut g = Grow::new(t0);
        assert!(g.turn(true, false, t0) && !g.turn(true, false, at(0.1)));
        assert_eq!(g.phase(at(0.39)), 0.0);
        assert!(g.phase(at(0.48)) > 0.3 && g.phase(at(0.6)) == 1.0 && !g.moving(at(0.6)));
        g.turn(false, false, at(1.0));
        assert!(g.phase(at(1.49)) == 1.0 && g.moving(at(1.49)) && g.phase(at(1.7)) == 0.0);
        // Only passed over: nothing happens.
        let mut g = Grow::new(t0);
        g.turn(true, false, t0);
        g.turn(false, false, at(0.2));
        assert!((0..20).all(|i| g.phase(at(0.2 + i as f32 * 0.1)) == 0.0));
        // Pressed: at once.
        let mut g = Grow::new(t0);
        g.turn(true, false, t0);
        g.turn(true, true, at(0.05));
        assert_eq!(g.phase(at(0.25)), 1.0);
    }
}
