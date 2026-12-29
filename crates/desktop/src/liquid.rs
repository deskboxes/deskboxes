//! Liquid Glass on the desktop (`deskboxes_render::Recipe`): each piece of it is one picture, drawn
//! again when it moves, changes or what is behind it does, and only then.

use crate::app::App;
use deskboxes_core::model::Surface;
use deskboxes_core::Rect;
use deskboxes_render as r;
use r::{Bitmap, Dc, Kind, Material, RectF};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// A piece: where it is on the screen (1/16 px), its corners, what it is made of; whether it is only its
/// edge (over glass the compositor makes).
type Key = ([i32; 5], Material, bool);

struct Piece {
    b: Bitmap,
    to: RectF,
    /// The last frame it was in.
    turn: Cell<u32>,
}

/// What a screen has of it.
#[derive(Default)]
pub struct Liquid {
    /// The wallpaper, ready to be bent, and how many of its texels a pixel has.
    behind: Option<(r::Behind, f32)>,
    pieces: RefCell<HashMap<Key, Piece>>,
    turn: Cell<u32>,
}

impl Liquid {
    /// The wallpaper changed, or the graphics device: nothing of it holds any more.
    pub fn forget(&mut self) {
        self.behind = None;
        self.pieces.get_mut().clear();
    }

    /// A frame begins: what the last two did not have goes.
    pub fn next_frame(&self) {
        let now = self.turn.get().wrapping_add(1);
        self.turn.set(now);
        self.pieces.borrow_mut().retain(|_, p| now.wrapping_sub(p.turn.get()) <= 2);
    }
}

/// The material of `surface` (none: glass of the user's own).
pub fn made_of(surface: Surface, light: bool, own: Option<(u8, u8, u8)>, clear: Option<f32>) -> Option<Material> {
    let kind = match surface {
        Surface::Mica => Kind::Mica,
        Surface::Acrylic => Kind::Acrylic,
        Surface::Liquid => Kind::Liquid,
        Surface::Custom => return None,
    };
    Some(Material::new(kind, light, own).cleared(clear))
}

/// Whether letters on `m` are dark, where it is as bright as `on`. The theme's, as long as they can be
/// read: pieces side by side on one wallpaper have the same.
pub fn dark_letters(m: &Material, on: r::Color) -> bool {
    crate::widgets::gfx::lum(on) > if m.light { 0.42 } else { 0.74 }
}

/// How much of a soft shadow light letters need on glass as bright as `on`.
pub fn letter_shade(on: r::Color) -> f32 {
    ((crate::widgets::gfx::lum(on) - 0.3) / 0.35).clamp(0.0, 1.0) * 0.75
}

impl App {
    /// How much smaller than on the screen the wallpaper may be for the Liquid Glass this screen has: a
    /// clear one shows every pixel of it, one that blurs needs no more than every other. None: there is none.
    pub fn liquid_down(&self) -> Option<u32> {
        if self.glass_plain {
            return None;
        }
        let clearest = self.widget_materials().into_iter().chain(self.box_materials()).filter(|m| m.kind == Kind::Liquid).map(|m| m.clear).max()?;
        Some(if clearest > 55 { 1 } else { 2 })
    }

    /// The wallpaper made ready for the Liquid Glass there is (`ensure_backdrops`).
    pub fn ensure_liquid(&mut self) {
        let Some(down) = self.liquid_down() else {
            self.liquid.forget();
            return;
        };
        // (Kept smaller than that until now: read again, on a thread of its own. What there is does meanwhile.)
        if self.wall_kept > down && self.over_wallpaper {
            self.wallpaper_again();
        }
        let fine = 1.0 / down.max(self.wall_kept) as f32;
        if self.liquid.behind.as_ref().is_some_and(|(_, f)| *f == fine) {
            return;
        }
        let Some((img, bg, pos, mw, mh)) = &self.wall_src else { return };
        let (w, h, s) = (*mw as f32, *mh as f32, self.scale);
        let made = self.gpu.behind(r::rect(0.0, 0.0, w / s, h / s), fine * s, |dc| {
            r::fill_rect(dc, r::rect(0.0, 0.0, w / s, h / s), *bg)?;
            if let Some((b, (ow, oh))) = img {
                let d = r::wallpaper_rect(*pos, *ow as f32, *oh as f32, w, h);
                r::draw_bitmap(dc, b, RectF { left: d.left / s, top: d.top / s, right: d.right / s, bottom: d.bottom / s }, 1.0);
            }
            Ok(())
        });
        self.liquid.forget();
        match made {
            Ok(b) => self.liquid.behind = Some((b, fine)),
            Err(e) => log::warn!("liquid glass: the wallpaper: {e}"),
        }
    }

    /// Liquid Glass at `rr`, `a` of it there, over what was drawn so far. False: there is none to be had.
    pub fn liquid(&self, dc: &Dc, rr: Rect, rad: f32, m: Material, a: f32) -> r::R<bool> {
        // Over a live wallpaper the compositor makes the glass, and only its edge is drawn here.
        if self.glass_live() && a >= 0.999 {
            dc.material(crate::widgets::gfx::rf(rr), rad, m)?;
            if self.glass_up {
                return self.liquid_piece(dc, rr, rad, m, a, true);
            }
        }
        self.liquid_piece(dc, rr, rad, m, a, false)
    }

    fn liquid_piece(&self, dc: &Dc, rr: Rect, rad: f32, m: Material, a: f32, edge: bool) -> r::R<bool> {
        let behind = self.liquid.behind.as_ref().map(|b| &b.0).filter(|_| !edge);
        if behind.is_none() && !edge {
            return Ok(false);
        }
        let (ox, oy) = self.mon_offset();
        let on_wall = r::rect(rr.x - ox, rr.y - oy, rr.w, rr.h);
        let part = |v: f32| (v * self.scale * 16.0).round() as i32;
        let key = ([part(on_wall.left), part(on_wall.top), part(rr.w), part(rr.h), part(rad)], m, edge);
        let mut pieces = self.liquid.pieces.borrow_mut();
        let p = match pieces.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let Some(look) = m.liquid(rr.w.min(rr.h)) else { return Ok(false) };
                let (b, to) = match behind {
                    Some(behind) => self.gpu.liquid_glass(behind, on_wall, rad, &look, self.scale)?,
                    None => self.gpu.liquid_rim(on_wall, rad, &look, self.scale)?,
                };
                e.insert(Piece { b, to, turn: Cell::new(0) })
            }
        };
        p.turn.set(self.liquid.turn.get());
        dc.bitmap(&p.b, RectF { left: p.to.left + ox, top: p.to.top + oy, right: p.to.right + ox, bottom: p.to.bottom + oy }, None, a);
        Ok(true)
    }
}
