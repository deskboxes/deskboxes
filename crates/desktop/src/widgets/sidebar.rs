//! The widget sidebar (`Sidebar` in the layout; Settings › Widgets, its own menu): a strip of the
//! boxes' glass at the left or right edge of one screen, holding widgets top to bottom (two small
//! ones side by side), the same on every desktop page.
//!
//! Always visible, it keeps its strip: boxes and widgets under it move beside it and icons to
//! free cells (`layout::make_room`, `RollCtx::keep_out`, back once it is gone), and they keep out
//! of it (`App::room`). Rolled up, it is a small glass tab at the edge with an arrow: pointing
//! at it (or clicking it, as chosen) slides the sidebar out over everything on the desktop;
//! pointing away (or a click outside it, Esc) slides it back. With the boxes above windows it
//! comes up rolled up, always (it would cover the windows), or not at all (`AboveSettings`).
//!
//! Its widgets are widgets like the desktop's: drawn, clicked and changed the same way, only
//! laid out here (each one's rect: where it was last laid out). One carried onto the sidebar, or
//! to its edge while rolled up, goes in; one carried off it goes onto the desktop. While one is
//! carried over it the others make way where it would go, and close up behind one carried out;
//! each glides to its place (`side_pos`).

use super::{dims, Bg, Look, KINDS};
use crate::app::{ease_out, lerp_rect, widget_default_radius, App, Drag, Hit, SCROLL_S};
use crate::scrollbar::{Bar, Track, ZONE_W};
use deskboxes_core::*;
use deskboxes_render as r;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::gfx::{self, rf};
type Dc = deskboxes_render::Dc;

pub const T_SIDEBAR: usize = 63;
/// Its width: a medium widget (or two small ones) and room around it.
const SIDE_W: f32 = 392.0;
/// The widgets' column.
const INNER: f32 = 344.0;
/// The glass's inset from the screen's edges, and the widgets' from the glass's (all around, as
/// between them).
/// Room around its glass, and between its widgets (Settings: "margin", "gap").
const MARGIN: f32 = 8.0;
const PAD: f32 = 16.0;
const GAP: f32 = 16.0;
const SLIDE_S: f32 = crate::pace::LARGE;
/// The tab of a rolled-up one: how far it shows from the edge, how tall, how round.
const TAB_W: f32 = 22.0;
const TAB_H: f32 = 84.0;
const TAB_R: f32 = 12.0;
/// How far from the screen's edge a widget carried there opens it.
const REACH: f32 = 14.0;
/// A widget making way, or going into its place.
const GLIDE_S: f32 = crate::pace::NORMAL;
/// Pointing at the handle this long opens it; pointing away this long rolls it back.
const OPEN_MS: u64 = 140;
const CLOSE_MS: u64 = 450;
const HOT_S: f32 = crate::pace::QUICK;
/// How far a notch of the wheel scrolls it (half a small widget).
const NOTCH: f32 = 90.0;
/// The wheel turned again this soon keeps scrolling what it scrolled.
const WHEEL_S: f32 = 0.4;

#[derive(Default)]
pub struct SideState {
    /// Rolled out (a rolled-up one), and since when it slides.
    pub open: bool,
    pub t0: Option<Instant>,
    /// Scrolled down by (DIPs), and how tall its widgets are in all.
    pub scroll: f32,
    pub content_h: f32,
    /// Gliding to `scroll`: where it was drawn, since.
    scroll_from: Option<(f32, Instant)>,
    /// What the wheel scrolls (a long note in it, or None: the sidebar), and when it last turned.
    wheel: Option<(Option<u32>, Instant)>,
    /// The handle pointed at (since), and the one left (since): it brightens.
    hot: Option<Instant>,
    cold: Option<Instant>,
    point_since: Option<Instant>,
    away_since: Option<Instant>,
    /// Kept out while Settings customizes one of its widgets: since when, and whether Settings
    /// has been in front since.
    hold: Option<(Instant, isize)>,
    /// While a widget is carried: where its widgets make way to (each one's rect, scrolled),
    /// and the place it would go in (before which of them).
    pub(super) preview: Option<Vec<(u32, Rect)>>,
    pub(super) slot: Option<usize>,
    /// Each widget gliding to its place (not scrolled): from, to, since.
    glide: RefCell<HashMap<u32, (Rect, Rect, Instant)>>,
}

pub(super) fn side_fits(width: f32) -> bool {
    width <= INNER + 0.5
}

/// A widget's size in the sidebar: its own, or medium if it is too wide.
fn fit_dims(w: &Widget) -> (f32, f32) {
    let d = dims(w);
    if side_fits(d.0) {
        return d;
    }
    let mut m = w.clone();
    m.size = "m".into();
    dims(&m)
}

/// What `t` of `ease_out` gives `e` (a slide turned around halfway goes on from there).
fn ease_out_inv(e: f32) -> f32 {
    1.0 - (1.0 - e.clamp(0.0, 1.0)).cbrt()
}

/// Among `others` widgets, where one held with its middle at `mid` goes: the place (`at`: where it
/// would be there) it is nearest to. (Not by whose middle it is past: a tall widget is past a low
/// one's before it has moved at all, and would have to leave the screen to get above it.)
fn nearest_place(others: usize, mid: Pt, at: impl Fn(usize) -> Option<Rect>) -> usize {
    let far = |r: Rect| (r.x + r.w / 2.0 - mid.x).hypot(r.y + r.h / 2.0 - mid.y);
    (0..=others).filter_map(|i| Some((i, far(at(i)?)))).min_by(|a, b| a.1.total_cmp(&b.1)).map_or(others, |(i, _)| i)
}

impl App {
    // ---------------------------------------------------------------- where it is

    /// The screen the sidebar is on: its own, else the main one.
    pub fn side_screen(&self) -> usize {
        let id = &self.layout.sidebar.screen;
        if id.is_empty() {
            return 0;
        }
        self.screens.iter().position(|s| &s.mon.id == id).unwrap_or(0)
    }

    /// The sidebar is on and on the screen in use.
    pub fn sidebar_here(&self) -> bool {
        self.layout.sidebar.on && self.settings.show_icons && (self.screens.len() <= 1 || self.side_screen() == self.cur)
    }

    /// It is here and shown (above windows: unless left out there).
    pub fn side_shown(&self) -> bool {
        self.sidebar_here() && (!self.is_above() || self.settings.above.sidebar)
    }

    /// It stays out (always visible; not above windows, where it is rolled up).
    fn side_stays(&self) -> bool {
        self.layout.sidebar.pinned && !self.is_above()
    }

    pub fn in_sidebar(&self, id: u32) -> bool {
        self.layout.sidebar.widgets.iter().any(|w| w.id == id)
    }

    /// The strip it takes, all the way out.
    fn side_strip(&self) -> Option<Rect> {
        if !self.sidebar_here() {
            return None;
        }
        let w = self.work;
        let sw = SIDE_W.min(w.w);
        let x = if self.layout.sidebar.left { w.x } else { w.right() - sw };
        Some(Rect::new(x, w.y, sw, w.h))
    }

    /// The strip an always-visible sidebar keeps for itself on this screen.
    pub fn side_keep_out(&self) -> Option<Rect> {
        self.side_strip().filter(|_| self.layout.sidebar.pinned)
    }

    /// Where boxes and widgets may go: the work area but an always-visible sidebar's strip.
    pub fn room(&self) -> Rect {
        let w = self.work;
        match self.side_keep_out() {
            Some(s) if self.layout.sidebar.left => Rect::new(s.right(), w.y, (w.right() - s.right()).max(1.0), w.h),
            Some(s) => Rect::new(w.x, w.y, (s.x - w.x).max(1.0), w.h),
            None => w,
        }
    }

    /// How far out it is: 1 all the way (always visible), 0 rolled up.
    pub fn side_out(&self) -> f32 {
        if !self.side_shown() {
            return 0.0;
        }
        if self.side_stays() {
            return 1.0;
        }
        let e = match self.wid.side.t0 {
            Some(t0) if crate::pages::windows_animates() => ease_out(t0.elapsed().as_secs_f32() / SLIDE_S),
            _ => 1.0,
        };
        if self.wid.side.open {
            e
        } else {
            1.0 - e
        }
    }

    /// How far toward its edge it (and each of its widgets) is moved now.
    pub fn side_dx(&self) -> f32 {
        let off = (1.0 - self.side_out()) * (SIDE_W + 24.0);
        if self.layout.sidebar.left {
            -off
        } else {
            off
        }
    }

    /// Its glass where it is drawn now (none: rolled up, or not here).
    pub(super) fn side_panel(&self) -> Option<Rect> {
        let s = self.side_strip()?;
        if self.side_out() <= 0.001 {
            return None;
        }
        Some(s.inflate(-self.side_margin()).offset(self.side_dx(), 0.0))
    }

    /// The sidebar is out at `p` and takes the pointer there (over the boxes and icons).
    pub fn side_covers(&self, p: Pt) -> bool {
        self.side_out() > 0.98 && (self.is_above() || self.tuck_alpha(None) > 0.5) && self.side_strip().is_some_and(|s| s.contains(p))
    }

    /// The tab of a rolled-up sidebar: the part of it that shows, from the screen's edge in.
    fn side_handle(&self) -> Option<Rect> {
        let s = &self.layout.sidebar;
        if !self.side_shown() || self.side_stays() {
            return None;
        }
        let w = self.work;
        let y = (w.y + (w.h - TAB_H) / 2.0).round();
        let x = if s.left { w.x } else { w.right() - TAB_W };
        Some(Rect::new(x, y, TAB_W, TAB_H))
    }

    /// Where pointing at (or clicking) the tab counts: around it, to the screen's edge.
    fn side_handle_zone(&self) -> Option<Rect> {
        let h = self.side_handle()?;
        Some(if self.layout.sidebar.left { Rect::new(h.x, h.y - 12.0, h.w + 10.0, h.h + 24.0) } else { Rect::new(h.x - 10.0, h.y - 12.0, h.w + 10.0, h.h + 24.0) })
    }

    /// The screen's edge it is at, all down it (a widget carried there opens it).
    fn side_edge_zone(&self) -> Option<Rect> {
        self.side_handle()?;
        let w = self.work;
        Some(if self.layout.sidebar.left { Rect::new(w.x, w.y, REACH, w.h) } else { Rect::new(w.right() - REACH, w.y, REACH, w.h) })
    }

    // ---------------------------------------------------------------- laying it out

    /// Its widgets laid out in it: top to bottom, two small ones side by side, scrolled down by
    /// `scroll` (each one's rect). One too wide for it takes its width (medium).
    pub fn side_relayout(&mut self) {
        let Some(strip) = self.side_strip() else { return };
        let panel = strip.inflate(-self.side_margin());
        for w in self.layout.sidebar.widgets.iter_mut() {
            if !side_fits(dims(w).0) {
                w.size = "m".into();
            }
        }
        let sizes: Vec<(f32, f32)> = self.layout.sidebar.widgets.iter().map(dims).collect();
        let (rects, content) = self.side_slots(&sizes);
        self.wid.side.content_h = content;
        let max = (content + 2.0 * PAD - panel.h).max(0.0);
        let s = self.wid.side.scroll.clamp(0.0, max);
        if s != self.wid.side.scroll {
            self.side_glide_to(s);
        }
        for (w, r) in self.layout.sidebar.widgets.iter_mut().zip(rects) {
            let r = r.offset(0.0, -s);
            if w.rect != r {
                w.rect = r;
            }
        }
        let side = &self.layout.sidebar.widgets;
        self.wid.side.glide.borrow_mut().retain(|id, _| side.iter().any(|w| w.id == *id));
    }

    /// Where widgets of these sizes go in it, in order (not scrolled), and how tall they are
    /// in all.
    fn side_slots(&self, sizes: &[(f32, f32)]) -> (Vec<Rect>, f32) {
        let Some(strip) = self.side_strip() else { return (Vec::new(), 0.0) };
        let panel = strip.inflate(-self.side_margin());
        let gap = self.side_gap();
        let x0 = panel.x + (panel.w - INNER) / 2.0;
        let top0 = panel.y + PAD;
        let mut top = top0;
        let mut half: Option<(f32, f32)> = None;
        let mut rects = Vec::with_capacity(sizes.len());
        for &(dw, dh) in sizes {
            if dw <= 164.5 {
                if let Some((ry, rh)) = half.take() {
                    rects.push(Rect::new(x0 + INNER - dw, ry, dw, dh));
                    top = ry + rh.max(dh) + gap;
                } else {
                    rects.push(Rect::new(x0, top, dw, dh));
                    half = Some((top, dh));
                    top += dh + gap;
                }
                continue;
            }
            half = None;
            rects.push(Rect::new(x0 + (INNER - dw) / 2.0, top, dw, dh));
            top += dh + gap;
        }
        let content = if rects.is_empty() { 0.0 } else { top - gap - top0 };
        (rects, content)
    }

    /// A widget `id` carried to `p` (drawn at `held`): the sidebar's widgets make way for it
    /// where it would go in, or close up behind one carried out of it.
    pub(super) fn side_carry(&mut self, id: u32, p: Pt, held: Rect) {
        let over = self.side_covers(p);
        if !over && !self.in_sidebar(id) {
            if self.wid.side.preview.take().is_some() {
                self.wid.side.slot = None;
                self.invalidate_local();
            }
            return;
        }
        let others: Vec<(u32, (f32, f32))> = self.layout.sidebar.widgets.iter().filter(|w| w.id != id).map(|w| (w.id, dims(w))).collect();
        let s = self.wid.side.scroll;
        let mut sizes: Vec<(f32, f32)> = others.iter().map(|o| o.1).collect();
        let mut slot = None;
        if over {
            // The place it is nearest to: where it would be drawn in each.
            let d = self.widget_by_id(id).map(fit_dims).unwrap_or((INNER, 164.0));
            let mid = Pt { x: held.x + held.w / 2.0, y: held.y + held.h / 2.0 + self.side_scroll_shown() };
            let i = nearest_place(sizes.len(), mid, |i| {
                let mut with = sizes.clone();
                with.insert(i, d);
                self.side_slots(&with).0.get(i).copied()
            });
            sizes.insert(i, d);
            slot = Some(i);
        }
        let (rects, _) = self.side_slots(&sizes);
        let mut v = Vec::with_capacity(others.len());
        let mut k = others.iter();
        for (j, r) in rects.into_iter().enumerate() {
            if Some(j) != slot {
                if let Some((oid, _)) = k.next() {
                    v.push((*oid, r.offset(0.0, -s)));
                }
            }
        }
        if self.wid.side.slot != slot || self.wid.side.preview.as_ref() != Some(&v) {
            self.wid.side.preview = Some(v);
            self.wid.side.slot = slot;
            crate::anim::set(true);
            self.invalidate_local();
        }
    }

    /// Where sidebar widget `id` is drawn on its way to `to` (scrolled, before sliding out):
    /// gliding there from where it was when its place changed.
    pub(super) fn side_pos(&self, id: u32, to: Rect) -> Rect {
        let s = self.wid.side.scroll;
        let to0 = to.offset(0.0, s);
        let mut g = self.wid.side.glide.borrow_mut();
        let now = Instant::now();
        let done = now.checked_sub(Duration::from_secs(1)).unwrap_or(now);
        let e = g.entry(id).or_insert((to0, to0, done));
        if e.1 != to0 {
            let cur = lerp_rect(e.0, e.1, ease_out(e.2.elapsed().as_secs_f32() / GLIDE_S));
            let far = (cur.x - to0.x).abs().max((cur.y - to0.y).abs()) > 900.0;
            *e = if far || !crate::pages::windows_animates() { (to0, to0, done) } else { (cur, to0, now) };
            crate::anim::set(true);
        }
        lerp_rect(e.0, e.1, ease_out(e.2.elapsed().as_secs_f32() / GLIDE_S)).offset(0.0, -s)
    }

    /// Where it is scrolled as drawn now.
    fn side_scroll_shown(&self) -> f32 {
        let to = self.wid.side.scroll;
        match self.wid.side.scroll_from {
            Some((from, t0)) if self.settings.extras.smooth_scroll => from + (to - from) * ease_out(t0.elapsed().as_secs_f32() / SCROLL_S),
            _ => to,
        }
    }

    /// How far its widgets are drawn from where they are laid out (it glides to where it is
    /// scrolled).
    pub(super) fn side_scroll_off(&self) -> f32 {
        self.wid.side.scroll - self.side_scroll_shown()
    }

    fn side_scrolling(&self) -> bool {
        self.wid.side.scroll_from.is_some_and(|(_, t0)| t0.elapsed().as_secs_f32() < SCROLL_S)
    }

    /// Scrolled to `s`, gliding there from where it is drawn now.
    pub(super) fn side_glide_to(&mut self, s: f32) {
        let from = self.side_scroll_shown();
        self.wid.side.scroll = s;
        self.wid.side.scroll_from = (self.settings.extras.smooth_scroll && (from - s).abs() > 0.5).then(|| (from, Instant::now()));
        if self.wid.side.scroll_from.is_some() {
            crate::anim::set(true);
        }
    }

    /// How far it scrolls: what does not fit.
    fn side_max_scroll(&self) -> f32 {
        let view = self.side_strip().map(|s| s.h - 2.0 * self.side_margin()).unwrap_or(0.0);
        (self.wid.side.content_h + 2.0 * PAD - view).max(0.0)
    }

    /// Scrolled to `s` (`glide`: gliding there; else at once, its bar held).
    pub fn side_scroll_set(&mut self, s: f32, glide: bool) {
        // (A text box open over one of its widgets would stay behind.)
        if self.wid.edit.as_ref().is_some_and(|e| self.layout.sidebar.widgets.iter().any(|w| w.id == e.id)) {
            self.widget_edit_close(true);
        }
        let s = s.clamp(0.0, self.side_max_scroll());
        if glide {
            self.side_glide_to(s);
        } else {
            self.wid.side.scroll = s;
            self.wid.side.scroll_from = None;
        }
        self.side_relayout();
        self.invalidate();
    }

    /// Before a frame: while it scrolls, the widgets come under a pointer that rests.
    pub fn side_before_frame(&mut self) {
        if self.side_scrolling() && !self.paint_inactive && matches!(self.drag, Drag::None) && self.pointer_over_us() {
            let p = self.cursor_dip();
            self.widget_move(p);
        }
    }

    /// Its scroll bar: along its outer edge (the screen's), grabbed as far as that edge.
    pub fn side_track(&self) -> Option<Track> {
        let (strip, max) = (self.side_strip()?, self.side_max_scroll());
        if max <= 1.0 || self.side_out() <= 0.001 {
            return None;
        }
        let panel = strip.inflate(-self.side_margin()).offset(self.side_dx(), 0.0);
        let left = self.layout.sidebar.left;
        let edge = if left { panel.x + 4.0 } else { panel.right() - 4.0 };
        let zone = if left { Rect::new(strip.x, panel.y, edge + ZONE_W - strip.x, panel.h) } else { Rect::new(edge - ZONE_W, panel.y, strip.right() - edge + ZONE_W, panel.h) };
        let inset = widget_default_radius();
        Some(Track { zone, y: panel.y + inset, h: (panel.h - 2.0 * inset).max(1.0), view: panel.h, max, s: self.side_scroll_shown(), edge, at_right: !left, glass: crate::app::widgets_glass() })
    }

    fn side_gliding(&self) -> bool {
        self.wid.side.glide.borrow().values().any(|(a, b, t0)| a != b && t0.elapsed().as_secs_f32() < GLIDE_S)
    }

    /// An always-visible sidebar's strip cleared on the page shown: what it covers moves beside
    /// it. True if anything moved.
    pub fn side_make_room_here(&mut self) -> bool {
        let Some(strip) = self.side_keep_out() else { return false };
        let (work, g) = (self.work, self.grid);
        self.layout.roll.keep_out = strip;
        layout::make_room(&mut self.layout, strip, work, &g)
    }

    /// The same on each of this screen's pages (the one shown and the others): when the sidebar
    /// changes, or the work area does. No such sidebar here (any more): the icons it pushed
    /// aside go back.
    pub fn side_make_room(&mut self) -> bool {
        let strip = self.side_keep_out().unwrap_or_default();
        let (work, g) = (self.work, self.grid);
        let room = |l: &mut MonitorLayout| {
            l.roll.keep_out = strip;
            if strip.w > 0.0 {
                layout::make_room(l, strip, work, &g)
            } else {
                layout::settle(l, &g)
            }
        };
        let mut moved = room(&mut self.layout);
        let pages: Vec<u32> = if self.multi_screen() {
            deskboxes_core::screens::pages_of(&self.layout, &self.screens[self.cur].mon.id)
        } else {
            deskboxes_core::pages::ids(&self.layout)
        };
        let shown = self.layout.page;
        for id in pages.into_iter().filter(|p| *p != shown) {
            moved |= deskboxes_core::pages::with_page(&mut self.layout, id, room).unwrap_or(false);
        }
        moved
    }

    // ---------------------------------------------------------------- rolling out and back

    pub fn side_set_open(&mut self, open: bool) {
        self.wid.side.point_since = None;
        self.wid.side.away_since = None;
        if self.wid.side.open == open {
            return;
        }
        // (Turned around mid-slide: on from where it is.)
        let out = self.side_out();
        self.wid.side.open = open;
        let e = if open { out } else { 1.0 - out };
        let now = Instant::now();
        self.wid.side.t0 = Some(now.checked_sub(Duration::from_secs_f32(ease_out_inv(e) * SLIDE_S)).unwrap_or(now));
        if !open && self.wid.hover.current.is_some_and(|(id, _)| self.in_sidebar(id)) {
            self.set_widget_hover(None);
        }
        log::info!("sidebar {}", if open { "rolled out" } else { "rolled back" });
        crate::anim::set(true);
        self.invalidate();
    }

    pub fn side_animating(&self) -> bool {
        let running = |t: Option<Instant>, s: f32| t.is_some_and(|t0| t0.elapsed().as_secs_f32() < s);
        running(self.wid.side.t0, SLIDE_S) || running(self.wid.side.hot, HOT_S) || running(self.wid.side.cold, HOT_S) || self.side_gliding() || self.side_scrolling()
    }

    /// Boxes above windows come up or go back: it is rolled up at once, without a slide.
    pub fn side_shut(&mut self) {
        let s = &mut self.wid.side;
        s.open = false;
        s.t0 = None;
        s.hot = None;
        s.point_since = None;
        s.away_since = None;
        s.hold = None;
    }

    /// A click at `p` is the sidebar's: on it while out, or on its tab.
    pub fn side_takes(&self, p: Pt) -> bool {
        if self.wid.side.open {
            // (Also while it slides out.)
            return self.side_shown() && self.side_strip().is_some_and(|s| s.contains(p));
        }
        self.side_covers(p) || self.side_handle_zone().is_some_and(|z| z.contains(p))
    }

    /// Something going on in it keeps it out: a widget pressed (not carried: carried away, it
    /// rolls back), a text box, a menu.
    fn side_busy(&self) -> bool {
        self.wid.press.as_ref().is_some_and(|p| p.moving.is_none()) || self.wid.edit.is_some() || self.menu_up() || self.side_menu_pending() || self.wid.side.hold.is_some() || matches!(self.drag, Drag::Bar { bar: Bar::Side, .. })
    }

    fn side_arm(&self, ms: u64) {
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_SIDEBAR, ms as u32, None);
        }
    }

    /// The pointer moved (whatever else it does): the handle wakes, and opens the sidebar when
    /// pointed at; pointing away from it rolls it back.
    pub fn side_move(&mut self, p: Pt) {
        if !self.side_shown() || self.side_stays() {
            return;
        }
        let on_handle = !self.wid.side.open && self.side_handle_zone().is_some_and(|z| z.contains(p));
        if on_handle != self.wid.side.hot.is_some() {
            if on_handle {
                self.wid.side.hot = Some(Instant::now());
                self.wid.side.cold = None;
            } else {
                self.wid.side.hot = None;
                self.wid.side.cold = Some(Instant::now());
            }
            crate::anim::set(true);
            self.invalidate_local();
        }
        let carrying = self.wid.press.as_ref().is_some_and(|pr| pr.moving.is_some());
        if !self.wid.side.open {
            // A widget carried to the edge: it rolls out to take it.
            if carrying && self.side_edge_zone().is_some_and(|z| z.contains(p)) {
                self.side_set_open(true);
                return;
            }
            if on_handle && !self.layout.sidebar.click && matches!(self.drag, Drag::None) && self.wid.press.is_none() {
                if self.wid.side.point_since.is_none() {
                    self.wid.side.point_since = Some(Instant::now());
                    self.side_arm(OPEN_MS);
                }
            } else {
                self.wid.side.point_since = None;
            }
            return;
        }
        // (Opened by a click, only a widget carried away from it rolls it back.)
        if self.layout.sidebar.click && !carrying {
            return;
        }
        let near = self.side_strip().is_some_and(|s| s.contains(p));
        if near {
            self.wid.side.away_since = None;
        } else if self.wid.side.away_since.is_none() {
            self.wid.side.away_since = Some(Instant::now());
            self.side_arm(CLOSE_MS);
        }
    }

    /// The pointer left the screen's window: a sidebar opened by pointing rolls back soon.
    pub fn side_leave(&mut self) {
        if self.wid.side.open && !self.layout.sidebar.click && !self.side_stays() && self.wid.side.away_since.is_none() {
            self.wid.side.away_since = Some(Instant::now());
            self.side_arm(CLOSE_MS);
        }
        if self.wid.side.hot.take().is_some() {
            self.wid.side.cold = Some(Instant::now());
            self.invalidate_local();
        }
    }

    pub fn side_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_SIDEBAR);
        }
        // (On its own screen: where it is, and where the pointer is, are that screen's.)
        let here = self.side_screen();
        if self.multi_screen() && self.cur != here {
            let k = self.cur;
            self.use_screen(here);
            self.side_timer_here();
            self.use_screen(k);
            return;
        }
        self.side_timer_here();
    }

    /// Settings customizes a widget in it: it stays out until Settings is no longer in front, is
    /// closed, or shows another page.
    pub(super) fn side_hold(&mut self) {
        if !self.side_shown() || self.side_stays() {
            return;
        }
        self.side_set_open(true);
        self.wid.side.hold = Some((Instant::now(), 0));
        self.side_arm(250);
    }

    /// It rolls back now, unless the pointer is on it.
    pub fn side_unhold(&mut self) {
        if self.wid.side.hold.take().is_some() && self.wid.side.open {
            let t = Instant::now();
            self.wid.side.away_since = Some(t.checked_sub(Duration::from_millis(CLOSE_MS)).unwrap_or(t));
            self.side_arm(30);
        }
    }

    fn side_hold_check(&mut self) {
        let Some((since, window)) = self.wid.side.hold else { return };
        let (mut pid, mut class) = (0u32, [0u16; 64]);
        let front = unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId};
            let h = GetForegroundWindow();
            GetWindowThreadProcessId(h, Some(&mut pid));
            let n = GetClassNameW(h, &mut class).max(0) as usize;
            // (A settings window, not the menu it was opened from.)
            let settings = self.host_child.as_ref().is_some_and(|c| c.id() == pid) && String::from_utf16_lossy(&class[..n]).starts_with("WinUIDesktop");
            if settings { h.0 as isize } else { 0 }
        };
        // Each widget has a window of its own: another one's in front keeps nothing open. (The last to
        // come in the first two seconds is this one's.)
        let window = if front != 0 && since.elapsed() < Duration::from_secs(2) { front } else if window == 0 { front } else { window };
        // (Not there yet: a slower PC takes a moment to open it.)
        if self.settings_open_request.is_none() || (window != 0 && front != window && since.elapsed() >= Duration::from_secs(2)) || (window == 0 && since.elapsed() > Duration::from_secs(8)) {
            self.side_unhold();
        } else {
            self.wid.side.hold = Some((since, window));
            self.side_arm(250);
        }
    }

    fn side_timer_here(&mut self) {
        self.side_hold_check();
        if let Some(t) = self.wid.side.point_since {
            let ms = t.elapsed().as_millis() as u64;
            if ms >= OPEN_MS {
                self.side_set_open(true);
            } else {
                self.side_arm(OPEN_MS - ms);
            }
        }
        if let Some(t) = self.wid.side.away_since {
            let ms = t.elapsed().as_millis() as u64;
            if self.side_busy() {
                // (Not while busy in it: once that ends, if the pointer is still away.)
                self.side_arm(150);
            } else if ms >= CLOSE_MS {
                let p = self.cursor_dip();
                let near = self.pointer_over_us() && self.side_strip().is_some_and(|s| s.contains(p));
                if near {
                    self.wid.side.away_since = None;
                } else {
                    self.side_set_open(false);
                }
            } else {
                self.side_arm(CLOSE_MS - ms);
            }
        }
    }

    /// Esc: a rolled-out sidebar rolls back. True if it did.
    pub fn side_escape(&mut self) -> bool {
        if self.wid.side.open && !self.side_stays() {
            self.side_set_open(false);
            return true;
        }
        false
    }

    // ---------------------------------------------------------------- the pointer

    /// A press of the left button. On the handle: it rolls out. On its glass: its own (on one
    /// of its widgets: that widget's, see `widget_down`). Outside it while out: it rolls back
    /// (opened with a click, the click does nothing else). True: taken.
    pub fn side_down(&mut self, p: Pt) -> bool {
        if !self.side_shown() {
            return false;
        }
        if !self.wid.side.open && self.side_handle_zone().is_some_and(|z| z.contains(p)) {
            self.side_set_open(true);
            return true;
        }
        if self.side_covers(p) {
            if let Some((id, edges)) = self.widget_edge_at(p) {
                return self.widget_resize_start(id, edges, p);
            }
            return self.widget_at(p).is_none();
        }
        if self.wid.side.open && !self.side_stays() {
            self.side_set_open(false);
            return self.layout.sidebar.click;
        }
        false
    }

    pub(crate) fn side_menu_at(&self, p: Pt) -> bool {
        let on_handle = !self.wid.side.open && self.side_handle_zone().is_some_and(|z| z.contains(p));
        on_handle || (self.side_covers(p) && self.widget_at(p).is_none())
    }

    /// The wheel over it scrolls it, wherever the pointer is in it: only a long note or to-do list
    /// scrolls by itself first, if the wheel began to turn on it. (When everything fits, a
    /// calendar or photos take the wheel as on the desktop.)
    pub fn side_wheel(&mut self, p: Pt, delta: i16, ctrl: bool) -> bool {
        if !self.side_covers(p) {
            return false;
        }
        let (max, now) = (self.side_max_scroll(), Instant::now());
        let going = self.wid.side.wheel.filter(|(_, t)| t.elapsed().as_secs_f32() < WHEEL_S).map(|(what, _)| what);
        let at = self.widget_at(p);
        // (Going on: on the same note to its end and no further, or on the sidebar.)
        if !ctrl && going != Some(None) {
            let same = going.is_some() && going == Some(at);
            if self.widget_wheel(p, delta, max > 0.0) || same {
                self.wid.side.wheel = Some((at, now));
                return true;
            }
        }
        if max <= 0.0 {
            return true;
        }
        self.wid.side.wheel = Some((None, now));
        let s = self.wid.side.scroll - delta as f32 / 120.0 * NOTCH;
        self.side_scroll_set(s, true);
        // (A widget carried over it: the others make way where it is now.)
        self.widget_move(p);
        true
    }

    /// A widget carried and let go at `p` (drawn at `to`): into the sidebar, to another place
    /// in it, or out of it onto the desktop. True if it was the sidebar's to handle.
    pub(super) fn side_drop(&mut self, id: u32, p: Pt, to: Rect) -> bool {
        let slot = self.wid.side.slot.take();
        self.wid.side.preview = None;
        let into = self.side_covers(p);
        let from = self.in_sidebar(id);
        if !into && !from {
            return false;
        }
        if into {
            // Where the others made way for it; it glides there from where it was let go.
            let i = slot.unwrap_or_else(|| self.layout.sidebar.widgets.iter().filter(|w| w.id != id && w.rect.y + w.rect.h / 2.0 < p.y).count());
            let at = to.offset(0.0, self.side_scroll_shown());
            self.wid.side.glide.borrow_mut().insert(id, (at, at, Instant::now()));
            self.change_layout(|l, _| {
                if let Some(w) = l.remove_widget(id) {
                    let i = i.min(l.sidebar.widgets.len());
                    l.sidebar.widgets.insert(i, w);
                }
            });
            log::info!("widget {id} into the sidebar ({i})");
        } else {
            let r = to.clamp_into(&self.room());
            self.change_layout(|l, _| {
                if let Some(mut w) = l.remove_widget(id) {
                    w.rect = r;
                    l.widgets.push(w);
                }
            });
            log::info!("widget {id} out of the sidebar to {:.0},{:.0}", r.x, r.y);
        }
        self.widget_changed();
        true
    }

    // ---------------------------------------------------------------- drawing

    fn scheme_opacity(&self) -> f32 {
        let opacity = self.layout.sidebar.look.get("opacity").and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.9);
        crate::appearance::glass_alpha(opacity.clamp(0.0, 1.0))
    }

    pub(super) fn side_surface(&self, tint: r::Color, light: bool) -> r::Color {
        let op = self.scheme_opacity();
        let tone = if light { r::rgba(255, 255, 255, 1.0) } else { r::rgba(0, 0, 0, 1.0) };
        crate::appearance::surface(
            |wall| gfx::mix(gfx::mix(wall, tone, 0.1 + 0.2 * op), tint, op),
            || {
                let rc = self.side_panel().unwrap_or(self.work);
                self.wall_color_at(Pt { x: rc.x + rc.w * 0.5, y: rc.y + rc.h * 0.5 })
            },
        )
    }

    pub(super) fn side_look(&self) -> Look {
        let opts = &self.layout.sidebar.look;
        let own = opts.get("bg").is_some_and(|b| b == "glass" || b == "scheme");
        let mut lk = self.look(&Widget { kind: "sidebar".into(), opts: opts.clone(), ..Default::default() });
        if !own {
            lk.bg = Bg::Boxes;
        }
        if let Some(c) = self.side_scheme() {
            lk.ground = super::Ground::Glass;
            lk.tint = gfx::hex(&c.bg).unwrap_or(lk.tint);
            // "scheme" is not a shared widget background. Read its own sliders.
            lk.opacity = self.scheme_opacity();
            if let Some(blur) = opts.get("blur").and_then(|v| v.parse::<f32>().ok()) {
                lk.blur = blur.clamp(0.0, 200.0);
            }
            let surface = self.side_surface(lk.tint, !c.dark);
            super::scheme_text(&mut lk, &c, surface);
        }
        lk
    }

    /// Its color scheme (Settings › Widgets › Sidebar): this window's colors, the menus', or a
    /// preset; None: its glass as chosen.
    pub(super) fn side_scheme(&self) -> Option<menulook::WindowColors> {
        let lk = &self.layout.sidebar.look;
        if lk.get("bg").map(|s| s.as_str()) != Some("scheme") {
            return None;
        }
        let mut look = match lk.get("scheme").map(|s| s.as_str()).unwrap_or("window") {
            "window" => self.settings.window.palette_look(&self.settings.menu)?,
            "menus" => self.settings.menu.clone(),
            id => {
                let mut l = menulook::MenuLook::default();
                l.set_palette(id);
                l
            }
        };
        if let Some(a) = lk.get("schemeAccent").filter(|a| !a.is_empty()) {
            look.accent = a.clone();
        }
        let window = lk.get("scheme").is_none_or(|s| s == "window");
        look.window_roles(if window { self.settings.window.dark(!self.light) } else { !self.light })
    }

    /// Whether the widgets in it take its scheme's colors too.
    pub(super) fn side_scheme_widgets(&self) -> bool {
        self.layout.sidebar.look.get("schemeWidgets").map(|s| s.as_str()) != Some("off")
    }

    fn side_margin(&self) -> f32 {
        self.layout.sidebar.look.get("margin").and_then(|v| v.parse::<f32>().ok()).map(|m| m.clamp(0.0, 24.0)).unwrap_or(MARGIN)
    }

    fn side_gap(&self) -> f32 {
        self.layout.sidebar.look.get("gap").and_then(|v| v.parse::<f32>().ok()).map(|g| g.clamp(4.0, 32.0)).unwrap_or(GAP)
    }

    /// Its outline (Settings › Widgets › Sidebar): "" a faint line (as the widgets'), "none",
    /// "accent" (its scheme's outline color, else Windows' accent), "white", "black", "custom"
    /// (`outlineColor`); `outlineW` wide.
    fn side_outline(&self, handle: Option<bool>) -> Option<(r::Color, f32)> {
        let lk = &self.layout.sidebar.look;
        let w = lk.get("outlineW").and_then(|v| v.parse::<f32>().ok()).map(|w| w.clamp(0.5, 4.0)).unwrap_or(1.0);
        let accent = || {
            let scheme = self.side_scheme().and_then(|c| gfx::hex(&c.border));
            scheme.unwrap_or_else(|| {
                let (ar, ag, ab) = crate::app::accent();
                r::rgba(ar, ag, ab, 1.0)
            })
        };
        let c = match lk.get("outline").map(|s| s.as_str()).unwrap_or("") {
            "none" => return None,
            "accent" => r::Color { a: 0.95, ..accent() },
            "white" => r::rgba(255, 255, 255, 0.6),
            "black" => r::rgba(0, 0, 0, 0.5),
            "custom" => lk.get("outlineColor").and_then(|c| gfx::hex(c)).unwrap_or_else(accent),
            // (As around the boxes and the widgets; its handle, on a light or a dark one, has a softer one.)
            _ => match handle {
                Some(true) => r::rgba(0, 0, 0, 0.10),
                Some(false) => r::rgba(255, 255, 255, 0.12),
                None => r::rgba(0x75, 0x75, 0x75, 0.4),
            },
        };
        Some((c, w))
    }

    /// Its glass with its outline.
    fn side_glass(&self, dc: &Dc, rc: Rect, rad: f32, look: &Look, handle: bool) -> r::R<()> {
        self.glass_backdrop(dc, rc, rad, look)?;
        r::fill_round(dc, rf(rc), rad, look.fill())?;
        match self.side_outline(handle.then_some(look.light)) {
            Some((c, w)) => r::stroke_round(dc, rf(rc.inflate(-w / 2.0)), (rad - w / 2.0).max(0.0), c, w),
            None => Ok(()),
        }
    }

    /// Its corners (Settings › Widgets: the sidebar's look).
    fn side_radius(&self) -> f32 {
        self.layout.sidebar.look.get("radius").and_then(|v| v.parse::<f32>().ok()).map(|r| r.clamp(0.0, 24.0)).unwrap_or(widget_default_radius())
    }

    /// The sidebar (over the boxes and icons) or its handle; its widgets in it.
    pub fn paint_sidebar(&self, dc: &Dc) -> r::R<()> {
        if !self.side_shown() {
            return Ok(());
        }
        let ta = if self.is_above() { 1.0 } else { self.tuck_alpha(None) };
        if ta <= 0.002 {
            return Ok(());
        }
        if let Some(h) = self.side_handle() {
            let out = self.side_out();
            let a = (1.0 - out).max(0.0).sqrt() * ta;
            if a > 0.002 {
                self.paint_side_tab(dc, h, out, a)?;
            }
        }
        let Some(panel) = self.side_panel() else { return Ok(()) };
        let layer = ta < 0.998;
        if layer {
            r::push_layer(dc, rf(panel.inflate(40.0)), ta)?;
        }
        let rad = self.side_radius();
        let look = self.side_look();
        if self.layout.sidebar.look.get("shadow").map(|s| s.as_str()) != Some("off") {
            gfx::card_shadow(dc, panel, rad, 0.7)?;
        }
        self.side_glass(dc, panel, rad, &look, false)?;
        r::push_clip(dc, rf(panel.inflate(-1.0)));
        let held = self.wid.press.as_ref().filter(|p| p.moving.is_some()).map(|p| p.id);
        for w in self.layout.sidebar.widgets.iter().filter(|w| Some(w.id) != held) {
            self.paint_one(dc, w)?;
        }
        if self.layout.sidebar.widgets.iter().all(|w| Some(w.id) == held) {
            // Empty: how to fill it.
            let text = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WDragWidgetsHereOrRight);
            let tw = (panel.w - 64.0).max(40.0);
            let l = self.gpu.label(&self.tip_tf, text, tw, 20.0, 3, true)?;
            r::draw_text(dc, &l, panel.x + (panel.w - tw) / 2.0, panel.y + (panel.h - r::text_height(&l)) / 2.0, look.fg2)?;
        }
        r::pop_clip(dc);
        // More than fits: where it is scrolled to.
        self.paint_bar(dc, Bar::Side, look.fg, 1.0, 0.0)?;
        if layer {
            r::pop_layer(dc);
        }
        Ok(())
    }

    /// The tab of a rolled-up sidebar: a piece of its glass against the screen's edge with an
    /// arrow pointing in. Pointed at, it comes out a little and the arrow nudges in; as the
    /// sidebar slides out, it slides away under the edge.
    fn paint_side_tab(&self, dc: &Dc, h: Rect, out: f32, a: f32) -> r::R<()> {
        let left = self.layout.sidebar.left;
        let hot = match (self.wid.side.hot, self.wid.side.cold) {
            (Some(t0), _) => ease_out(t0.elapsed().as_secs_f32() / HOT_S),
            (None, Some(t0)) => 1.0 - ease_out(t0.elapsed().as_secs_f32() / HOT_S),
            _ => 0.0,
        };
        // Showing from the edge: its width, more pointed at, less as it slides away.
        let shown = (TAB_W + 6.0 * hot) * (1.0 - out.clamp(0.0, 1.0));
        if shown < 0.5 {
            return Ok(());
        }
        let grow_y = 4.0 * hot;
        let full = TAB_W + TAB_R + 6.0;
        let x = if left { h.x + shown - full } else { h.right() - shown };
        let tab = Rect::new(x, h.y - grow_y, full, h.h + 2.0 * grow_y);
        let w = self.work;
        let layer = a < 0.998;
        if layer {
            r::push_layer(dc, rf(tab.inflate(30.0)), a)?;
        }
        r::push_clip(dc, rf(w));
        let mut look = self.side_look();
        if hot > 0.0 {
            look.opacity = (look.opacity + 0.12 * hot).min(1.0);
        }
        gfx::card_shadow(dc, tab, TAB_R, 0.55 + 0.25 * hot)?;
        self.side_glass(dc, tab, TAB_R, &look, true)?;
        // The arrow, in the middle of the part that shows, pointing away from the edge.
        let vis = if left { Rect::new(w.x, tab.y, (tab.right() - w.x).max(0.0), tab.h) } else { Rect::new(tab.x, tab.y, (w.right() - tab.x).max(0.0), tab.h) };
        let nudge = 1.5 * hot;
        let (cx, cy) = (vis.x + vis.w / 2.0 + if left { nudge } else { -nudge }, vis.y + vis.h / 2.0);
        let (hw, hh) = (3.5, 7.5);
        let pts = if left { [(cx - hw, cy - hh), (cx + hw, cy), (cx - hw, cy + hh)] } else { [(cx + hw, cy - hh), (cx - hw, cy), (cx + hw, cy + hh)] };
        let g = gfx::polyline(&self.gpu.factory, &pts, false)?;
        let fg = r::Color { a: look.fg.a * (0.78 + 0.22 * hot), ..look.fg };
        let res = self.shapes().and_then(|sh| gfx::stroke_c(dc, &g, fg, 2.2, &sh.round));
        r::pop_clip(dc);
        if layer {
            r::pop_layer(dc);
        }
        res
    }

    // ---------------------------------------------------------------- menus and changes

    /// Its menu (right-click on its glass or handle).
    pub fn side_menu(&mut self, at: Pt) {
        let l = self.lang;
        let s = self.layout.sidebar.clone();
        // (Widgets are added from the gallery.)
        let mut v = vec![json!({ "id": "dbx.widgets", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WidgetsDots), "glyph": "\u{ECA5}" }), json!({ "separator": true })];
        v.push(json!({ "id": "dbx.side.pinned", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WAlwaysVisible), "glyph": "\u{E718}", "checkable": true, "checked": s.pinned }));
        if !s.pinned {
            v.push(json!({ "id": "dbx.side.openmenu", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WOpensWhenYou), "glyph": "\u{E8A7}", "children": [
                { "id": "dbx.side.open.point", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WPointAtItsHandle), "radio": true, "checked": !s.click },
                { "id": "dbx.side.open.click", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WClickItsHandle), "radio": true, "checked": s.click },
            ] }));
        }
        v.push(json!({ "id": "dbx.side.edgemenu", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WEdge), "glyph": "\u{E8AB}", "children": [
            { "id": "dbx.side.edge.left", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WLeft), "radio": true, "checked": s.left },
            { "id": "dbx.side.edge.right", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WRight), "radio": true, "checked": !s.left },
        ] }));
        if self.multi_screen() {
            let cur = self.side_screen();
            let ch: Vec<Value> = self.screens.iter().enumerate().map(|(i, sc)| json!({ "id": format!("dbx.side.screen.{i}"), "text": self.screen_title(&sc.mon.id), "radio": true, "checked": i == cur })).collect();
            v.push(json!({ "id": "dbx.side.screenmenu", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WScreen), "glyph": "\u{E7F4}", "children": ch }));
        }
        v.push(json!({ "separator": true }));
        v.push(json!({ "id": "dbx.side.settings", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WWidgetSettings), "glyph": Self::SETTINGS_GLYPH }));
        v.push(json!({ "id": "dbx.side.off", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WTurnOffTheSidebar), "glyph": "\u{E711}" }));
        self.pages.menu_own = Some(v);
        self.show_menu(Hit::Empty, at, false, None);
    }

    /// A sidebar command from a menu ("dbx.side.<what>").
    pub fn side_command(&mut self, cmd: &str) {
        let rest = &cmd["dbx.side.".len()..];
        match rest {
            "toggle" => {
                let on = !self.layout.sidebar.on;
                self.side_change(|s| s.on = on);
                // (Turned on: it shows itself once, rolling out.)
                if on && !self.layout.sidebar.pinned && self.sidebar_here() {
                    self.side_set_open(true);
                }
            }
            "off" => self.side_change(|s| s.on = false),
            "pinned" => {
                let p = !self.layout.sidebar.pinned;
                self.side_change(|s| s.pinned = p);
            }
            "open.point" => self.side_change(|s| s.click = false),
            "open.click" => self.side_change(|s| s.click = true),
            "edge.left" => self.side_change(|s| s.left = true),
            "edge.right" => self.side_change(|s| s.left = false),
            "settings" => {
                self.settings_page = Some("sidebar".into());
                self.send_settings(true, None);
            }
            s if s.starts_with("screen.") => {
                if let Some(id) = s[7..].parse::<usize>().ok().and_then(|i| self.screens.get(i)).map(|sc| sc.mon.id.clone()) {
                    // (The main screen: none named, so it stays on the main one whichever that is.)
                    let id = if self.screens.first().is_some_and(|m| m.mon.id == id) { String::new() } else { id };
                    self.side_change(|s| s.screen = id);
                }
            }
            s if s.starts_with("add.") => {
                let kind = s[4..].to_string();
                if !KINDS.contains(&kind.as_str()) {
                    return;
                }
                let mut nid = 0;
                let was_on = self.layout.sidebar.on;
                let was_pinned = self.layout.sidebar.pinned;
                self.change_layout(|l, _| {
                    nid = layout::alloc_id(l);
                    l.sidebar.on = true;
                    l.sidebar.widgets.push(Widget { id: nid, ..super::new_widget(&kind) });
                });
                log::info!("widget {nid} ({kind}) added to the sidebar");
                if !was_on {
                    self.side_after_change(was_pinned);
                }
                self.anim_start(nid, "appear", super::APPEAR_S);
                self.widget_changed();
            }
            _ => {}
        }
    }

    /// The sidebar changed by `f` (one undo step): it lays itself out again, and an
    /// always-visible one makes room on its screen.
    pub fn side_change(&mut self, f: impl FnOnce(&mut Sidebar)) {
        let was_pinned = self.layout.sidebar.pinned;
        self.change_layout(|l, _| f(&mut l.sidebar));
        self.side_after_change(was_pinned);
    }

    fn side_after_change(&mut self, was_pinned: bool) {
        let s = self.layout.sidebar.clone();
        log::info!("sidebar: on {} pinned {} left {} click {} screen '{}' ({} widgets)", s.on, s.pinned, s.left, s.click, s.screen, s.widgets.len());
        self.wid.side.open = false;
        self.wid.side.t0 = if s.pinned != was_pinned { Some(Instant::now()) } else { None };
        // Always visible: what it covers makes room on each page of its screen (another
        // screen's too).
        let mut moved = false;
        if self.multi_screen() {
            self.for_each_screen(|a| {
                a.sync_roll();
                moved |= a.side_make_room();
            });
        } else {
            self.sync_roll();
            moved = self.side_make_room();
        }
        if moved {
            self.layout_changed();
        }
        self.widget_changed();
    }

    /// A widget into the sidebar (at its end), or out of it onto the desktop.
    pub fn widget_to_sidebar(&mut self, id: u32, into: bool) {
        if into {
            let on = self.layout.sidebar.on;
            let was_pinned = self.layout.sidebar.pinned;
            self.change_layout(|l, _| {
                l.sidebar.on = true;
                if let Some(w) = l.remove_widget(id) {
                    l.sidebar.widgets.push(w);
                }
            });
            if !on {
                self.side_after_change(was_pinned);
            }
            // (Rolled up: it rolls out to show where the widget went.)
            if !self.layout.sidebar.pinned && self.sidebar_here() {
                self.side_set_open(true);
            }
        } else {
            let Some(w) = self.widget_by_id(id).cloned() else { return };
            let (dw, dh) = dims(&w);
            let room = self.room();
            let at = Rect::new(room.right() - GAP - dw, room.y + GAP, dw, dh);
            let r = self.free_spot(at, None);
            self.change_layout(|l, _| {
                if let Some(mut w) = l.remove_widget(id) {
                    w.rect = r;
                    l.widgets.push(w);
                }
            });
        }
        self.anim_start(id, "appear", super::APPEAR_S);
        self.widget_changed();
    }

    /// Settings › Widgets' sidebar part.
    pub fn side_json(&self) -> Value {
        let s = &self.layout.sidebar;
        let screens: Vec<Value> = if self.multi_screen() { self.screens.iter().enumerate().map(|(i, sc)| json!({ "id": i, "name": self.screen_title(&sc.mon.id) })).collect() } else { vec![] };
        let look = |k: &str| s.look.get(k).cloned().unwrap_or_default();
        let num = |k: &str, d: f64| s.look.get(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(d);
        let st = self.settings.widget_style();
        json!({ "on": s.on, "pinned": s.pinned, "left": s.left, "click": s.click, "screen": self.side_screen(), "screens": screens, "count": s.widgets.len(),
                "look": { "bg": look("bg"), "color": look("color"), "opacity": num("opacity", if look("bg") == "scheme" { 0.9 } else { st.opacity as f64 }), "blur": num("blur", st.blur as f64),
                          "radius": num("radius", (widget_default_radius()) as f64), "radiusDef": (widget_default_radius()) as f64, "shadow": look("shadow") != "off",
                          "scheme": if look("scheme").is_empty() { "window".to_string() } else { look("scheme") }, "schemeWidgets": look("schemeWidgets") != "off",
                          "schemeAccent": self.side_scheme_accent(),
                          "accents": self.side_scheme_accents(), "schemeOk": self.side_scheme().is_some(),
                          "margin": num("margin", MARGIN as f64), "gap": num("gap", GAP as f64), "marginDef": MARGIN as f64, "gapDef": GAP as f64, "outlineWDef": 1.0,
                          "outline": look("outline"), "outlineColor": look("outlineColor"), "outlineW": num("outlineW", 1.0),
                          "outlineRgb": self.side_outline(None).map(|(c, _)| format!("#{:02X}{:02X}{:02X}", (c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8)).unwrap_or_default() } })
    }

    /// The accent of the sidebar's own preset, by name (its first unless one was chosen).
    fn side_scheme_accent(&self) -> String {
        let lk = &self.layout.sidebar.look;
        let chosen = lk.get("schemeAccent").cloned().unwrap_or_default();
        match lk.get("scheme").map(|s| s.as_str()).unwrap_or("window") {
            "window" | "menus" => chosen,
            id => {
                let mut l = menulook::MenuLook::default();
                l.set_palette(id);
                l.accent = chosen;
                l.accent_in(l.palette_for(!self.light)).to_string()
            }
        }
    }

    /// The accents of the sidebar's own preset, as [name, "#RRGGBB"] (none for "window" and "menus").
    fn side_scheme_accents(&self) -> Value {
        let lk = &self.layout.sidebar.look;
        match lk.get("scheme").map(|s| s.as_str()).unwrap_or("window") {
            "window" | "menus" => json!([]),
            id => {
                let mut l = menulook::MenuLook::default();
                l.set_palette(id);
                l.accents_json(!self.light)
            }
        }
    }

    /// A change on Settings › Widgets' sidebar part.
    pub fn apply_side_setting(&mut self, key: &str, val: &Value) {
        let b = val.as_bool().unwrap_or(false);
        let s = val.as_str().unwrap_or("");
        match key {
            "on" => self.side_change(|x| x.on = b),
            "pinned" => self.side_change(|x| x.pinned = b),
            "edge" => self.side_change(|x| x.left = s == "left"),
            "open" => self.side_change(|x| x.click = s == "click"),
            "screen" => self.side_command(&format!("dbx.side.screen.{s}")),
            // Its look: a value, or "" (or null) for the default.
            k if k.starts_with("look.") => {
                let k = k[5..].to_string();
                let v = match val {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => if *b { String::new() } else { "off".into() },
                    _ => String::new(),
                };
                if !matches!(k.as_str(), "bg" | "color" | "opacity" | "blur" | "radius" | "shadow" | "scheme" | "schemeAccent" | "schemeWidgets" | "margin" | "gap" | "outline" | "outlineColor" | "outlineW") {
                    return;
                }
                // (Its own glass starts from the widget defaults.)
                if k == "bg" && v == "glass" && !self.layout.sidebar.look.contains_key("opacity") {
                    let st = self.settings.widget_style().clone();
                    self.layout.sidebar.look.insert("opacity".into(), st.opacity.to_string());
                    self.layout.sidebar.look.insert("blur".into(), st.blur.to_string());
                    if let Some(c) = st.color {
                        self.layout.sidebar.look.insert("color".into(), format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b));
                    }
                }
                let shape = k == "margin" || k == "gap";
                self.side_change(|x| {
                    if v.is_empty() {
                        x.look.remove(&k);
                    } else {
                        x.look.insert(k, v);
                    }
                });
                if shape {
                    self.side_relayout();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Widgets of these heights in a column, the held one put in at `i`.
    fn column(others: &[f32], held: f32, i: usize) -> Option<Rect> {
        let y: f32 = others[..i].iter().map(|h| h + 16.0).sum();
        Some(Rect::new(0.0, y, 344.0, held))
    }

    fn place(others: &[f32], held: f32, top: f32) -> usize {
        nearest_place(others.len(), Pt { x: 172.0, y: top + held / 2.0 }, |i| column(others, held, i))
    }

    #[test]
    fn a_held_widget_stays_where_it_is_until_it_is_moved() {
        // A tall one among low ones, and the other way round, each picked up in its place.
        for (others, held) in [(vec![164.0, 224.0, 344.0], 344.0), (vec![344.0, 344.0, 344.0], 164.0)] {
            for i in 0..=others.len() {
                let top = column(&others, held, i).unwrap().y;
                for by in [-20.0, 0.0, 20.0] {
                    assert_eq!(place(&others, held, top + by), i, "{held} at {i}, moved {by}");
                }
            }
        }
    }

    #[test]
    fn it_changes_places_halfway_past_its_neighbor() {
        // A calendar (344) under the system monitor (164): above it once it is half of that and
        // the gap up, still on the screen.
        let others = [164.0, 224.0];
        assert_eq!(place(&others, 344.0, 180.0 - 89.0), 1);
        assert_eq!(place(&others, 344.0, 180.0 - 91.0), 0);
        // And under the photo below it, by half of that one.
        assert_eq!(place(&others, 344.0, 180.0 + 119.0), 1);
        assert_eq!(place(&others, 344.0, 180.0 + 121.0), 2);
        assert_eq!(place(&others, 344.0, 5000.0), 2);
        assert_eq!(place(&[], 344.0, 50.0), 0);
    }

    #[test]
    fn small_ones_go_beside_each_other() {
        // Two halves of a row and one held: left, right, or the row below.
        let at = |i: usize| Some(Rect::new(if i % 2 == 0 { 0.0 } else { 180.0 }, (i / 2) as f32 * 180.0, 164.0, 164.0));
        let place = |x: f32, y: f32| nearest_place(2, Pt { x, y }, at);
        assert_eq!((place(90.0, 90.0), place(250.0, 90.0), place(90.0, 260.0)), (0, 1, 2));
    }
}
