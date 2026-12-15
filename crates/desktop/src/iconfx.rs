//! How icons are colored (Settings › Look › Icons; each box can differ, Settings › Boxes):
//! - tint: like tinted icons on a phone, every icon becomes shades of one color (the box's own,
//!   or a picked one): its dark parts a deep shade, its light parts a pale one, white nearly
//!   white with a touch of the color. The strength mixes it with the icon's own colors.
//! - blend into the wallpaper: icons and their names take the wallpaper's color right behind
//!   them, keep only their shading and turn see-through, so the desktop looks calm; pointing at
//!   a box brings its icons back (fading), and pointing at a desktop icon brings that icon back.
//! Recolored icons are made once per icon and color (`App::fx_bitmap`), not per frame.

use crate::app::{accent, ease_out, App};
use crate::appearance::mix;
use deskboxes_core::*;
use deskboxes_render::{rgba, Color};
use std::collections::HashMap;
use std::time::Instant;

/// Icons coming back (or blending in again) when the pointer enters (or leaves) a box, s.
const REVEAL_S: f32 = 0.22;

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
    /// Blending into the wallpaper, 0..1.
    pub blend: f32,
    pub backing: Backing,
}

impl IconFx {
    pub const NONE: IconFx = IconFx { tint: None, blend: 0.0, backing: Backing::OriginalBox };
}

/// Gaussian standard deviation in DIPs, shared by the glass and the icon masks.
pub const BLEND_BLUR: i32 = 16;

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
pub fn blend_text(c: Color, strength: f32) -> Color {
    mix(WHITE, c, 0.21 * (1.0 - original(strength)))
}

/// Names sit closer to the icon shades than the title. Sample behind the
/// letters themselves and keep a little more opacity over bright wallpaper.
pub fn blend_name(wall: Color, strength: f32) -> Color {
    let tint = 0.32 * (1.0 - original(strength));
    let opacity = 1.0 - (0.50 - 0.12 * luma(wall)) * strength;
    Color { a: opacity, ..mix(WHITE, wall, tint) }
}

/// Fade toward a deep shade of the same wallpaper sample as the lettering.
pub fn blend_shadow(wall: Color, strength: f32) -> Color {
    let tint = 0.32 * (1.0 - original(strength));
    Color { a: 1.0 - 0.24 * strength, ..shade(wall, tint) }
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

/// A start time whose fade is already over.
fn settled() -> Instant {
    let now = Instant::now();
    now.checked_sub(std::time::Duration::from_secs_f32(REVEAL_S * 2.0)).unwrap_or(now)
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
        match b.map(|b| b.blend.as_str()).unwrap_or("") {
            "on" => true,
            "off" => false,
            _ => self.settings.icons.blend,
        }
    }

    /// How far the pointer is on box `id` (0..1, fading in and out).
    pub fn pointer_on(&self, id: u32) -> f32 {
        let (cur, prev, t0) = self.blend_hover;
        let t = ease_out(t0.elapsed().as_secs_f32() / REVEAL_S);
        if cur == Some(id) {
            t
        } else if prev == Some(id) {
            1.0 - t
        } else {
            0.0
        }
    }

    /// How far the desktop is "in use" (0..1, fading).
    fn desk_in_use(&self) -> f32 {
        let (on, t0) = self.desk_active;
        let t = ease_out(t0.elapsed().as_secs_f32() / REVEAL_S);
        if on {
            t
        } else {
            1.0 - t
        }
    }

    /// The desktop got or lost the keyboard focus.
    pub fn set_desk_active(&mut self, on: bool) {
        if self.desk_active.0 != on {
            // (Nothing blends that would show it: settled at once, no frames.)
            let shows = self.settings.icons.full_when_active && (self.blends(None) || self.layout.boxes.iter().any(|b| self.blends(Some(b))));
            self.desk_active = (on, if shows { Instant::now() } else { settled() });
            if shows {
                crate::anim::set(true);
                self.invalidate();
            }
        }
    }

    /// How far a box's icons are back from blending (0 = blended, 1 = back), fading.
    fn revealed(&self, id: u32) -> f32 {
        let s = &self.settings.icons;
        let hover = if s.full_on_hover { self.pointer_on(id) } else { 0.0 };
        let desk = if s.full_when_active { self.desk_in_use() } else { 0.0 };
        hover.max(desk)
    }

    // Unlike the animated strength, this stays stable through hover and focus.
    pub fn blends_labels(&self, b: &BoxModel) -> bool {
        self.settings.icons.blend_strength > 0.0 && self.blends(Some(b))
    }

    pub fn blends_surface(&self, b: &BoxModel) -> bool {
        self.blends_labels(b) && box_backing(&b.blend, self.settings.icons.blend_boxes) == Backing::BlendedBox
    }

    /// How far a box's own background and title blend in (0 = not at all).
    pub fn box_blend(&self, b: &BoxModel) -> f32 {
        let s = &self.settings.icons;
        if !self.blends_surface(b) {
            return 0.0;
        }
        s.blend_strength.clamp(0.0, 1.0) * (1.0 - self.revealed(b.id)) * (1.0 - self.search_unblend())
    }

    /// The pointer moved: the box it is on brings its icons back.
    pub fn blend_pointer(&mut self, p: Pt) {
        // From where its resize edge starts, just outside it (as `hit_test`).
        let on = self.box_at(p, crate::app::EDGE / 2.0, None).map(|(b, _)| b.id);
        // The box whose menu is up stays as if pointed at until the menu closes.
        let on = self.menu_open_box().or(on);
        if on != self.blend_hover.0 {
            // Frames only when the box left or entered shows it (its icons or itself blend and
            // come back on hover); else the new state holds at once.
            let s = &self.settings.icons;
            let look = &self.settings.look;
            let shows = look.titles_on_hover || look.scroll_on_hover
                || (s.full_on_hover && [on, self.blend_hover.0].into_iter().flatten().any(|id| self.box_by_id(id).is_some_and(|b| self.blends(Some(b)))));
            self.blend_hover = (on, self.blend_hover.0, if shows { Instant::now() } else { settled() });
            if shows {
                crate::anim::set(true);
                self.invalidate();
            }
        }
    }

    pub fn blend_animating(&self) -> bool {
        self.blend_hover.2.elapsed().as_secs_f32() < REVEAL_S || self.desk_active.1.elapsed().as_secs_f32() < REVEAL_S
    }

    /// How the icon in `cell` is drawn: in box `b` (None: on the desktop).
    pub fn icon_fx(&self, b: Option<&BoxModel>, k: &ItemKey) -> IconFx {
        let s = &self.settings.icons;
        if b.is_none() && !s.desktop {
            return IconFx::NONE;
        }
        let tint = self.tint_of(b);
        let blend = if self.blends(b) {
            let back = match b {
                Some(b) => self.revealed(b.id),
                None => {
                    let on = if (s.full_on_hover && self.hover.as_ref() == Some(k)) || self.sel.is_selected(k) { 1.0 } else { 0.0 };
                    let desk = if s.full_when_active { self.desk_in_use() } else { 0.0 };
                    f32::max(on, desk)
                }
            };
            s.blend_strength.clamp(0.0, 1.0) * (1.0 - back) * (1.0 - self.search_unblend())
        } else {
            0.0
        };
        if tint.is_none() && blend <= 0.0 {
            return IconFx::NONE;
        }
        IconFx {
            tint: tint.map(|t| (t, s.tint_strength.clamp(0.0, 1.0))),
            blend,
            backing: match b {
                None => Backing::Desktop,
                Some(b) => box_backing(&b.blend, s.blend_boxes),
            },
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

    #[test]
    fn names_pick_up_wallpaper_hue_and_fade_without_losing_their_highlights() {
        let pink = rgba(209, 42, 124, 1.0);
        let blue = rgba(36, 90, 215, 1.0);
        let a = blend_name(pink, 0.8);
        let b = blend_name(blue, 0.8);
        assert!(a.r > a.b && b.b > b.r);
        assert!(a.r.min(a.g).min(a.b) > 0.68 && (0.6..0.7).contains(&a.a));
        assert!(blend_name(WHITE, 1.0).a > blend_name(blue, 1.0).a);
        assert_eq!(blend_name(pink, 0.0), WHITE);
    }

    #[test]
    fn shadow_takes_the_same_hue_but_stays_darker() {
        let wall = rgba(211, 61, 108, 1.0);
        let shadow = blend_shadow(wall, 0.8);
        assert!(shadow.r > shadow.b && shadow.b > shadow.g);
        assert!(luma(shadow) < luma(wall) && shadow.a < 1.0);
        assert_eq!(blend_shadow(wall, 0.0), rgba(0, 0, 0, 1.0));
    }

    #[test]
    fn lettering_stays_light_on_bright_and_dark_wallpaper_through_reveal() {
        for c in [WHITE, rgba(0, 0, 0, 1.0), rgba(252, 206, 47, 1.0), rgba(41, 58, 143, 1.0)] {
            for t in [0.0, 0.1, 0.5, 0.8, 1.0] {
                let text = blend_text(c, t);
                assert!(text.r.min(text.g).min(text.b) >= 0.78);
                assert_eq!(text.a, 1.0);
            }
            assert_eq!(blend_text(c, 0.0), WHITE);
        }
    }
}
