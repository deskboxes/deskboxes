//! Search keeps the logical layout and hit testing on the new results. For a short time
//! the painter also knows where the old results were, including icons already fading out.

use crate::beat::Gone;
use crate::app::{lerp_rect, App};
use deskboxes_core::{BoxModel, ItemKey, Rect};
use std::collections::HashMap;
use std::time::Instant;

pub(crate) const CHANGE_S: f32 = crate::pace::NORMAL;

pub(super) struct Motion {
    start: Instant,
    progress: f32,
    loose: HashMap<ItemKey, f32>,
    boxes: HashMap<u32, BoxPose>,
}

#[derive(Default)]
struct BoxPose {
    gone: f32,
    cells: HashMap<ItemKey, (Rect, f32)>,
}

pub(crate) fn mix(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

fn progress(seconds: f32) -> f32 {
    shown(seconds / CHANGE_S)
}

/// How far the icons are on their way, `t` of the time in.
pub(crate) fn shown(t: f32) -> f32 {
    crate::app::ease_out(t)
}

impl BoxPose {
    fn cell(&self, k: &ItemKey, to: Rect, alpha: f32, t: f32) -> (Rect, f32) {
        let (from, a) = self.cells.get(k).copied().unwrap_or((to, 0.0));
        (lerp_rect(from, to, t), mix(a, alpha, t))
    }
}

impl App {
    /// Capture only the rows on screen. A new keystroke starts from the last frame painted.
    pub(super) fn begin_search_change(&mut self, hiding: Option<Option<u32>>) -> Option<Motion> {
        if !(self.search_hiding() || hiding.is_some() || self.search.motion.is_some()) || !crate::pages::windows_animates() {
            return None;
        }
        let mut motion = Motion { start: Instant::now(), progress: 0.0, loose: HashMap::new(), boxes: HashMap::new() };
        let mut capture = |app: &mut App| {
            for k in app.loose_view().keys() {
                motion.loose.insert(k.clone(), app.search_loose_alpha(k));
            }
            for b in &app.layout.boxes {
                let mut pose = BoxPose { gone: app.search_box_gone(b), ..Default::default() };
                if pose.gone < 0.999 && app.openness(b) > 0.01 {
                    let c = Self::content_rect(b);
                    for (k, r, a) in app.search_departing(b) {
                        pose.cells.insert(k.clone(), (r, a));
                    }
                    for (_, k, r) in app.box_cells_in(b, c.y, c.bottom()) {
                        let cell = app.search_cell(b, &k, app.box_glided(b, &k, r));
                        pose.cells.insert(k, cell);
                    }
                }
                motion.boxes.insert(b.id, pose);
            }
        };
        if self.multi_screen() {
            self.for_each_screen(capture);
        } else {
            capture(self);
        }
        Some(motion)
    }

    pub(super) fn finish_search_change(&mut self, hiding: Option<Option<u32>>, mut motion: Option<Motion>) {
        self.search.hiding = hiding;
        if let Some(m) = &mut motion {
            m.start = Instant::now();
            crate::anim::set(true);
        }
        self.search.motion = motion;
    }

    pub fn step_search_change(&mut self) {
        if let Some(m) = &mut self.search.motion {
            m.progress = progress(m.start.gone());
            if m.progress >= 1.0 {
                self.search.motion = None;
            }
        }
    }

    pub fn search_box_gone(&self, b: &BoxModel) -> f32 {
        let target = if self.search_hiding_all() && !self.box_matches(b) { 1.0 } else { 0.0 };
        let Some(m) = &self.search.motion else { return target };
        m.boxes.get(&b.id).map_or(target, |p| mix(p.gone, target, m.progress))
    }

    pub fn search_loose_alpha(&self, k: &ItemKey) -> f32 {
        let target = self.search_alpha(k);
        let Some(m) = &self.search.motion else { return target };
        m.loose.get(k).map_or(target, |a| mix(*a, target, m.progress))
    }

    pub fn search_cell(&self, b: &BoxModel, k: &ItemKey, rect: Rect) -> (Rect, f32) {
        let a = self.search_alpha(k);
        let Some(m) = &self.search.motion else { return (rect, a) };
        m.boxes.get(&b.id).map_or((rect, a), |p| p.cell(k, rect, a, m.progress))
    }

    /// The filter already removed these from the active tab. Draw them behind the matches.
    pub fn search_departing(&self, b: &BoxModel) -> impl Iterator<Item = (&ItemKey, Rect, f32)> {
        let m = self.search.motion.as_ref().filter(|_| self.search_hides_in(b.id));
        let fade = m.map_or(0.0, |m| 1.0 - m.progress);
        m.and_then(|m| m.boxes.get(&b.id))
            .into_iter()
            .flat_map(|p| &p.cells)
            .filter(|(k, _)| !self.search.set.contains(*k))
            .map(move |(k, &(r, a))| (k, r, a * fade))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_items_fade_and_reverse_from_the_last_frame() {
        let half = progress(CHANGE_S / 2.0);
        assert_eq!(half, 0.875);
        let gone = mix(0.0, 1.0, half);
        assert_eq!(mix(gone, 0.0, progress(0.0)), gone);
        assert!((mix(gone, 0.0, half) - 0.875 * 0.125).abs() < 1e-6);
        assert_eq!(mix(gone, 0.0, progress(CHANGE_S + 1.0)), 0.0);
    }

    #[test]
    fn interrupted_compaction_keeps_position_and_opacity() {
        let k = ItemKey::path("match");
        let from = Rect::new(120.0, 60.0, 80.0, 60.0);
        let to = Rect::new(20.0, 0.0, 80.0, 60.0);
        let mut pose = BoxPose::default();
        assert_eq!(pose.cell(&k, to, 1.0, 0.0), (to, 0.0));
        pose.cells.insert(k.clone(), (from, 0.4));
        let mid = pose.cell(&k, to, 1.0, 0.5);
        assert_eq!(mid.0, Rect::new(70.0, 30.0, 80.0, 60.0));
        assert!((mid.1 - 0.7).abs() < 0.0001);
        pose.cells.insert(k.clone(), mid);
        assert_eq!(pose.cell(&k, from, 1.0, 0.0), mid);
        assert_eq!(pose.cell(&k, from, 1.0, 1.0), (from, 1.0));
    }
}
