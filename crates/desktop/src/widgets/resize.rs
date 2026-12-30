//! Resizing a widget by its edges, as a box is: the widget steps through its sizes (small,
//! medium, large) as the pointer goes, the side across from the one held staying put, and each
//! step glides there. Sidebar widgets reflow with the other widgets in the strip.

use crate::beat::Gone;
use super::sidebar::side_fits;
use super::{analog, dims, size_of, Press};
use crate::app::{ease_out, lerp_rect, App, Hit, SIZE_GLIDE_S};
use deskboxes_core::*;

/// How far in from a widget's edge the pointer takes the edge.
const EDGE_IN: f32 = 6.0;
/// And how far out.
const EDGE_OUT: f32 = 3.0;

/// The edges being dragged (left, top, right, bottom) and the widget as it was.
#[derive(Clone)]
pub struct Resize {
    pub edges: (bool, bool, bool, bool),
    pub orig: Rect,
    pub orig_size: String,
    side_scroll: Option<f32>,
}

impl App {
    /// The widget edge under `p`: the widget and which edges (left, top, right, bottom).
    pub fn widget_edge_at(&self, p: Pt) -> Option<(u32, (bool, bool, bool, bool))> {
        if !self.settings.show_icons || self.settings.lock_all {
            return None;
        }
        let side = self.side_covers(p);
        let widgets = if side {
            if !self.side_panel().is_some_and(|panel| panel.inflate(-1.0).contains(p)) {
                return None;
            }
            &self.layout.sidebar.widgets
        } else if self.is_above()
            || !matches!(self.hit_test(p), Hit::Empty | Hit::Item { in_box: None, .. })
        {
            return None;
        } else {
            &self.layout.widgets
        };
        for w in widgets.iter().rev() {
            if !side && self.widget_tuck_alpha(w) < 0.5 {
                continue;
            }
            let at = self.widget_rect(w);
            if !at.inflate(EDGE_OUT).contains(p) {
                continue;
            }
            if w.locked && !side {
                return None;
            }
            let l = p.x < at.x + EDGE_IN;
            let t = p.y < at.y + EDGE_IN;
            let r = p.x > at.right() - EDGE_IN;
            let b = p.y > at.bottom() - EDGE_IN;
            if !(l || t || r || b) {
                // (Inside it, off its edges: the widget itself, not one under it.)
                return None;
            }
            // A round clock: only where its edge is (the middle of each side).
            if analog(w) {
                let (dx, dy) = (p.x - (at.x + at.w / 2.0), p.y - (at.y + at.h / 2.0));
                let d = (dx * dx + dy * dy).sqrt();
                if (d - at.w / 2.0).abs() > EDGE_IN + EDGE_OUT {
                    continue;
                }
            }
            return Some((w.id, (l, t, r, b)));
        }
        None
    }

    /// A press on a widget's edge: resizing it starts.
    pub(super) fn widget_resize_start(&mut self, id: u32, edges: (bool, bool, bool, bool), p: Pt) -> bool {
        let Some(w) = self.widget_by_id(id).cloned() else { return false };
        let at = self.widget_rect(&w);
        let side_scroll = self.in_sidebar(id).then_some(self.wid.side.scroll);
        self.end_rename(true);
        self.sel.clear();
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.hwnd));
            windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.hwnd);
        }
        self.wid.press = Some(Press {
            id,
            grab: Pt { x: p.x - at.x, y: p.y - at.y },
            start: p,
            rect: at,
            part: None,
            on: Rect::default(),
            scrub_x: None,
            slid: false,
            moving: None,
            resize: Some(Resize { edges, orig: w.rect, orig_size: w.size, side_scroll }),
            task: None,
        });
        true
    }

    /// The pointer moved while an edge is held: the size nearest to where the edge is now.
    pub(super) fn widget_resize_move(&mut self, p: Pt) {
        let Some(pr) = self.wid.press.as_ref() else { return };
        let Some(rz) = pr.resize.clone() else { return };
        let id = pr.id;
        let (dx, dy) = (p.x - pr.start.x, p.y - pr.start.y);
        let (l, t, r, b) = rz.edges;
        let o = rz.orig;
        // Where the held edges are now.
        let want_w = if l { o.w - dx } else if r { o.w + dx } else { o.w };
        let want_h = if t { o.h - dy } else if b { o.h + dy } else { o.h };
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        let side = rz.side_scroll.is_some();
        let mut best = None;
        let mut probe = w.clone();
        for s in ["s", "m", "l"] {
            probe.size = s.into();
            let (sw, sh) = dims(&probe);
            if side && !side_fits(sw) {
                continue;
            }
            let (dw, dh) = ((sw - want_w).abs(), (sh - want_h).abs());
            // If two sizes share an edge, prefer the one closest on the other axis.
            let distance = match (l || r, t || b) {
                (true, true) => (dw + dh, 0.0),
                (true, false) => (dw, dh),
                _ => (dh, dw),
            };
            if best.is_none_or(|(d, _, _)| distance < d) {
                best = Some((distance, s, (sw, sh)));
            }
        }
        let Some((_, s, (sw, sh))) = best else { return };
        if s == size_of(&w) {
            return;
        }
        let size = if (sw, sh) == (o.w, o.h) { rz.orig_size } else { s.into() };
        if side {
            if let Some(lw) = self.layout.widget_mut(id) {
                lw.size = size;
            }
            self.side_relayout();
        } else {
            // The side across from the one held stays where it was.
            let x = if l { o.right() - sw } else { o.x };
            let y = if t { o.bottom() - sh } else { o.y };
            let to = Rect::new(x, y, sw, sh).clamp_into(&self.room());
            self.wid.glide = Some((id, self.widget_rect(&w), crate::beat::now()));
            let Some(lw) = self.layout.widget_mut(id) else { return };
            lw.size = size;
            lw.rect = to;
            self.update_preview();
        }
        log::info!("widget {id} resized to {s}");
        crate::anim::set(true);
        self.invalidate();
    }

    pub(super) fn widget_resize_restore(&mut self, id: u32, rz: Resize) {
        if let Some(w) = self.layout.widget_mut(id) {
            w.size = rz.orig_size;
            w.rect = rz.orig;
        }
        if let Some(scroll) = rz.side_scroll {
            if scroll != self.wid.side.scroll {
                self.side_glide_to(scroll);
            }
            self.side_relayout();
        }
    }

    /// The edge let go: the size it has now is kept (one undo step).
    pub(super) fn widget_resize_end(&mut self, pr: Press) {
        let Some(rz) = pr.resize else { return };
        let id = pr.id;
        let Some((size, rect)) = self.widget_by_id(id).map(|w| (w.size.clone(), w.rect)) else { return };
        self.preview_loose = None;
        let side = rz.side_scroll.is_some();
        let changed = size != rz.orig_size || (!side && rect != rz.orig);
        // Record the change against the layout before the drag, including the sidebar's reflow.
        self.widget_resize_restore(id, rz);
        if !changed {
            self.invalidate();
            return;
        }
        self.change_layout(|l, _| {
            if let Some(w) = l.widget_mut(id) {
                w.size = size;
                if !side {
                    w.rect = rect;
                }
            }
        });
        self.widget_changed();
        self.invalidate();
    }

    /// Where a widget is drawn while it glides to a new size, and how far it has got (1: there).
    pub(super) fn widget_glide(&self, w: &Widget, to: Rect) -> (Rect, f32) {
        match self.wid.glide {
            Some((id, from, t0)) if id == w.id => {
                let t = ease_out(t0.gone() / SIZE_GLIDE_S);
                (lerp_rect(from, to, t), t)
            }
            _ => (to, 1.0),
        }
    }

    pub(super) fn widget_gliding(&self) -> bool {
        self.wid.glide.map(|(_, _, t0)| t0.gone() < SIZE_GLIDE_S).unwrap_or(false)
    }
}
