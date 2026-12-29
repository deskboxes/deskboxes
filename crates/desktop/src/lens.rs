//! What marks the open tab of a box in the style Glass: a pill that lifts off as a lens when another tab is opened, bends
//! what it goes over, and lies down there. The same while it is held. Its sizes and springs are those of UiUi's
//! segmented control (ktiays, MIT license, THIRD_PARTY_NOTICES.md).

use crate::app::{App, Drag};
use crate::beat::Gone;
use crate::glasstabs::Pressed;
use crate::pace::{Swing, LENS, LENS_DOWN, LENS_OVER};
use deskboxes_core::model::BoxModel;
use deskboxes_core::Rect;
use std::time::Instant;

/// It stays lifted for at least so long (seconds).
const HANG: f32 = 0.22;
/// How much larger it is then, by its height at rest.
const LARGER: (f32, f32) = (24.0 / 28.0, 16.0 / 28.0);

pub struct TabLens {
    id: u32,
    /// Its middle, from the left of the box, and its width at rest.
    x: Swing,
    w: Swing,
    grown: Swing,
    lift: Swing,
    /// Lifted the last time, and moved on.
    up: Instant,
    last: Instant,
}

impl TabLens {
    fn at(id: u32, tab: Rect, left: f32) -> TabLens {
        let now = crate::beat::now();
        TabLens { id, x: Swing::resting(tab.x + tab.w / 2.0 - left), w: Swing::resting(tab.w), grown: Swing::resting(0.0), lift: Swing::resting(0.0), up: now, last: now }
    }
}

impl App {
    /// Another tab of box `id` is about to open: the pill lifts off from the one that is open.
    pub fn lens_lift(&mut self, id: u32) {
        let Some(b) = self.box_by_id(id) else { return };
        let Some(tab) = self.header_layout(b).tabs.get(b.active_tab).copied() else { return };
        let left = self.shown_rect(b).x;
        match self.tab_lens.as_mut().filter(|l| l.id == id) {
            Some(l) => l.up = crate::beat::now(),
            None => self.tab_lens = Some(TabLens::at(id, tab, left)),
        }
    }

    /// Before a frame: it goes on.
    pub fn lens_step(&mut self) {
        let held = self.pressed_tab().filter(|_| matches!(self.drag, Drag::None | Drag::Pending { .. }) && crate::pages::windows_animates());
        if let Some(id) = held {
            self.lens_lift(id);
        }
        let Some(mut l) = self.tab_lens.take() else { return };
        let Some(b) = self.box_by_id(l.id).filter(|b| self.glass_tabs(b) && !matches!(self.drag, Drag::Tab { .. })) else { return };
        let Some(tab) = self.header_layout(b).tabs.get(b.active_tab).copied() else { return };
        let (to, now) = (tab.x + tab.w / 2.0 - self.shown_rect(b).x, crate::beat::now());
        let dt = now.saturating_duration_since(l.last).as_secs_f32().min(0.05);
        l.last = now;
        let up = held == Some(l.id) || l.up.gone() < HANG;
        let end = if up { 1.0 } else { 0.0 };
        let moving = [l.x.step(to, LENS_OVER, dt, tab.w), l.w.step(tab.w, LENS_OVER, dt, tab.w), l.grown.step(end, LENS, dt, 1.0), l.lift.step(end, if up { LENS } else { LENS_DOWN }, dt, 1.0)];
        if up || moving.contains(&true) {
            self.tab_lens = Some(l);
        }
    }

    /// Where the pill of `b` is on its way, and how far it is lifted; `tab`: where it is at rest.
    pub fn lens_of(&self, b: &BoxModel, tab: Rect) -> Option<(Rect, f32)> {
        let l = self.tab_lens.as_ref().filter(|l| l.id == b.id)?;
        let (w, h) = (l.w.at + LARGER.0 * tab.h * l.grown.at, tab.h * (1.0 + LARGER.1 * l.grown.at));
        Some((Rect::new(self.shown_rect(b).x + l.x.at - w / 2.0, tab.y + (tab.h - h) / 2.0, w, h), l.lift.at.clamp(0.0, 1.0)))
    }

    /// The box whose open tab is held down.
    fn pressed_tab(&self) -> Option<u32> {
        self.pressed.filter(|p| p.what == Pressed::Tab && self.glass_held()).map(|p| p.id)
    }
}
