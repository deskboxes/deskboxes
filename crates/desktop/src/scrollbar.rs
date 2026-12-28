//! The scroll bar, the same one wherever something scrolls: a box's, the widget sidebar's, the
//! search results', a widget's list, and those of our small windows (`PaneBar`). A thin thumb that
//! grows when pointed at; dragged, the list follows; a press beside the thumb brings it there.
//! Also: a box that has fewer rows than it is scrolled to (an icon taken out of its
//! last row) glides back up.

use crate::app::{ease_out, App, Drag, Hit, PAD};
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

/// The scroll bar pointed at, the one before, and since when.
#[derive(Default)]
pub struct BarState {
    cur: Option<Bar>,
    prev: Option<Bar>,
    t0: Option<Instant>,
}

/// How wide the part that can be grabbed is, the thumb, and the thumb pointed at.
pub const ZONE_W: f32 = 12.0;
const THUMB_W: f32 = 3.0;
const THUMB_HOT_W: f32 = 6.0;
const MIN_THUMB: f32 = 28.0;
const HOT_S: f32 = crate::pace::QUICK;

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
}

impl Track {
    /// The bar at `edge`, the right one of a list that shows `view` of itself, from `y` for `h`.
    pub fn right(edge: f32, y: f32, h: f32, view: f32, max: f32, s: f32) -> Option<Track> {
        (max > 0.0 && h > 4.0).then(|| Track { zone: Rect::new(edge - ZONE_W, y, ZONE_W, h), y, h, view, max, s, edge, at_right: true })
    }

    /// The thumb's top and height.
    pub fn thumb(&self) -> (f32, f32) {
        let h = (self.h * self.view / (self.view + self.max).max(1.0)).max(MIN_THUMB).min(self.h);
        let k = if self.max > 0.0 { (self.s / self.max).clamp(0.0, 1.0) } else { 0.0 };
        (self.y + (self.h - h) * k, h)
    }

    /// Where the list is with the thumb's top at `top`.
    pub fn scroll_at(&self, top: f32) -> f32 {
        let (_, h) = self.thumb();
        let room = self.h - h;
        if room <= 0.5 {
            return 0.0;
        }
        ((top - self.y) / room * self.max).clamp(0.0, self.max)
    }
}

/// A bar's thumb, `hot` (0..1) grown, in `c` at `a`, `dy` below where it is laid out.
pub fn paint_thumb(dc: &Dc, t: &Track, hot: f32, c: Color, a: f32, dy: f32) -> r::R<()> {
    let w = THUMB_W + (THUMB_HOT_W - THUMB_W) * hot;
    let (y, h) = t.thumb();
    let x = if t.at_right { t.edge - w } else { t.edge };
    let rect = RectF { left: x, top: y + dy, right: x + w, bottom: y + dy + h };
    r::fill_round(dc, rect, w / 2.0, Color { a: (0.35 + 0.25 * hot) * a, ..c })
}

/// The bar of a small window of ours, which gets the pointer's messages itself.
#[derive(Default)]
pub struct PaneBar {
    over: bool,
    since: Option<Instant>,
    /// Held: how far down the thumb.
    grab: Option<f32>,
}

impl PaneBar {
    /// The pointer is at `p` (None: away). True: it came onto the bar or left it.
    pub fn hover(&mut self, t: Option<Track>, p: Option<Pt>) -> bool {
        let over = self.grab.is_some() || t.zip(p).is_some_and(|(t, p)| t.zone.contains(p));
        let turned = over != self.over;
        if turned {
            (self.over, self.since) = (over, Some(Instant::now()));
        }
        turned
    }

    /// A press at `p`: where the list goes, if it was on the bar.
    pub fn press(&mut self, t: Option<Track>, p: Pt) -> Option<f32> {
        let t = t.filter(|t| t.zone.contains(p))?;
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

    pub fn hot(&self) -> f32 {
        let k = self.since.map_or(1.0, |t| ease_out(t.elapsed().as_secs_f32() / HOT_S));
        if self.over { k } else if self.since.is_some() { 1.0 - k } else { 0.0 }
    }

    pub fn moving(&self) -> bool {
        self.since.is_some_and(|t| t.elapsed().as_secs_f32() < HOT_S)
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
                let (y, h) = (c.y + PAD, c.h - PAD - PAD.max(corner));
                Track::right(c.right() - 2.0, y, h, c.h, max, self.shown_scroll(id))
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
        let (top, h) = t.thumb();
        let on = p.y >= top && p.y <= top + h;
        self.drag = Drag::Bar { bar, grab: if on { p.y - top } else { h / 2.0 } };
        if !on {
            self.bar_move(p);
        }
        self.invalidate();
        true
    }

    /// The pointer moved with a thumb held: the list follows. True if one is held.
    pub fn bar_move(&mut self, p: Pt) -> bool {
        let Drag::Bar { bar, grab } = self.drag else { return false };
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

    /// The pointer is at `p` (None: away): the scroll bar there grows.
    pub fn bar_hover(&mut self, p: Option<Pt>) {
        let at = p.and_then(|p| self.bar_at(p));
        if at != self.bars.cur {
            self.bars.prev = std::mem::replace(&mut self.bars.cur, at);
            self.bars.t0 = Some(Instant::now());
            crate::anim::set(true);
            self.invalidate_local();
        }
    }

    pub fn bars_animating(&self) -> bool {
        self.bars.t0.is_some_and(|t| t.elapsed().as_secs_f32() < HOT_S)
    }

    /// How far a scroll bar is grown (0..1).
    pub(crate) fn bar_hot(&self, bar: Bar) -> f32 {
        if matches!(self.drag, Drag::Bar { bar: b, .. } if b == bar) {
            return 1.0;
        }
        let t = self.bars.t0.map(|t| ease_out(t.elapsed().as_secs_f32() / HOT_S)).unwrap_or(1.0);
        if self.bars.cur == Some(bar) {
            t
        } else if self.bars.prev == Some(bar) {
            1.0 - t
        } else {
            0.0
        }
    }

    /// A scroll bar's thumb in `c`, at `a`, `dy` below where it is laid out.
    pub fn paint_bar(&self, dc: &Dc, bar: Bar, c: Color, a: f32, dy: f32) -> r::R<()> {
        let Some(t) = self.bar_track(bar) else { return Ok(()) };
        paint_thumb(dc, &t, self.bar_hot(bar), c, a, dy)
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
        Track { zone: Rect::new(0.0, 10.0, ZONE_W, 200.0), y: 10.0, h: 200.0, view: 200.0, max, s, edge: ZONE_W, at_right: true }
    }

    #[test]
    fn thumb_shows_where_the_list_is() {
        assert_eq!(track(200.0, 0.0).thumb(), (10.0, 100.0));
        assert_eq!(track(200.0, 200.0).thumb(), (110.0, 100.0));
        // (Scrolled past its end for a moment: still in its track.)
        assert_eq!(track(200.0, 300.0).thumb(), (110.0, 100.0));
        // A very long list: still large enough to grab.
        assert_eq!(track(100_000.0, 0.0).thumb().1, MIN_THUMB);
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
        assert_eq!(b.drag(t, on(80.0)), Some(100.0));
        // Held, the pointer may leave the bar.
        assert!(!b.hover(t, Some(Pt { x: 300.0, y: 80.0 })) && b.over);
        assert!(b.release() && !b.release());
        assert!(b.hover(t, None) && !b.over);
        // Beside the thumb: it comes there.
        assert_eq!(b.press(t, on(209.0)), Some(200.0));
    }

    #[test]
    fn a_track_with_no_room_stays_at_the_top() {
        let t = Track { h: 20.0, ..track(200.0, 0.0) };
        assert_eq!(t.scroll_at(100.0), 0.0);
    }
}
