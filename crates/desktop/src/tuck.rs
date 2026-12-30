//! Double-clicking an empty spot hides the selected parts of the desktop. Nothing moves.
//! A second double-click or a search restores them. Exceptions stay visible and interactive.

use crate::beat::Gone;
use crate::app::{ease_out, App};
use deskboxes_core::*;

/// Fading away or back, s.
const TUCK_S: f32 = crate::pace::LARGE;

impl App {
    fn tuck_target(&self, b: Option<&BoxModel>) -> bool {
        let h = &self.settings.hide;
        b.map_or(h.icons, |b| h.hides_box(b))
    }

    /// Whether this box (None: the desktop icons) is hidden now, so the pointer goes through it.
    pub fn is_tucked(&self, b: Option<&BoxModel>) -> bool {
        self.tucked.0 && self.tuck_target(b)
    }

    /// How visible a box (None: the desktop icons) is, 0..1, fading.
    pub fn tuck_alpha(&self, b: Option<&BoxModel>) -> f32 {
        self.tuck_fade(self.tuck_target(b))
    }

    pub fn widget_tuck_alpha(&self, w: &Widget) -> f32 {
        self.tuck_fade(self.settings.hide.hides_widget(w))
    }

    pub fn sidebar_tuck_alpha(&self) -> f32 {
        self.tuck_fade(self.settings.hide.sidebar && !self.is_above())
    }

    fn tuck_fade(&self, target: bool) -> f32 {
        if !target {
            return 1.0;
        }
        let (on, t0) = self.tucked;
        // (Windows' Animation effects off: at once.)
        let t = if crate::pages::windows_animates() { ease_out(t0.gone() / TUCK_S) } else { 1.0 };
        if on {
            1.0 - t
        } else {
            t
        }
    }

    /// Hide the selected parts of the desktop or bring them back.
    pub fn set_tucked(&mut self, on: bool) {
        if self.tucked.0 == on {
            return;
        }
        self.tucked = (on, crate::beat::now());
        self.widgets_after_motion(TUCK_S);
        if on {
            self.sel.clear();
            self.end_rename(true);
        }
        crate::anim::set(true);
        self.invalidate();
    }

    pub fn tuck_animating(&self) -> bool {
        self.tucked.1.gone() < TUCK_S
    }
}
