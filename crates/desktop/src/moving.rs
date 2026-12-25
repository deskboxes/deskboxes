//! What is being dragged over the desktop (a box, a widget, the search field, a widget carried out
//! of the gallery): all of them line up the same way (`deskboxes_core::snap`), ease onto a line
//! instead of jumping, and show the lines they are on. Nothing has snapping of its own.

use crate::app::{accent, ease_out, header_h, App, Drag};
use deskboxes_core::snap::{Guide, Scene};
use deskboxes_core::*;
use deskboxes_render::{self as r, Dc};
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};

/// Gliding the last few DIPs when a line catches it (or lets it go), s.
const SNAP_GLIDE_S: f32 = 0.09;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Moved {
    #[default]
    Nothing,
    Box(u32),
    Widget(u32),
    Search,
    /// A widget carried out of the gallery: its outline.
    Tile,
}

/// The thing dragged last, and how it lines up.
#[derive(Default)]
pub struct Moving {
    who: Moved,
    ease: SnapEase,
    /// Where a line holds it (each axis), as of the last move.
    held: [Option<f32>; 2],
    /// The lines it is on.
    guides: Vec<Guide>,
}

/// Easing onto a line instead of jumping the last few DIPs: the snap's correction of the last
/// move, where snapping put it last, and the offset it was drawn at (from where it now is) when
/// the glide started.
#[derive(Default)]
struct SnapEase {
    delta: Pt,
    last: Option<Rect>,
    glide: Option<(Pt, Instant)>,
}

impl SnapEase {
    /// The pointer took it to `raw` and snapping to `snapped`: a new correction glides in. Not
    /// while it stays where snapping put it (each axis): it would follow the pointer a DIP or two,
    /// then glide back, at every move.
    fn follow(&mut self, raw: Rect, snapped: Rect) {
        let delta = Pt { x: snapped.x - raw.x, y: snapped.y - raw.y };
        let moved = |now: f32, was: Option<f32>| was.is_none_or(|w| (now - w).abs() > 0.5);
        let gx = (delta.x - self.delta.x).abs() > 0.5 && moved(snapped.x, self.last.map(|l| l.x));
        let gy = (delta.y - self.delta.y).abs() > 0.5 && moved(snapped.y, self.last.map(|l| l.y));
        if gx || gy {
            let now = self.offset();
            let step = |g: bool, was: f32, is: f32| if g { was - is } else { 0.0 };
            self.glide = Some((Pt { x: now.x + step(gx, self.delta.x, delta.x), y: now.y + step(gy, self.delta.y, delta.y) }, Instant::now()));
            crate::anim::set(true);
        }
        self.delta = delta;
        self.last = Some(snapped);
    }

    /// Where it is drawn relative to where it is (gliding to 0).
    fn offset(&self) -> Pt {
        match self.glide {
            Some((from, t0)) => {
                let k = 1.0 - ease_out((t0.elapsed().as_secs_f32() / SNAP_GLIDE_S).min(1.0));
                Pt { x: from.x * k, y: from.y * k }
            }
            None => Pt { x: 0.0, y: 0.0 },
        }
    }

    fn animating(&self) -> bool {
        self.glide.is_some_and(|(_, t0)| t0.elapsed().as_secs_f32() < SNAP_GLIDE_S)
    }
}

impl Moving {
    /// Where `who` is drawn relative to where it is (easing onto a line, or off it).
    pub fn offset(&self, who: Moved) -> Pt {
        if self.who == who {
            self.ease.offset()
        } else {
            Pt { x: 0.0, y: 0.0 }
        }
    }

    pub fn animating(&self) -> bool {
        self.ease.animating()
    }

    /// It is where it is: no easing left.
    pub fn settle(&mut self) {
        *self = Moving::default();
    }
}

impl App {
    /// A drag of `who` starts.
    pub fn move_start(&mut self, who: Moved) {
        self.moving = Moving { who, ..Default::default() };
    }

    /// The pointer took `who` to `raw`: where it goes. Onto a line close by, unless Shift is held
    /// or snapping is off in Settings; always where it may be.
    pub fn move_to(&mut self, who: Moved, raw: Rect) -> Rect {
        if self.moving.who != who {
            self.move_start(who);
        }
        let free = !self.snapping();
        let scene = self.snap_scene(who);
        let (r, on) = if free { (raw, [false, false]) } else { scene.snap(&raw, self.moving.held) };
        self.moving.held = [on[0].then_some(r.x), on[1].then_some(r.y)];
        let r = if who == Moved::Search { self.pill_rect_at(Pt { x: r.x + r.w / 2.0, y: r.y + r.h / 2.0 }, r.w) } else { r.clamp_into(&scene.bounds) };
        self.moving.guides = if free { vec![] } else { scene.guides(&r) };
        self.moving.ease.follow(raw, r);
        r
    }

    /// The pointer took `who` to `raw`, and it stays right there (over the sidebar, to go in).
    pub fn move_freely(&mut self, who: Moved, raw: Rect) -> Rect {
        if self.moving.who != who {
            self.move_start(who);
        }
        self.moving.held = [None, None];
        self.moving.guides.clear();
        self.moving.ease.follow(raw, raw);
        raw
    }

    /// The lines the thing being dragged shows now.
    #[cfg(all(debug_assertions, feature = "settings-check"))]
    pub fn guides_shown(&self) -> Vec<Guide> {
        self.dragged().filter(|(who, _)| *who == self.moving.who).map(|_| self.moving.guides.clone()).unwrap_or_default()
    }

    /// Whether what is moved or resized snaps now. (The key as it is, not as our messages have it:
    /// a widget carried out of the gallery has the keyboard over there.)
    pub fn snapping(&self) -> bool {
        self.settings.extras.snap && unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000 == 0
    }

    /// Everything `who` can line up with, as it is seen now.
    fn snap_scene(&self, who: Moved) -> Scene {
        let mut others: Vec<Rect> = self.layout.boxes.iter().filter(|b| who != Moved::Box(b.id) && !self.is_tucked(Some(b))).map(|b| self.rest_rect(b)).collect();
        // (Boxes above windows: the desktop's widgets are not there.)
        if !self.is_above() {
            others.extend(self.layout.widgets.iter().filter(|w| who != Moved::Widget(w.id)).map(|w| self.widget_rest(w)));
        }
        if who != Moved::Search && self.pill_shown() {
            others.push(self.pill_rect());
        }
        let search = who == Moved::Search;
        Scene {
            bounds: if search { self.work } else { self.room() },
            flush: !search,
            screen: self.work,
            others,
            grid: matches!(who, Moved::Box(_)).then_some(self.grid),
            scale: self.scale,
        }
    }

    /// A box as it is seen once at rest: its title alone while it is rolled up.
    fn rest_rect(&self, b: &BoxModel) -> Rect {
        if self.want_open(b) {
            return b.rect;
        }
        let d = self.dock(b);
        let h = header_h().min(b.rect.h);
        let y = if d.bottom && !d.top { b.rect.bottom() - h } else { b.rect.y };
        Rect::new(b.rect.x, y, b.rect.w, h)
    }

    /// What is being dragged right now to be put down on the page, and where it is drawn. (Not a
    /// box over another's title, about to become its tab, nor a widget going into the sidebar.)
    pub(crate) fn dragged(&self) -> Option<(Moved, Rect)> {
        if let Some(at) = self.gallery_tile() {
            return Some((Moved::Tile, at));
        }
        if let Some((id, at)) = self.widget_carried() {
            return Some((Moved::Widget(id), at));
        }
        match &self.drag {
            Drag::MoveBox { id, cur, .. } => {
                let joins = self.settings.tabs.combine && !self.locks_of(*id).tabs && self.header_target(*id, *cur).is_some();
                self.box_by_id(*id).filter(|_| !joins).map(|b| (Moved::Box(*id), self.shown_rect(b)))
            }
            Drag::Pill { preview: Some(_), .. } => Some((Moved::Search, self.pill_rect())),
            _ => None,
        }
    }

    /// The lines what is dragged is on, across the screen but not over it.
    pub fn paint_guides(&self, dc: &Dc) -> r::R<()> {
        if self.moving.guides.is_empty() {
            return Ok(());
        }
        let Some((_, at)) = self.dragged().filter(|(who, _)| *who == self.moving.who) else { return Ok(()) };
        let k = self.work;
        let (ar, ag, ab) = accent();
        let line = r::rgba(ar, ag, ab, 0.95);
        // (A faint edge in the other tone: the accent alone is lost on a wallpaper like it.)
        let edge = if ar as u32 * 3 + ag as u32 * 6 + ab as u32 > 1500 { r::rgba(0, 0, 0, 0.28) } else { r::rgba(255, 255, 255, 0.34) };
        let px = 1.0 / self.scale;
        let w = (1.5 * self.scale).round().max(1.0) * px;
        for g in &self.moving.guides {
            let (v, lo, hi, a, b, from, to) = match *g {
                Guide::V(x) => (x, k.x, k.right() - w, at.x, at.right(), at.y, at.bottom()),
                Guide::H(y) => (y, k.y, k.bottom() - w, at.y, at.bottom(), at.x, at.right()),
            };
            // (On whole pixels, and all of it on the screen at its edges.)
            let v0 = (((v - w / 2.0) * self.scale).round() * px).clamp(lo, hi.max(lo));
            let across = v0 + w > a + 1.0 && v0 < b - 1.0;
            let (s, e) = if matches!(g, Guide::V(_)) { (k.y, k.bottom()) } else { (k.x, k.right()) };
            let runs = if across { [(s, from), (to, e)] } else { [(s, e), (0.0, 0.0)] };
            for (s, e) in runs.into_iter().filter(|(s, e)| e - s > 0.5) {
                let bar = |v: f32, t: f32| if matches!(g, Guide::V(_)) { r::rect(v, s, t, e - s) } else { r::rect(s, v, e - s, t) };
                r::fill_rect(dc, bar(v0 - px, w + 2.0 * px), edge)?;
                r::fill_rect(dc, bar(v0, w), line)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snap_starts_where_the_pointer_had_it_and_eases_in() {
        let mut s = SnapEase::default();
        // Pulled 6 DIPs right onto an edge: drawn where the pointer had it first.
        s.follow(Rect::new(100.0, 50.0, 80.0, 30.0), Rect::new(106.0, 50.0, 80.0, 30.0));
        let o = s.offset();
        assert!((o.x + 6.0).abs() < 0.3 && o.y.abs() < 0.01, "{o:?}");
        assert!(s.animating());
        // The same correction on the next move: no new glide.
        let before = s.glide.map(|(_, t0)| t0);
        s.follow(Rect::new(101.0, 52.0, 80.0, 30.0), Rect::new(107.0, 52.0, 80.0, 30.0));
        assert_eq!(before, s.glide.map(|(_, t0)| t0));
        std::thread::sleep(std::time::Duration::from_secs_f32(SNAP_GLIDE_S + 0.02));
        assert!(!s.animating());
        assert_eq!(s.offset(), Pt { x: 0.0, y: 0.0 });
    }

    #[test]
    fn held_at_a_snap_it_does_not_follow_the_pointer_and_glide_back() {
        let mut s = SnapEase::default();
        s.follow(Rect::new(100.0, 50.0, 80.0, 30.0), Rect::new(106.0, 50.0, 80.0, 30.0));
        std::thread::sleep(std::time::Duration::from_secs_f32(SNAP_GLIDE_S + 0.02));
        // The pointer moves a DIP or two; snapping keeps it on the same line: no glide.
        s.follow(Rect::new(102.0, 50.0, 80.0, 30.0), Rect::new(106.0, 50.0, 80.0, 30.0));
        assert!(!s.animating());
        assert_eq!(s.offset(), Pt { x: 0.0, y: 0.0 });
    }
}
