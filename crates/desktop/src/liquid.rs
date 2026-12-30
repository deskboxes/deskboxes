//! Glass on the desktop (`deskboxes_render::Recipe`): each piece of it is one picture, drawn
//! again when it moves, changes or what is behind it does, and only then.

use crate::app::App;
use deskboxes_core::model::Surface;
use deskboxes_core::{Pt, Rect};
use deskboxes_render as r;
use r::{Bitmap, Dc, Kind, Material, RectF};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// A piece: where it is on the screen (1/16 px), its corners, what it is made of.
type Key = ([i32; 5], Material);

struct Piece {
    b: Bitmap,
    to: RectF,
    /// What it was drawn from: where it is on the wallpaper, its corners, its look.
    from: (RectF, f32, r::Recipe),
    /// The last frame it was in.
    turn: Cell<u32>,
}

/// What a screen has of it.
#[derive(Default)]
pub struct Liquid {
    /// The wallpaper, ready to be bent, and how many of its texels a pixel has.
    pub behind: Option<(r::Behind, f32)>,
    pieces: RefCell<HashMap<Key, Piece>>,
    turn: Cell<u32>,
    /// The colors of the windows behind (boxes above them), None on the desktop.
    windows: Option<Colors>,
    /// What the desktop has of all that, while the boxes are above other windows.
    desk: Option<Box<Liquid>>,
}

/// The colors of the windows behind the boxes: a small grid of them (how much of each cell they cover last),
/// and how many pixels wide a cell is.
struct Colors {
    w: usize,
    cells: Vec<[f32; 4]>,
    step: f32,
}

impl Colors {
    /// Of `cap`, a picture of the screen at `1/down` that is transparent where no window is.
    fn of(cap: &deskboxes_core::snapshot::IconImage, down: u32) -> Self {
        const CELL: usize = 64;
        let n = (CELL / down.max(1) as usize).max(1);
        let (pw, w, h) = (cap.w as usize, (cap.w as usize).div_ceil(n).max(1), (cap.h as usize).div_ceil(n).max(1));
        let mut cells = vec![[0.0f32; 4]; w * h];
        let mut all = vec![0.0f32; w * h];
        // (Every third pixel of every third row does: at full size that is 400,000 of them.)
        for (i, p) in cap.bgra.chunks_exact(pw.max(1) * 4).enumerate().step_by(3).flat_map(|(y, row)| row.chunks_exact(4).enumerate().step_by(3).map(move |(x, p)| ((x, y), p))) {
            let at = i.1 / n * w + i.0 / n;
            all[at] += 1.0;
            if p[3] != 0 {
                let c = &mut cells[at];
                (c[0], c[1], c[2], c[3]) = (c[0] + p[2] as f32 / 255.0, c[1] + p[1] as f32 / 255.0, c[2] + p[0] as f32 / 255.0, c[3] + 1.0);
            }
        }
        for (c, n) in cells.iter_mut().zip(&all) {
            let known = c[3].max(1.0);
            *c = [c[0] / known, c[1] / known, c[2] / known, c[3] / n.max(1.0)];
        }
        Self { w, cells, step: CELL as f32 }
    }

    /// Their color at (`x`, `y`) pixels, and how much of it they are.
    fn at(&self, x: f32, y: f32) -> Option<([f32; 3], f32)> {
        let cell = |v: f32, n: usize| ((v / self.step).floor().max(0.0) as usize).min(n.saturating_sub(1));
        let c = self.cells.get(cell(y, self.cells.len() / self.w) * self.w + cell(x, self.w))?;
        Some(([c[0], c[1], c[2]], c[3]))
    }
}

impl Liquid {
    /// The wallpaper changed, or the graphics device: nothing of it holds any more.
    pub fn forget(&mut self) {
        self.behind = None;
        self.pieces.get_mut().clear();
        self.windows = None;
        self.desk = None;
    }

    /// The desktop's in place of the one for the boxes above windows, and with the next call back.
    pub fn swap_desk(&mut self) {
        if let Some(mut desk) = self.desk.take() {
            std::mem::swap(self, &mut *desk);
            self.desk = Some(desk);
        }
    }

    /// The boxes are on the desktop again.
    pub fn desk_again(&mut self) {
        if let Some(desk) = self.desk.take() {
            *self = *desk;
        }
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
    // (In a color of the user's own: as on any other box in a color.)
    if m.own {
        return crate::appearance::ink(on).r == 0.0;
    }
    crate::widgets::gfx::lum(on) > if m.light { 0.42 + 0.13 * see_through(m) } else { 0.74 }
}

/// How far `m` is on its way from regular (0) to clear (1): what is behind it shows as it is, bright and dark
/// side by side.
pub fn see_through(m: &Material) -> f32 {
    ((m.clear as f32 / 255.0 - 0.5) * 2.0).clamp(0.0, 1.0)
}

/// How much of a soft shadow letters need on `m`, where it is as bright as `on`: light ones where that is bright,
/// all of them where it is clear (dark ones a light one).
pub fn letter_shade(m: &Material, on: r::Color, dark: bool) -> f32 {
    let bright = if dark { 0.0 } else { ((crate::widgets::gfx::lum(on) - 0.3) / 0.35).clamp(0.0, 1.0) * 0.75 };
    bright.max(see_through(m) * if dark { 0.9 } else { 0.65 })
}

impl App {
    /// How the menus look (Settings › Look › Menus), with the numbers of their glass; None: as Windows' own.
    /// `at`: where the menu opens.
    pub fn menu_look(&self, at: Pt) -> Option<serde_json::Value> {
        let theme = !deskboxes_shell::reg::apps_use_light_theme();
        let dark = self.menu_dark(theme, at);
        let mut look = self.settings.menu.wire(dark)?;
        if dark != theme {
            look["dark"] = dark.into();
        }
        if self.settings.menu.glass() {
            let dark = look.get("dark").and_then(|d| d.as_bool()).unwrap_or(dark);
            // (Windows' transparency effects off: a plain color, as everywhere.)
            if self.glass_plain {
                look.as_object_mut()?.remove("glass");
                look.as_object_mut()?.insert("blur".into(), false.into());
                return Some(look);
            }
            let own = look.get("bg").and_then(|c| crate::widgets::gfx::hex(c.as_str()?)).map(|c| <(u8, u8, u8)>::from([c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8)));
            let glass = r::Recipe::new(160.0, !dark, 1.0 - self.settings.menu.clear);
            let behind = crate::widgets::gfx::lum(self.wall_color_at(Pt { x: at.x + 130.0, y: at.y + 150.0 }));
            let (blur, rows) = glass.in_one(behind);
            look["glass"] = serde_json::json!({ "blur": blur, "rows": rows.concat(), "rim": glass.rim_alpha(behind) });
            if let Some(c) = own.map(|c| r::Material::new(r::Kind::Liquid, !dark, Some(c)).cleared(Some(self.settings.menu.clear)).over(r::rgba(110, 110, 110, 1.0))) {
                look["glass"]["over"] = format!("#{:02X}{:02X}{:02X}", (c.r * 255.0) as u8, (c.g * 255.0) as u8, (c.b * 255.0) as u8).into();
            }
        }
        Some(look)
    }

    /// Whether a menu at `at` is a dark one: as Windows is, but on glass so clear that its letters would be lost on
    /// the wallpaper there. (With colors of the user's own it stays as they made it. A live wallpaper's colors are
    /// known only while there is glass on it.)
    fn menu_dark(&self, theme: bool, at: Pt) -> bool {
        let menu = &self.settings.menu;
        if !self.wall_colored() {
            return theme;
        }
        if !menu.glass() || self.glass_plain || menu.palette != "windows" || ["bg", "text"].iter().any(|k| menu.colors.contains_key(*k)) {
            return theme;
        }
        // How well dark and light letters are read where they are read worst. (About where it will be: a menu is some
        // 260 wide and 300 high.)
        let m = Material::new(Kind::Liquid, !theme, None).cleared(Some(menu.clear));
        let (mut dark, mut light) = (f32::MAX, f32::MAX);
        for (x, y) in [(40.0, 40.0), (220.0, 40.0), (130.0, 150.0), (40.0, 260.0), (220.0, 260.0)] {
            let c = m.over(self.wall_color_at(Pt { x: (at.x + x).min(self.size_dip.0 - 1.0), y: (at.y + y).min(self.size_dip.1 - 1.0) }));
            let l = 0.2126 * c.r.powf(2.2) + 0.7152 * c.g.powf(2.2) + 0.0722 * c.b.powf(2.2) + 0.05;
            (dark, light) = (dark.min(l / 0.05), light.min(1.05 / l));
        }
        const READ: f32 = 2.6;
        if theme { light >= READ || light >= dark } else { dark < READ && dark < light }
    }

    /// Checked on each frame over a live wallpaper. Stop at the first match without
    /// collecting or deduplicating the materials of every page.
    pub fn liquid_materials(&self) -> impl Iterator<Item = Material> + '_ {
        (!self.glass_plain)
            .then(|| self.widget_materials().chain(self.box_materials()))
            .into_iter()
            .flatten()
            .filter(|m| m.kind == Kind::Liquid)
    }

    /// How much smaller than on the screen the wallpaper may be for the Glass this screen has: a
    /// clear one shows every pixel of it, one that blurs needs no more than every other. None: there is none.
    pub fn liquid_down(&self) -> Option<u32> {
        let mut glass = self.liquid_materials().peekable();
        glass.peek()?;
        Some(if glass.any(|m| m.clear > 50) { 1 } else { 2 })
    }

    /// The wallpaper made ready for the Glass there is (`ensure_backdrops`).
    pub fn ensure_liquid(&mut self) {
        let Some(down) = self.liquid_down() else {
            self.liquid.forget();
            return;
        };
        // (A live one is as fine as the screen, and always the newest: `front.rs`.)
        if let Some(wall) = self.front.as_ref().and_then(|m| m.wall.clone()) {
            if self.liquid.behind.is_none() && self.liquid.desk.is_none() {
                match self.gpu.behind_picture(&wall, self.scale) {
                    Ok(b) => self.liquid.behind = Some((b, 1.0)),
                    Err(e) => log::warn!("glass: the live wallpaper: {e}"),
                }
            }
            return;
        }
        // (Kept smaller than that until now: read again, on a thread of its own. What there is does meanwhile.)
        if self.wall_kept > down && self.over_wallpaper {
            self.wallpaper_again();
        }
        let fine = 1.0 / down.max(self.wall_kept) as f32;
        // (Above other windows it has those behind it: the wallpaper's again when it is back.)
        if self.liquid.desk.is_some() || self.liquid.behind.as_ref().is_some_and(|(_, f)| *f == fine) {
            return;
        }
        let Some(made) = self.liquid_behind(fine, None) else { return };
        self.liquid.forget();
        match made {
            Ok(b) => self.liquid.behind = Some((b, fine)),
            Err(e) => log::warn!("glass: the wallpaper: {e}"),
        }
    }

    /// The boxes come above other windows: their glass has those behind it (`take`: a picture of them at `1/down`,
    /// transparent where there are none), over the wallpaper.
    pub fn liquid_over_windows(&mut self, take: impl FnOnce(u32) -> Option<deskboxes_core::snapshot::IconImage>) {
        let Some(down) = self.liquid_down() else { return };
        let Some(cap) = take(down) else { return };
        let fine = 1.0 / down as f32;
        let made = self.gpu.bitmap(&cap).and_then(|b| self.liquid_behind(fine, Some(&b)).transpose());
        match made {
            Ok(Some(b)) => {
                let above = Liquid { behind: Some((b, fine)), windows: Some(Colors::of(&cap, down)), ..Default::default() };
                let desk = std::mem::replace(&mut self.liquid, above);
                self.liquid.desk = Some(Box::new(desk));
            }
            Ok(None) => {}
            Err(e) => log::warn!("glass: the windows behind: {e}"),
        }
    }

    /// The color behind Glass around `p`: the windows' there, above them; else the wallpaper's.
    pub fn behind_color_at(&self, p: Pt) -> r::Color {
        let wall = self.wall_color_at(p);
        let (ox, oy) = self.mon_offset();
        match self.liquid.windows.as_ref().and_then(|w| w.at((p.x - ox) * self.scale, (p.y - oy) * self.scale)) {
            Some((c, a)) => {
                let mix = |w: f32, c: f32| w + (c - w) * a;
                r::Color { r: mix(wall.r, c[0]), g: mix(wall.g, c[1]), b: mix(wall.b, c[2]), a: 1.0 }
            }
            None => wall,
        }
    }

    /// The wallpaper, `over` it (as large as the screen), ready to be bent. None: there is no wallpaper yet.
    fn liquid_behind(&self, fine: f32, over: Option<&Bitmap>) -> Option<r::R<r::Behind>> {
        let (img, bg, pos, mw, mh) = self.wall_from()?;
        let (w, h, s) = (mw as f32, mh as f32, self.scale);
        Some(self.gpu.behind(r::rect(0.0, 0.0, w / s, h / s), fine * s, |dc| {
            r::fill_rect(dc, r::rect(0.0, 0.0, w / s, h / s), bg)?;
            if let Some((b, (ow, oh))) = &img {
                let d = r::wallpaper_rect(pos, *ow as f32, *oh as f32, w, h);
                r::draw_bitmap(dc, b, RectF { left: d.left / s, top: d.top / s, right: d.right / s, bottom: d.bottom / s }, 1.0);
            }
            if let Some(b) = over {
                r::draw_bitmap(dc, b, r::rect(0.0, 0.0, w / s, h / s), 1.0);
            }
            Ok(())
        }))
    }

    /// Glass at `rr`, `a` of it there, over what was drawn so far. False: there is none to be had.
    pub fn liquid(&self, dc: &Dc, rr: Rect, rad: f32, m: Material, a: f32) -> r::R<bool> {
        let Some((behind, _)) = &self.liquid.behind else { return Ok(false) };
        let (ox, oy) = self.mon_offset();
        let on_wall = r::rect(rr.x - ox, rr.y - oy, rr.w, rr.h);
        let part = |v: f32| (v * self.scale * 16.0).round() as i32;
        let key = ([part(on_wall.left), part(on_wall.top), part(rr.w), part(rr.h), part(rad)], m);
        let mut pieces = self.liquid.pieces.borrow_mut();
        let p = match pieces.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let Some(look) = m.liquid(rr.w.min(rr.h)) else { return Ok(false) };
                let (b, to) = self.gpu.liquid_glass(behind, on_wall, rad, &look, self.scale)?;
                e.insert(Piece { b, to, from: (on_wall, rad, look), turn: Cell::new(0) })
            }
        };
        p.turn.set(self.liquid.turn.get());
        dc.bitmap(&p.b, RectF { left: p.to.left + ox, top: p.to.top + oy, right: p.to.right + ox, bottom: p.to.bottom + oy }, None, a);
        Ok(true)
    }

    /// What is behind the glass is another picture now: each piece of the last frame drawn again, into the picture it has.
    pub fn liquid_again(&self) -> r::R<Vec<Bitmap>> {
        let (Some((behind, _)), now) = (&self.liquid.behind, self.liquid.turn.get()) else { return Ok(vec![]) };
        let mut pieces = self.liquid.pieces.borrow_mut();
        // (Those of the frame before are of the wallpaper before.)
        pieces.retain(|_, p| p.turn.get() == now);
        pieces.values().map(|p| self.gpu.liquid_again(&p.b, &p.to, behind, p.from.0, p.from.1, &p.from.2, self.scale).map(|_| p.b.clone())).collect()
    }
}
