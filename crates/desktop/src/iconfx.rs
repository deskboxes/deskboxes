//! How icons are colored (Settings › Look › Icons; each box can differ, Settings › Boxes):
//! - tint: like tinted icons on a phone, every icon becomes shades of one color (the box's own,
//!   or a picked one): its dark parts a deep shade, its light parts a pale one, white nearly
//!   white with a touch of the color. The strength mixes it with the icon's own colors.
//! - blend into the wallpaper: icons and their names take the wallpaper's color right behind
//!   them, keep only their shading and turn see-through, so the desktop looks calm; pointing at
//!   a box brings its icons back (fading), and pointing at a desktop icon brings that icon back.
//! Recolored icons are made once per icon and color (`App::fx_bitmap`), not per frame.

use crate::app::{accent, App};
use crate::appearance::mix;
use deskboxes_core::select::Ramp;
use deskboxes_core::*;
use deskboxes_render::{rgba, Color};
use std::collections::HashMap;
use std::time::Instant;

/// How long the blended look takes to go, and to come back: Windows' normal time for its controls, and the
/// longest it has for anything.
const OUT_OF_WALL_S: f32 = 0.25;
const INTO_WALL_S: f32 = 0.33;

/// A level (0..1) that sets off at once and arrives softly. Turned around midway it goes on from where it is.
#[derive(Clone, Copy, Debug)]
struct Soft {
    from: f32,
    to: f32,
    secs: f32,
    t0: Instant,
}

impl Soft {
    fn at(v: f32, now: Instant) -> Self {
        Self { from: v, to: v, secs: OUT_OF_WALL_S, t0: now }
    }

    fn part(&self, now: Instant) -> f32 {
        (now.saturating_duration_since(self.t0).as_secs_f32() / self.secs).min(1.0)
    }

    fn value(&self, now: Instant) -> f32 {
        let left = 1.0 - self.part(now);
        self.to + (self.from - self.to) * left * left
    }

    fn running(&self, now: Instant) -> bool {
        self.from != self.to && self.part(now) < 1.0
    }

    fn go(&mut self, to: f32, now: Instant) {
        if to != self.to {
            let from = self.value(now);
            let whole = if to > from { OUT_OF_WALL_S } else { INTO_WALL_S };
            // (A short way back takes less, though not none.)
            *self = Self { from, to, secs: whole * (0.45 + 0.55 * (to - from).abs()), t0: now };
        }
    }
}

/// What a box shows only while pointed at (`Ramp`, as icon highlights), and how far it is out of the
/// wallpaper. Loose icons read the highlight directly, including when it reverses partway through.
#[derive(Default)]
pub struct BlendMotion {
    hovered: Option<u32>,
    /// The desktop has the keyboard.
    pub keys: bool,
    /// An icon, a box or an empty spot was clicked, or a key pressed for the icons, since it has.
    used: bool,
    /// Both: it is in use, and what blends in shows its full colors.
    focused: bool,
    boxes: Vec<(u32, Ramp, Soft)>,
    /// The desktop has the keyboard: all of them are out.
    focus: Option<Soft>,
    last_frame: Option<Instant>,
}

impl BlendMotion {
    fn step_boxes(&mut self, now: Instant, animate: bool) -> bool {
        if let Some(id) = self.hovered {
            if !self.boxes.iter().any(|(k, ..)| *k == id) {
                self.boxes.push((id, Ramp::at(0.0, now), Soft::at(0.0, now)));
            }
        }
        let mut moving = false;
        self.boxes.retain_mut(|(id, ramp, soft)| {
            let over = Some(*id) == self.hovered;
            let target = if over { 1.0 } else { 0.0 };
            if animate {
                ramp.go(target, now);
                soft.go(target, now);
            } else {
                *ramp = Ramp::at(target, now);
                *soft = Soft::at(target, now);
            }
            let running = ramp.running(now) || soft.running(now);
            moving |= running;
            over || running
        });
        moving
    }

    fn pointer_on(&self, id: u32) -> f32 {
        self.boxes.iter().find(|(k, ..)| *k == id).map_or(0.0, |(_, ramp, _)| {
            self.last_frame.map_or_else(|| ramp.target(), |now| ramp.value(now))
        })
    }

    fn out_of_wall(&self, id: u32) -> f32 {
        self.boxes.iter().find(|(k, ..)| *k == id).map_or(0.0, |(_, _, soft)| {
            self.last_frame.map_or(soft.to, |now| soft.value(now))
        })
    }

    fn out_of_wall_all(&self) -> f32 {
        self.focus.map_or(0.0, |f| self.last_frame.map_or(f.to, |now| f.value(now)))
    }
}

/// The slider defines the resting appearance. Hover only changes the mix
/// between that fixed appearance and full color.
#[derive(Clone, Copy, Default)]
pub struct Blend {
    strength: f32,
    weight: f32,
}

impl Blend {
    /// How much of the blended look there is (0..1).
    pub fn weight(self) -> f32 {
        self.weight
    }

    /// All of the blended look, or none of it.
    pub fn whole(self, blended: bool) -> Self {
        Self { weight: if blended { 1.0 } else { 0.0 }, ..self }
    }

    pub fn amount(self) -> f32 {
        self.strength * self.weight
    }

    pub fn color(self) -> f32 {
        1.0 - (1.0 - original(self.strength)) * self.weight
    }

    pub fn strength(self) -> f32 {
        self.strength
    }

    /// The two looks can hide different amounts of the layer beneath.
    /// Crossfade those remaining contributions, so a nearly opaque box
    /// doesn't flash sharp wallpaper halfway through the transition.
    pub fn layer(self, normal: f32, blended: f32) -> (f32, Self) {
        let opacity = normal + (blended - normal) * self.weight;
        let a = (1.0 - self.weight) * (1.0 - normal);
        let b = self.weight * (1.0 - blended);
        let weight = if a + b > 0.0 { b / (a + b) } else { 0.0 };
        (opacity, Self { weight, ..self })
    }

    pub fn icon_layers(self) -> (f32, f32) {
        let (top, below) = self.layer(0.0, detail(self.strength));
        (below.color(), top)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Backing {
    Desktop,
    BlendedBox,
    OriginalBox,
}

// Enabling a specific box always blends the entire box. The global
// icons-only option applies to boxes that inherit the setting.
fn box_backing(choice: &str, include_boxes: bool) -> Backing {
    if choice == "on" || (choice != "off" && include_boxes) { Backing::BlendedBox } else { Backing::OriginalBox }
}

/// How one icon is drawn: tinted (color, strength), and how far it blends into the wallpaper.
#[derive(Clone, Copy)]
pub struct IconFx {
    pub tint: Option<(Color, f32)>,
    pub blend: Blend,
    pub backing: Backing,
}

impl IconFx {
    pub const NONE: IconFx = IconFx { tint: None, blend: Blend { strength: 0.0, weight: 0.0 }, backing: Backing::OriginalBox };
}

/// Gaussian standard deviation in DIPs. A static desktop reuses the box
/// backdrop. Individual live icons only need to soften nearby details.
pub const BLEND_BLUR: i32 = 16;
pub const LIVE_ICON_BLUR: f32 = 5.0;

/// Shed the original hues early. The upper end of the slider softens the
/// remaining monochrome detail without making an icon disappear.
pub fn original(t: f32) -> f32 {
    (1.0 - t).powi(3)
}

pub fn detail(t: f32) -> f32 {
    (1.0 - original(t)) * (0.90 - 0.46 * t * t)
}

fn shade(a: Color, k: f32) -> Color {
    Color { r: a.r * k, g: a.g * k, b: a.b * k, a: 1.0 }
}

const WHITE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

/// Lightness 0, .25, .5, .75, 1 → the tint's shades.
pub fn tint_ramp(t: Color) -> [Color; 5] {
    [shade(t, 0.16), shade(t, 0.55), mix(t, WHITE, 0.0), mix(t, WHITE, 0.42), mix(t, WHITE, 0.8)]
}

/// Map the icon's luminance to local wallpaper shades. Lift dark details
/// out of shadows. On bright backgrounds deepen the low end instead.
pub fn blend_ramp(c: Color) -> [Color; 5] {
    let light = ((luma(c) - 0.38) / 0.44).clamp(0.0, 1.0);
    let dark = [0.07, 0.19, 0.31, 0.46, 0.62];
    let bright = [shade(c, 0.22), shade(c, 0.52), shade(c, 0.87), mix(c, WHITE, 0.44), mix(c, WHITE, 0.92)];
    // Even a plain white document needs a silhouette on near-white wallpaper.
    let glare = ((luma(c) - 0.84) / 0.16).clamp(0.0, 1.0);
    let paper = [0.09, 0.22, 0.38, 0.53, 0.68];
    std::array::from_fn(|i| {
        let tone = mix(mix(c, WHITE, dark[i]), bright[i], light);
        mix(tone, shade(c, paper[i]), glare)
    })
}

fn luma(c: Color) -> f32 {
    0.299 * c.r + 0.587 * c.g + 0.114 * c.b
}

/// Keep the lettering light as the wallpaper changes. Contrast comes from
/// the shadow and the surface, even while the icon's original color returns.
pub fn blend_text(c: Color, fade: Blend) -> Color {
    mix(WHITE, c, 0.21 * (1.0 - fade.color()))
}

/// Names sit closer to the icon shades than the title. Sample behind the
/// letters themselves and keep a little more opacity over bright wallpaper.
pub fn blend_name(wall: Color, fade: Blend) -> Color {
    let tint = 0.32 * (1.0 - fade.color());
    let opacity = 1.0 - (0.50 - 0.12 * luma(wall)) * fade.amount();
    Color { a: opacity, ..mix(WHITE, wall, tint) }
}

/// Fade toward a deep shade of the same wallpaper sample as the lettering.
pub fn blend_shadow(wall: Color, fade: Blend) -> Color {
    let tint = 0.32 * (1.0 - fade.color());
    Color { a: 1.0 - 0.24 * fade.amount(), ..shade(wall, tint) }
}

/// Recolored icons (tinted, blended into the wallpaper's color), by icon id, color and kind:
/// held to a byte budget, the ones used longest ago going first (a few at a time, so icons in
/// view are kept), and those of icons that are gone let go.
#[derive(Default)]
pub struct FxCache {
    map: HashMap<(u32, u32, u8), (deskboxes_render::Bitmap, usize, u64)>,
    bytes: usize,
    tick: u64,
}

impl FxCache {
    /// GPU memory for recolored icons, at most.
    // (24 MB was tried: with hundreds of tinted icons at 150 % the ones in view no longer fit, and
    // they were recolored again every frame.)
    const BUDGET: usize = 96 << 20;

    pub fn get(&mut self, k: &(u32, u32, u8)) -> Option<deskboxes_render::Bitmap> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(k).map(|(b, _, used)| {
            *used = t;
            b.clone()
        })
    }

    pub fn insert(&mut self, k: (u32, u32, u8), b: deskboxes_render::Bitmap) {
        let sz = unsafe { b.GetPixelSize() };
        let n = (sz.width as usize * sz.height as usize * 4).max(1);
        if self.bytes + n > Self::BUDGET {
            // The quarter used longest ago goes (not all: the icons in view stay made).
            let mut by_age: Vec<((u32, u32, u8), u64, usize)> = self.map.iter().map(|(k, (_, n, t))| (*k, *t, *n)).collect();
            by_age.sort_unstable_by_key(|e| e.1);
            let target = Self::BUDGET * 3 / 4;
            for (old, _, size) in by_age {
                if self.bytes + n <= target {
                    break;
                }
                self.map.remove(&old);
                self.bytes -= size;
            }
        }
        self.store(k, b, n);
    }

    fn store(&mut self, k: (u32, u32, u8), b: deskboxes_render::Bitmap, n: usize) {
        self.tick += 1;
        if let Some((_, old, _)) = self.map.insert(k, (b, n, self.tick)) {
            self.bytes -= old;
        }
        self.bytes += n;
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }

    // Covers are trimmed after recording all screens, so even a working set
    // larger than the budget never evicts itself halfway through a frame.
    pub fn insert_cover(&mut self, id: u32, color: u32, b: deskboxes_render::Bitmap) {
        let sz = unsafe { b.GetPixelSize() };
        self.store((id, color, 0), b, sz.width as usize * sz.height as usize * 4);
    }

    pub fn tick(&self) -> u64 { self.tick }

    pub fn trim_covers(&mut self, before: u64) {
        const BUDGET: usize = 24 << 20;
        if self.bytes <= BUDGET || before == self.tick { return; }
        let mut cold: Vec<_> = self.map.iter().filter(|(_, (_, _, t))| *t <= before).map(|(k, (_, n, t))| (*t, *k, *n)).collect();
        cold.sort_unstable();
        for (_, k, n) in cold {
            if self.bytes <= BUDGET * 3 / 4 { break; }
            self.map.remove(&k);
            self.bytes -= n;
        }
    }

    /// Let go of the recolored copies of icons no longer in use.
    pub fn retain_icons(&mut self, live: impl Fn(u32) -> bool) {
        let mut freed = 0;
        self.map.retain(|(id, _, _), (_, n, _)| {
            let keep = live(*id);
            if !keep {
                freed += *n;
            }
            keep
        });
        self.bytes -= freed;
    }
}

/// Pack a color to 5 bits per channel (cache key) and back.
pub fn quantize(c: Color) -> (u32, Color) {
    let q = |v: f32| ((v.clamp(0.0, 1.0) * 255.0) as u32) >> 3;
    let (r, g, b) = (q(c.r), q(c.g), q(c.b));
    let f = |v: u32| (v << 3 | v >> 2) as f32 / 255.0;
    ((r << 10) | (g << 5) | b, Color { r: f(r), g: f(g), b: f(b), a: 1.0 })
}

/// "#RRGGBB" → color.
pub fn hex(s: &str) -> Option<Color> {
    let h = s.trim_start_matches('#');
    let x = u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6)?;
    Some(rgba((x >> 16) as u8, (x >> 8) as u8, x as u8, 1.0))
}

impl App {
    /// The tint a box's icons take (its own choice, else the one for all boxes).
    fn tint_of(&self, b: Option<&BoxModel>) -> Option<Color> {
        let own = b.map(|b| b.tint.as_str()).unwrap_or("");
        let pick = if own.is_empty() { self.settings.icons.tint.as_str() } else { own };
        match pick {
            "" | "off" => None,
            // (An icon on the desktop has no box: it keeps its own colors. It took the accent.)
            "box" => match b {
                None => None,
                Some(b) => match App::box_color(b) {
                    Some(c) => Some(rgba(c.r, c.g, c.b, 1.0)),
                    None => {
                        let (r, g, bb) = accent();
                        Some(rgba(r, g, bb, 1.0))
                    }
                },
            },
            h => hex(h),
        }
    }

    fn blends(&self, b: Option<&BoxModel>) -> bool {
        // Above the windows there is no wallpaper to blend into: the boxes' own look.
        if self.is_above() {
            return false;
        }
        match b.map(BoxModel::blending).unwrap_or("") {
            "on" => true,
            "off" => false,
            _ => self.settings.icons.blend,
        }
    }

    /// Advance once before any screen draws so every part of a box uses
    /// exactly the same mix. Idle time must never count toward a new fade.
    pub fn step_blend(&mut self, now: Instant) {
        let s = &self.settings.icons;
        let animate = crate::pages::windows_animates();
        let m = &mut self.blend_motion;
        let mut moving = m.step_boxes(now, animate);
        let to = if m.focused { 1.0 } else { 0.0 };
        let focus = m.focus.get_or_insert(Soft::at(0.0, now));
        if animate && s.full_when_active {
            focus.go(to, now);
        } else {
            *focus = Soft::at(to, now);
        }
        moving |= focus.running(now);
        m.last_frame = moving.then_some(now);
    }

    pub fn pointer_on(&self, id: u32) -> f32 {
        self.blend_motion.pointer_on(id)
    }

    /// An icon, a box or an empty spot of the desktop was clicked, or a key pressed for the icons.
    pub fn desk_used(&mut self) {
        if !self.blend_motion.used {
            self.blend_motion.used = true;
            // (Else the click brings the keyboard, in a moment.)
            if self.blend_motion.keys {
                self.set_desk_active(true);
            }
        }
    }

    /// The desktop has the keyboard, or no longer.
    pub fn set_desk_active(&mut self, on: bool) {
        // (The labels of selected names are gray while something else is used.)
        if self.blend_motion.keys != on && self.settings.select.apart() && !self.sel.set.is_empty() {
            self.invalidate();
        }
        self.blend_motion.keys = on;
        // (It also gets it by itself, as when Start closes: nobody uses it yet.)
        self.blend_motion.used &= on;
        let on = on && self.blend_motion.used;
        if self.blend_motion.focused != on {
            self.blend_motion.focused = on;
            if self.settings.icons.full_when_active && (self.blends(None) || self.layout.boxes.iter().any(|b| self.blends(Some(b)))) {
                self.invalidate();
            } else {
                self.blend_motion.focus = Some(Soft::at(if on { 1.0 } else { 0.0 }, crate::beat::now()));
            }
        }
    }

    fn blend_at(&self, hover: f32, strength: f32) -> Blend {
        let s = &self.settings.icons;
        let desk = if s.full_when_active { self.blend_motion.out_of_wall_all() } else { 0.0 };
        let pointer = if s.full_on_hover { hover } else { 0.0 };
        Blend {
            strength,
            weight: (1.0 - pointer) * (1.0 - desk) * (1.0 - self.search_unblend()),
        }
    }

    /// How far a box blends in when it does (None: a loose icon).
    fn blend_strength(&self, b: Option<&BoxModel>) -> f32 {
        b.and_then(BoxModel::blend_strength).unwrap_or(self.settings.icons.blend_strength).clamp(0.0, 1.0)
    }

    /// A box's blending now. While one of its two looks is painted (`paint_box`): that one.
    fn blend_now(&self, b: &BoxModel) -> Blend {
        let now = self.blend_at(self.blend_motion.out_of_wall(b.id), self.blend_strength(Some(b)));
        match self.blend_look.get() {
            Some((id, blended)) if id == b.id => now.whole(blended),
            _ => now,
        }
    }

    // Unlike the animated strength, this stays stable through hover and focus.
    pub fn blends_labels(&self, b: &BoxModel) -> bool {
        self.blend_strength(Some(b)) > 0.0 && self.blends(Some(b))
    }

    pub fn blends_surface(&self, b: &BoxModel) -> bool {
        self.blends_labels(b) && box_backing(b.blending(), self.settings.icons.blend_boxes) == Backing::BlendedBox
    }

    /// How far a box's own background and title blend in (0 = not at all).
    pub fn box_blend(&self, b: &BoxModel) -> Blend {
        if self.blends_surface(b) {
            self.blend_now(b)
        } else {
            Blend::default()
        }
    }

    /// The pointer moved: the box it is on brings its icons back.
    pub fn blend_pointer(&mut self, p: Pt) {
        // From where its resize edge starts, just outside it (as `hit_test`).
        // (Not one behind the sidebar: the pointer is on that.)
        let on = self.box_at(p, crate::app::EDGE / 2.0, None).filter(|_| !self.side_covers(p)).map(|(b, _)| b.id);
        // The box whose menu is up stays as if pointed at until the menu closes.
        let on = self.menu_open_box().or(on);
        if on != self.blend_motion.hovered {
            // Frames only when the box left or entered shows it (its icons or itself blend and
            // come back on hover); else the new state holds at once.
            let s = &self.settings.icons;
            let shows = [on, self.blend_motion.hovered].into_iter().flatten().filter_map(|id| self.box_by_id(id)).any(|b| {
                let look = self.look_of(b);
                look.titles_on_hover || look.scroll_on_hover || (s.full_on_hover && self.blends(Some(b)))
            });
            self.blend_motion.hovered = on;
            if shows {
                self.invalidate();
            } else if self.blend_motion.last_frame.is_none() {
                self.blend_motion.step_boxes(Instant::now(), false);
            }
        }
    }

    pub fn blend_animating(&self) -> bool {
        self.blend_motion.last_frame.is_some()
    }

    /// A box reveals all its icons together. Resolve its blending choice
    /// once for the visible grid, including search results.
    pub fn box_icon_fx(&self, b: &BoxModel) -> IconFx {
        let s = &self.settings.icons;
        IconFx {
            tint: self.tint_of(Some(b)).map(|t| (t, s.tint_strength.clamp(0.0, 1.0))),
            blend: if self.blends(Some(b)) { self.blend_now(b) } else { Blend::default() },
            backing: box_backing(b.blending(), s.blend_boxes),
        }
    }

    pub fn desktop_icon_fx(&self, k: &ItemKey) -> IconFx {
        let s = &self.settings.icons;
        if !s.desktop {
            return IconFx::NONE;
        }
        let blend = if self.blends(None) && !self.sel.is_selected(k) {
            self.blend_at(self.highlight_of(k).0, self.blend_strength(None))
        } else {
            Blend::default()
        };
        IconFx {
            tint: self.tint_of(None).map(|t| (t, s.tint_strength.clamp(0.0, 1.0))),
            blend,
            backing: Backing::Desktop,
        }
    }

    /// The icon `id` (bitmap `src`) recolored: kind 0 = tinted with `c`, 1 = blended into
    /// wallpaper color `c`. Made once and cached.
    pub fn fx_bitmap(&self, id: u32, src: &deskboxes_render::Bitmap, c: Color, kind: u8) -> Option<deskboxes_render::Bitmap> {
        let (q, cq) = quantize(c);
        let key = (id, q, kind);
        if let Some(b) = self.fx_cache.borrow_mut().get(&key) {
            return Some(b);
        }
        let ramp = if kind == 0 { tint_ramp(cq) } else { blend_ramp(cq) };
        let b = self.gpu.recolor(src, ramp).map_err(|e| log::warn!("recolor icon: {e}")).ok()?;
        self.fx_cache.borrow_mut().insert(key, b.clone());
        Some(b)
    }

    /// The wallpaper's color behind a point (surface DIPs), from a small blurred copy.
    pub fn wall_color_at(&self, p: Pt) -> Color {
        let mut g = self.wall_grid.borrow_mut();
        let Some((w, h, px, step)) = &*g.get_or_insert_with(|| self.make_wall_grid()) else { return rgba(128, 128, 128, 1.0) };
        let (ox, oy) = self.mon_offset();
        let x = (((p.x - ox) * self.scale / step).floor().max(0.0) as u32).min(w.saturating_sub(1));
        let y = (((p.y - oy) * self.scale / step).floor().max(0.0) as u32).min(h.saturating_sub(1));
        let i = ((y * w + x) * 4) as usize;
        let c = match px.get(i..i + 4) {
            Some(b) => rgba(b[2], b[1], b[0], 1.0),
            None => return rgba(128, 128, 128, 1.0),
        };
        // A heavily blurred wallpaper averages toward grey: bring its hue back a little.
        let l = 0.299 * c.r + 0.587 * c.g + 0.114 * c.b;
        let sat = |v: f32| (l + (v - l) * 1.4).clamp(0.0, 1.0);
        Color { r: sat(c.r), g: sat(c.g), b: sat(c.b), a: 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossfade_preserves_both_endpoints_without_a_midpoint_dip() {
        for strength in [0.0, 0.1, 0.5, 0.8, 1.0] {
            for weight in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let fade = Blend { strength, weight };
                let (bottom, top) = fade.icon_layers();
                let expected = 1.0 - weight + weight * original(strength) * (1.0 - detail(strength));
                assert!((bottom * (1.0 - top) - expected).abs() < 1e-6);
                assert_eq!(top, weight * detail(strength));
                assert!((fade.color() - (1.0 - weight + weight * original(strength))).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn box_color_tracks_highlight_on_enter_leave_and_reversal() {
        let start = Instant::now();
        let mut motion = BlendMotion::default();
        let mut highlight = Ramp::at(0.0, start);
        for (ms, hovered) in [
            (0, Some(1)), (40, Some(1)), (120, Some(2)), (160, Some(3)),
            (195, Some(1)), (240, Some(1)), (320, None), (400, None), (520, None), (536, None), (800, None),
        ] {
            let now = start + std::time::Duration::from_millis(ms);
            motion.hovered = hovered;
            motion.last_frame = motion.step_boxes(now, true).then_some(now);
            highlight.go(if hovered == Some(1) { 1.0 } else { 0.0 }, now);
            assert!((motion.pointer_on(1) - highlight.value(now)).abs() < 1e-6);
            if ms == 520 {
                assert_eq!(motion.pointer_on(1), 0.0);
            }
            if ms == 195 {
                assert!(motion.pointer_on(2) > 0.0 && motion.pointer_on(3) > 0.0);
            }
        }
        assert!(motion.boxes.is_empty() && motion.last_frame.is_none());
    }

    /// It sets off at once, arrives softly and never jumps, turned around midway neither.
    #[test]
    fn a_box_leaves_the_wallpaper_at_once_and_arrives_softly() {
        let start = Instant::now();
        let at = |ms: u64| start + std::time::Duration::from_millis(ms);
        let mut s = Soft::at(0.0, start);
        s.go(1.0, start);
        // (A frame in it can be seen, and the last ones are the smallest.)
        assert!(s.value(at(16)) > 0.1 && s.value(at(50)) > 0.33 && s.value(at(234)) > 0.99);
        let mut last = 0.0;
        for ms in 1..=900 {
            match ms {
                110 | 450 => s.go(0.0, at(ms)),
                170 => s.go(1.0, at(ms)),
                _ => {}
            }
            let v = s.value(at(ms));
            assert!((0.0..=1.0).contains(&v) && (v - last).abs() < 0.013, "{ms} ms: {last} to {v}");
            if ms == 449 {
                assert_eq!(v, 1.0);
            }
            last = v;
        }
        assert!(s.running(at(775)) && !s.running(at(781)));
        assert_eq!(s.value(at(781)), 0.0);
    }

    #[test]
    fn disabled_animation_settles_a_hover_immediately() {
        let now = Instant::now();
        let mut motion = BlendMotion { hovered: Some(1), ..Default::default() };
        assert!(motion.step_boxes(now, true));
        assert!(!motion.step_boxes(now, false));
        assert_eq!(motion.pointer_on(1), 1.0);
        motion.hovered = None;
        assert!(!motion.step_boxes(now, false));
        assert_eq!(motion.pointer_on(1), 0.0);
    }

    #[test]
    fn individual_box_blending_overrides_icons_only() {
        assert!(box_backing("on", false) == Backing::BlendedBox);
        assert!(box_backing("off", true) == Backing::OriginalBox);
        assert!(box_backing("", false) == Backing::OriginalBox);
        assert!(box_backing("", true) == Backing::BlendedBox);
    }

    #[test]
    fn reveal_restores_color_and_full_blend_retains_detail() {
        assert_eq!((original(0.0), detail(0.0)), (1.0, 0.0));
        assert!(original(0.8) < 0.01);
        assert_eq!(original(1.0), 0.0);
        assert!(detail(0.8) > detail(1.0) && detail(1.0) > 0.4);
        for c in [WHITE, rgba(0, 0, 0, 1.0), rgba(160, 20, 108, 1.0)] {
            let ramp = blend_ramp(c);
            assert!(ramp.windows(2).all(|pair| luma(pair[1]) > luma(pair[0])));
            assert!((luma(ramp[4]) - luma(c)).abs() > 0.2);
        }
    }

    fn resting(strength: f32) -> Blend {
        Blend { strength, weight: 1.0 }
    }

    #[test]
    fn names_and_shadows_follow_the_same_hover_curve() {
        let wall = rgba(43, 61, 110, 1.0);
        let fade = Blend { strength: 0.8, weight: 0.25 };
        for color in [blend_text, blend_name, blend_shadow] {
            let from = color(wall, resting(0.8));
            let to = color(wall, Blend::default());
            let actual = color(wall, fade);
            assert!((actual.r - (from.r * 0.25 + to.r * 0.75)).abs() < 1e-6);
            assert!((actual.a - (from.a * 0.25 + to.a * 0.75)).abs() < 1e-6);
        }
    }

    #[test]
    fn names_pick_up_wallpaper_hue_and_fade_without_losing_their_highlights() {
        let pink = rgba(209, 42, 124, 1.0);
        let blue = rgba(36, 90, 215, 1.0);
        let a = blend_name(pink, resting(0.8));
        let b = blend_name(blue, resting(0.8));
        assert!(a.r > a.b && b.b > b.r);
        assert!(a.r.min(a.g).min(a.b) > 0.68 && (0.6..0.7).contains(&a.a));
        assert!(blend_name(WHITE, resting(1.0)).a > blend_name(blue, resting(1.0)).a);
        assert_eq!(blend_name(pink, resting(0.0)), WHITE);
    }

    #[test]
    fn shadow_takes_the_same_hue_but_stays_darker() {
        let wall = rgba(211, 61, 108, 1.0);
        let shadow = blend_shadow(wall, resting(0.8));
        assert!(shadow.r > shadow.b && shadow.b > shadow.g);
        assert!(luma(shadow) < luma(wall) && shadow.a < 1.0);
        assert_eq!(blend_shadow(wall, resting(0.0)), rgba(0, 0, 0, 1.0));
    }

    #[test]
    fn lettering_stays_light_on_bright_and_dark_wallpaper_through_reveal() {
        for c in [WHITE, rgba(0, 0, 0, 1.0), rgba(252, 206, 47, 1.0), rgba(41, 58, 143, 1.0)] {
            for t in [0.0, 0.1, 0.5, 0.8, 1.0] {
                let text = blend_text(c, resting(t));
                assert!(text.r.min(text.g).min(text.b) >= 0.78);
                assert_eq!(text.a, 1.0);
            }
            assert_eq!(blend_text(c, resting(0.0)), WHITE);
        }
    }
}
