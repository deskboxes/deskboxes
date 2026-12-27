//! Short, interruptible transitions. Input changes targets, paint only samples them.
use super::{App, Part, HOVER_S};
use crate::app::{ease_out, SCROLL_S};
use crate::glide::Glide;
use deskboxes_core::Rect;
use std::time::Instant;

#[derive(Clone, Copy)]
pub(super) struct Tween {
    pub from: f32,
    pub to: f32,
    start: Instant,
    seconds: f32,
}

impl Tween {
    pub fn new(from: f32, to: f32, start: Instant, seconds: f32) -> Self {
        Self { from, to, start, seconds }
    }

    pub fn phase(self, now: Instant) -> f32 {
        if self.seconds <= 0.0 { 1.0 } else { (now.saturating_duration_since(self.start).as_secs_f32() / self.seconds).min(1.0) }
    }

    pub fn at(self, now: Instant) -> f32 {
        let phase = self.phase(now);
        if phase >= 1.0 { self.to } else { self.from + (self.to - self.from) * ease_out(phase) }
    }

    pub fn retarget(&mut self, to: f32, now: Instant, seconds: f32) {
        if self.to != to || (seconds <= 0.0 && self.seconds > 0.0) {
            *self = Self::new(self.at(now), to, now, seconds);
        }
    }
}

// None tracks the surface itself. A checkbox or pin also lights its parent row.
fn targets(part: Option<Part>) -> impl Iterator<Item = Option<Part>> {
    let parent = match part {
        Some(Part::Check(i) | Part::Del(i)) => Some(Part::Row(i)),
        Some(Part::Clip(id, true)) => Some(Part::Clip(id, false)),
        _ => None,
    };
    std::iter::once(None).chain(part.into_iter().chain(parent).map(Some))
}

#[derive(Default)]
pub(super) struct Hover {
    pub current: Option<(u32, Option<Part>)>,
    fades: Vec<(u32, Option<Part>, Tween)>,
}

impl Hover {
    fn change(&mut self, id: u32, active: Option<(u32, Option<Part>)>, now: Instant, seconds: f32) {
        self.current = active;
        let over = active.filter(|(i, _)| *i == id);
        self.fades.retain(|(_, _, f)| f.to > 0.0 || f.phase(now) < 1.0);
        for (i, key, fade) in &mut self.fades {
            if *i == id && !over.is_some_and(|(_, p)| targets(p).any(|k| k == *key)) {
                fade.retarget(0.0, now, seconds);
            }
        }
        if let Some((_, part)) = over {
            for key in targets(part) {
                if let Some((_, _, fade)) = self.fades.iter_mut().find(|(i, k, _)| *i == id && *k == key) {
                    fade.retarget(1.0, now, seconds);
                } else {
                    self.fades.push((id, key, Tween::new(0.0, 1.0, now, seconds)));
                }
            }
        }
    }

    fn amount(&self, id: u32, key: Option<Part>, now: impl FnOnce() -> Instant) -> f32 {
        self.fades.iter().find(|(i, k, _)| *i == id && *k == key).map_or(0.0, |(_, _, f)| f.at(now()))
    }

    pub fn forget(&mut self, id: u32) {
        self.fades.retain(|(i, _, _)| *i != id);
        if self.current.is_some_and(|(i, _)| i == id) {
            self.current = None;
        }
    }
}

/// The part of `r` in `view`'s height (None: it is scrolled away).
pub(super) fn in_view(r: Rect, view: Rect) -> Option<Rect> {
    let (top, bottom) = (r.y.max(view.y), r.bottom().min(view.bottom()));
    (bottom > top).then(|| Rect::new(r.x, top, r.w, bottom - top))
}

/// Where a list of rows this high comes to rest, a row a notch, in `room`: each row at the top in
/// turn, and at last the end of the list at the bottom, with no room left empty.
pub(super) fn list_stops(rows: impl Iterator<Item = f32> + Clone, room: f32) -> Vec<f32> {
    let end = (rows.clone().sum::<f32>() - room).max(0.0);
    // (An end less than a hair out of view is in view.)
    let end = if end < 1.0 { 0.0 } else { end };
    let mut v = vec![0.0];
    let mut at = 0.0;
    for h in rows {
        at += h;
        if at >= end - 0.5 {
            break;
        }
        v.push(at);
    }
    if end > 0.0 {
        v.push(end);
    }
    v
}

/// Where a list shows, and how it ends there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ends {
    pub view: Rect,
    /// The fade over a row cut off at the top, and at the bottom (0: the rows end with the view).
    pub top: f32,
    pub bottom: f32,
}

/// How a list whose rows are drawn at `rows` ends in `view`: a row that only partly fits is there,
/// as much of it as fits, fading at the edge. Not a sliver of one with nothing to see in it.
pub(super) fn list_ends(rows: impl Iterator<Item = Rect>, view: Rect) -> Ends {
    // (`seen` of a row with `hidden` more: how far the edge moves in over a sliver, and the fade.)
    let end = |hidden: f32, seen: f32| {
        if hidden <= 0.5 || seen <= 0.0 {
            return (0.0, 0.0);
        }
        let gone = seen * (1.0 - ((seen / (seen + hidden) - SLIVER) / 0.1).clamp(0.0, 1.0));
        (gone, if gone >= seen { 0.0 } else { hidden.min((seen - gone) / 2.0).min(14.0) })
    };
    let ((mut ti, mut t), (mut bi, mut b)) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    for r in rows {
        let (i, f) = end(view.y - r.y, r.bottom() - view.y);
        (ti, t) = (ti.max(i), t.max(f));
        let (i, f) = end(r.bottom() - view.bottom(), view.bottom() - r.y);
        (bi, b) = (bi.max(i), b.max(f));
    }
    Ends { view: Rect::new(view.x, view.y + ti, view.w, (view.h - ti - bi).max(0.0)), top: t, bottom: b }
}

/// This much of a row at an edge has nothing to see in it: rows begin and end with some room.
const SLIVER: f32 = 0.36;

/// What scrolls in a widget (its list, its text): one `Glide` each, in DIPs.
impl App {
    /// How long a scroll takes: no time with "Smooth scrolling" off.
    pub(crate) fn scroll_s(&self) -> f32 {
        if self.settings.extras.smooth_scroll { SCROLL_S } else { 0.0 }
    }

    /// How far widget `id` is scrolled as drawn now, `max` at most.
    pub(super) fn scrolled(&self, id: u32, max: f32) -> f32 {
        self.wid.scroll.get(&id).map_or(0.0, Glide::shown).clamp(0.0, max.max(0.0))
    }

    /// Where it scrolls to.
    pub(super) fn scrolled_to(&self, id: u32, max: f32) -> f32 {
        self.wid.scroll.get(&id).map_or(0.0, Glide::to).clamp(0.0, max.max(0.0))
    }

    /// Scroll it to `to`.
    pub(super) fn scroll_widget(&mut self, id: u32, to: f32) {
        let s = self.scroll_s();
        self.wid.scroll.entry(id).or_default().go(to, s);
        if s > 0.0 {
            self.anim_start(id, "scroll", s);
        }
        self.widget_redraw();
    }

    /// The wheel over a list of rows (`list_stops`): a row a notch, on to where one begins; part of
    /// a notch (a touchpad), part of `row`. False: it can't go that way.
    pub(super) fn wheel_rows(&mut self, id: u32, notches: f32, stops: &[f32], row: f32) -> bool {
        let max = stops.last().copied().unwrap_or(0.0);
        let at = self.scrolled_to(id, max);
        let by = if notches.fract() == 0.0 {
            let i = if notches > 0.0 { stops.partition_point(|s| *s <= at + 0.5) as f32 - 1.0 } else { stops.partition_point(|s| *s < at - 0.5) as f32 };
            stops[(i + notches).clamp(0.0, (stops.len() - 1) as f32) as usize] - at
        } else {
            notches * row
        };
        self.wheel_widget(id, by, max)
    }

    /// The wheel over it: `by` further down (up: less than 0). False: it can't go that way.
    pub(super) fn wheel_widget(&mut self, id: u32, by: f32, max: f32) -> bool {
        let at = self.scrolled_to(id, max);
        let to = (at + by).clamp(0.0, max.max(0.0));
        let goes = (to - at).abs() > 0.01;
        if goes {
            self.scroll_widget(id, to);
        }
        goes
    }

    /// Before a frame: what scrolls comes under a pointer that rests.
    pub(crate) fn widgets_before_frame(&mut self) {
        let moving = self.wid.scroll.values().any(Glide::moving);
        // (Once more when it has stopped.)
        if (moving || self.wid.scroll_moved) && self.wid.press.is_none() && self.pointer_over_us() {
            let p = self.cursor_dip();
            self.update_widget_hover_at(p);
        }
        self.wid.scroll_moved = moving;
    }

    pub(super) fn set_widget_hover(&mut self, next: Option<(u32, Option<Part>)>) {
        let old = self.wid.hover.current;
        if old == next {
            return;
        }
        let tip = |a: &App, on: Option<(u32, Option<Part>)>| on.and_then(|(id, part)| a.widget_tip(id, part?));
        let (was, is) = (tip(self, old), tip(self, next));
        if was != is {
            self.tip_later(is.is_some());
        }
        let now = Instant::now();
        let leaving = old.filter(|(id, _)| next.is_none_or(|(n, _)| n != *id));
        for (id, _) in leaving.into_iter().chain(next) {
            let duration = match self.widget_by_id(id).filter(|w| self.moves(w)) {
                Some(w) if w.kind == "notes" => crate::app::HDR_ROOM_S,
                Some(_) => HOVER_S,
                None => 0.0,
            };
            self.wid.hover.change(id, next, now, duration);
            if duration > 0.0 {
                self.anim_start(id, "hover", duration);
            }
        }
        self.invalidate_local();
        // (A weather background that plays only while it is pointed at starts and stops with it.)
        let plays = |id: u32| self.widget_by_id(id).is_some_and(|w| self.weather_card_colors(w) && self.moves(w) && self.weather_art_moves(w));
        if leaving.into_iter().chain(next).any(|(id, _)| plays(id)) {
            self.widget_tick();
        }
    }

    pub(super) fn hover_alpha(&self, id: u32) -> f32 {
        if self.paint_inactive { 0.0 } else { self.wid.hover.amount(id, None, Instant::now) }
    }

    pub(super) fn widget_hot(&self, id: u32, part: Part) -> f32 {
        if self.paint_inactive { 0.0 } else { self.wid.hover.amount(id, Some(part), Instant::now) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reduced_motion_and_leaving_a_pin_update_the_whole_row_immediately() {
        let mut h = Hover::default();
        let now = Instant::now();
        let pin = Some(Part::Clip(10, true));
        let row = Some(Part::Clip(10, false));
        h.change(1, Some((1, pin)), now, 0.0);
        for key in [None, pin, row] {
            assert_eq!(h.amount(1, key, || now), 1.0);
        }
        h.change(1, Some((1, row)), now, 0.0);
        assert_eq!(h.amount(1, pin, || now), 0.0);
        assert_eq!(h.amount(1, row, || now), 1.0);
        h.change(1, Some((2, None)), now, 0.0);
        assert_eq!(h.amount(1, None, || now), 0.0);
        h.change(2, Some((2, None)), now, 0.0);
        h.forget(2);
        assert!(h.current.is_none());
        assert!(h.fades.is_empty());
    }

    #[test]
    fn reversing_and_crossing_between_controls_preserves_the_current_frame() {
        let mut h = Hover::default();
        let at = Instant::now();
        let mid = at + Duration::from_millis(55);
        let end = mid + Duration::from_millis(150);
        let check = Some(Part::Check(4));
        let row = Some(Part::Row(4));
        h.change(1, Some((1, check)), at, HOVER_S);
        let a = h.amount(1, check, || mid);
        assert!(a > 0.0 && a < 1.0);
        h.change(1, Some((1, row)), mid, HOVER_S);
        assert_eq!(h.amount(1, check, || mid), a);
        assert_eq!(h.amount(1, row, || mid), a);
        assert_eq!(h.amount(1, check, || end), 0.0);
        assert_eq!(h.amount(1, row, || end), 1.0);
        assert_eq!(h.amount(1, None, || end), 1.0);
        assert_eq!(h.amount(2, row, || end), 0.0);
        h.change(1, None, end, 0.0);
        assert_eq!(h.amount(1, row, || end), 0.0);
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;

    #[test]
    fn a_list_rests_at_its_rows_and_ends_at_the_bottom() {
        let rows = |v: &[f32], room| list_stops(v.iter().copied(), room);
        assert_eq!(rows(&[30.0; 3], 100.0), [0.0]);
        assert_eq!(rows(&[30.0; 5], 100.0), [0.0, 30.0, 50.0]);
        assert_eq!(rows(&[28.0, 28.0, 48.0, 28.0], 60.0), [0.0, 28.0, 56.0, 72.0]);
        assert_eq!(rows(&[], 100.0), [0.0]);
        // As good as in view: nothing to scroll.
        assert_eq!(rows(&[25.2; 4], 100.0), [0.0]);
    }

    #[test]
    fn a_row_that_partly_fits_is_there() {
        let view = Rect::new(0.0, 40.0, 100.0, 116.0);
        let rows = |off: f32| [28.0f32, 28.0, 28.0, 48.0].into_iter().scan(40.0 - off, |y, h| { let r = Rect::new(0.0, *y, 100.0, h - 2.0); *y += h; Some(r) });
        // The picture at the bottom has 32 of its 46: all of the view is used, its edge fades.
        let e = list_ends(rows(0.0), view);
        assert_eq!((e.view, e.top), (view, 0.0));
        assert!(e.bottom > 5.0);
        // At the end it is whole, and the row cut off at the top fades there.
        let e = list_ends(rows(14.0), view);
        assert_eq!(e.bottom, 0.0);
        // Nearly half of a line of text is there.
        let e = list_ends([Rect::new(0.0, 144.0, 100.0, 26.0)].into_iter(), view);
        assert!(e.view == view && e.bottom > 0.0);
        // A sliver is no row; the room it had is left out, and nothing fades.
        let e = list_ends([Rect::new(0.0, 146.0, 100.0, 34.0)].into_iter(), view);
        assert_eq!((e.view.bottom(), e.bottom), (146.0, 0.0));
        // Nothing jumps as it scrolls: a DIP further, the edge and the fade move a few at most.
        let mut was = list_ends(rows(0.0), view);
        for k in 1..=720 {
            let e = list_ends(rows(k as f32 / 10.0), view);
            for (a, b) in [(e.view.y, was.view.y), (e.view.bottom(), was.view.bottom()), (e.top, was.top), (e.bottom, was.bottom)] {
                assert!((a - b).abs() < 6.0, "{k}: {a} {b}");
            }
            was = e;
        }
    }
}
