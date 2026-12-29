//! Glass on the desktop (`deskboxes_render::Recipe`): each piece of it is one picture, drawn
//! again when it moves, changes or what is behind it does, and only then.

use crate::beat::Gone;
use crate::app::App;
use deskboxes_core::model::Surface;
use deskboxes_core::{Pt, Rect};
use deskboxes_render as r;
use r::{Bitmap, Dc, Kind, Material, RectF};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::*;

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
    /// How bright the live wallpaper is taken to be behind each piece, and before, until when (`lit`).
    near: RefCell<HashMap<[i32; 4], Near>>,
    /// Since when one of them goes from one tone to the next.
    toning: Cell<Option<Instant>>,
    /// The colors of the windows behind (boxes above them), None on the desktop.
    windows: Option<Colors>,
    /// What the desktop has of all that, while the boxes are above other windows.
    desk: Option<Box<Liquid>>,
}

/// `Material::near` of a piece, and the one of before while it fades to this one.
#[derive(Clone, Copy)]
struct Near {
    now: u8,
    before: Option<(u8, Instant)>,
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

/// The bent edges of Glass over a live wallpaper: Explorer's desktop window is looked at while there
/// are any on screen (`r::Watch`), as the compositor blurs what is behind a window but can't bend it.
#[derive(Default)]
pub struct Watching {
    watch: Option<r::Watch>,
    /// The window looked at.
    root: isize,
    /// It can't be had (Windows 10; the wallpaper in a window of its own, before 24H2): edges with their
    /// light and shadow, not bent.
    never: bool,
    /// A new picture is there and the message about it still out.
    told: Arc<AtomicBool>,
    /// When it was looked at last whether anybody sees the desktop.
    seen: Option<Instant>,
    /// The last picture, and whether its colors are still to be read (`watch_colors`).
    last: Option<r::Desk>,
    unread: bool,
    /// The colors behind boxes and widgets are from it, not from Windows' wallpaper.
    colored: bool,
}

/// A small picture `w` wide with holes (`known` false), filled from what is around them, and blurred.
fn whole(w: usize, h: usize, px: &[[f32; 3]], known: &[bool]) -> Option<Vec<[f32; 3]>> {
    // Smaller and smaller, each cell the middle of the known ones in it.
    let mut levels = vec![(w, h, px.iter().zip(known).map(|(c, k)| if *k { [c[0], c[1], c[2], 1.0] } else { [0.0; 4] }).collect::<Vec<_>>())];
    while let Some((w, h, from)) = levels.last().filter(|l| l.0 > 1 || l.1 > 1) {
        let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
        let mut to = vec![[0.0f32; 4]; hw * hh];
        for (i, c) in from.iter().enumerate() {
            let t = &mut to[i / w / 2 * hw + i % w / 2];
            (0..4).for_each(|k| t[k] += c[k]);
        }
        // (One known cell is enough for a place to be known.)
        to.iter_mut().filter(|t| t[3] > 1.0).for_each(|t| *t = t.map(|v| v / t[3]));
        levels.push((hw, hh, to));
    }
    if levels.last()?.2[0][3] <= 0.0 {
        return None;
    }
    // And back: what a level does not know, from the smaller one.
    for n in (0..levels.len() - 1).rev() {
        let (fine, small) = levels.split_at_mut(n + 1);
        let ((w, _, to), (sw, _, from)) = (&mut fine[n], &small[0]);
        for (i, c) in to.iter_mut().enumerate() {
            let f = from[i / *w / 2 * sw + i % *w / 2];
            let (a, b) = (c[3], (1.0 - c[3]) / f[3].max(1e-6));
            *c = if a > 0.0 && a < 1.0 { std::array::from_fn(|k| c[k] + f[k] * b) } else if a <= 0.0 { f.map(|v| v / f[3].max(1e-6)) } else { *c };
        }
    }
    let mut v: Vec<[f32; 3]> = levels.swap_remove(0).2.iter().map(|c| [c[0], c[1], c[2]]).collect();
    // (As wide as Windows' wallpaper is blurred for this, `make_wall_grid`.)
    for (step, n, lines, across) in [(1, w, h, w), (w, h, w, 1)] {
        for _ in 0..2 {
            for l in 0..lines {
                let line: Vec<[f32; 3]> = (0..n).map(|i| v[l * across + i * step]).collect();
                for i in 0..n {
                    let near = &line[i.saturating_sub(2)..(i + 3).min(n)];
                    v[l * across + i * step] = std::array::from_fn(|k| near.iter().map(|c| c[k]).sum::<f32>() / near.len() as f32);
                }
            }
        }
    }
    Some(v)
}

/// The window `h` is in, itself not in another.
fn root_of(h: HWND) -> HWND {
    unsafe { GetAncestor(h, GA_ROOT) }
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
        if (self.wall_live || self.wall_unread) && !self.watching.colored {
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

    /// How much smaller than on the screen the wallpaper may be for the Glass this screen has: a
    /// clear one shows every pixel of it, one that blurs needs no more than every other. None: there is none.
    pub fn liquid_down(&self) -> Option<u32> {
        if self.glass_plain {
            return None;
        }
        let clearest = self.widget_materials().into_iter().chain(self.box_materials()).filter(|m| m.kind == Kind::Liquid).map(|m| m.clear).max()?;
        Some(if clearest > 50 { 1 } else { 2 })
    }

    /// The wallpaper made ready for the Glass there is (`ensure_backdrops`).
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
        let (img, bg, pos, mw, mh) = self.wall_src.as_ref()?;
        let (w, h, s) = (*mw as f32, *mh as f32, self.scale);
        Some(self.gpu.behind(r::rect(0.0, 0.0, w / s, h / s), fine * s, |dc| {
            r::fill_rect(dc, r::rect(0.0, 0.0, w / s, h / s), *bg)?;
            if let Some((b, (ow, oh))) = img {
                let d = r::wallpaper_rect(*pos, *ow as f32, *oh as f32, w, h);
                r::draw_bitmap(dc, b, RectF { left: d.left / s, top: d.top / s, right: d.right / s, bottom: d.bottom / s }, 1.0);
            }
            if let Some(b) = over {
                r::draw_bitmap(dc, b, r::rect(0.0, 0.0, w / s, h / s), 1.0);
            }
            Ok(())
        }))
    }

    /// Glass for where the live wallpaper is as bright as at `rr` (`Recipe::in_one`). What grows gives where it is
    /// when it is open: its tone would jump on the way. `who`: the box it is of (0: go by where it is), which keeps
    /// its tone while it is moved and resized.
    pub fn lit(&self, m: Material, rr: Rect, who: u32) -> Material {
        if m.kind != Kind::Liquid || !self.glass_live() {
            return m;
        }
        // (The middle one of twelve spots. By their average one lamp behind a box made all of it gray.)
        let mut there: Vec<f32> = (0..12).map(|i| Pt { x: rr.x + rr.w * (0.125 + 0.25 * (i % 4) as f32), y: rr.y + rr.h * (0.17 + 0.33 * (i / 4) as f32) }).map(|p| crate::widgets::gfx::lum(self.wall_color_at(p))).collect();
        there.sort_unstable_by(f32::total_cmp);
        let lum = (there[5] + there[6]) / 2.0;
        let mut near = self.liquid.near.borrow_mut();
        if near.len() > 64 {
            // (One that is moved leaves many.)
            near.clear();
        }
        let k = if who > 0 { [who as i32, i32::MIN, 0, 0] } else { [rr.x, rr.y, rr.w, rr.h].map(|v| v.round() as i32) };
        let was = near.get(&k).copied();
        let m = m.over_bright(lum, was.map_or(0, |w| w.now));
        let n = match was {
            Some(w) if w.now != m.near => Near { now: m.near, before: Some((w.now, crate::beat::now())) },
            Some(w) => Near { before: w.before.filter(|b| b.1.gone() < crate::pace::LARGE), ..w },
            None => Near { now: m.near, before: None },
        };
        near.insert(k, n);
        match n.before {
            Some((old, t0)) if m.tab_from.is_none() => {
                self.liquid.toning.set(Some(t0));
                m.fading_from(Material { near: old, ..m }, 1.0 - crate::app::ease_out(t0.gone() / crate::pace::LARGE))
            }
            _ => m,
        }
    }

    /// Whether glass is going from one tone to another.
    pub fn toning(&self) -> bool {
        self.liquid.toning.get().is_some_and(|t| t.gone() < crate::pace::LARGE)
    }

    /// Glass at `rr`, `a` of it there, over what was drawn so far. False: there is none to be had.
    pub fn liquid(&self, dc: &Dc, rr: Rect, rad: f32, m: Material, a: f32) -> r::R<bool> {
        // Over a live wallpaper the compositor makes the glass, and only its edge is drawn here.
        if self.glass_live() && a >= 0.999 {
            dc.material(crate::widgets::gfx::rf(rr), rad, if m.near == 0 { self.lit(m, rr, 0) } else { m })?;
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
        let to = RectF { left: p.to.left + ox, top: p.to.top + oy, right: p.to.right + ox, bottom: p.to.bottom + oy };
        if edge {
            dc.rim(&p.b, to, a);
        } else {
            dc.bitmap(&p.b, to, None, a);
        }
        Ok(true)
    }

    /// Whether there are edges to bend, on any screen.
    fn bends(&self) -> bool {
        let here = |live: bool, surf: &Option<r::Surface>| live && surf.as_ref().is_some_and(|s| s.bends());
        self.glass_up
            && !self.glass_plain
            && !self.live.no_glass
            && !self.is_above()
            && (here(self.wall_live || self.wall_unread, &self.surf) || self.screens.iter().enumerate().any(|(k, s)| k != self.cur && here(s.wall_live || s.wall_unread, &s.surf)))
    }

    /// Another window is in front: the desktop may be covered now, or no longer.
    pub fn watch_desktop_again(&mut self) {
        self.watching.seen = None;
        self.watch_desktop();
    }

    /// Look at the desktop while there are edges to bend and somebody sees them (asked after each frame, when
    /// another window is in front, and each second while nobody does).
    pub fn watch_desktop(&mut self) {
        use crate::app::T_WATCH;
        let tested = crate::app::test_desktop().is_some();
        if !(self.desktop_mode || tested) || self.quitting || self.watching.never || !self.bends() {
            self.watching.seen = None;
            if self.watching.watch.is_some() {
                log::info!("glass: no edges to bend");
                self.watch_no_more();
            }
            return;
        }
        if self.watching.seen.is_some_and(|t| t.elapsed() < Duration::from_millis(900)) {
            return;
        }
        self.watching.seen = Some(crate::beat::now());
        self.watch_colors();
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_WATCH, 1000, None);
        }
        let hwnds: Vec<HWND> = (0..self.screens.len().max(1)).map(|k| if k == self.cur { self.hwnd } else { self.screens[k].hwnd }).collect();
        if !self.args.watched && hwnds.iter().all(|h| crate::seen::unseen(*h)) {
            (self.watching.watch, self.watching.last) = (None, None);
            return;
        }
        let root = root_of(self.hwnd);
        if self.watching.watch.is_some() && self.watching.root == root.0 as isize {
            return;
        }
        // (Before Windows 11 24H2 the wallpaper is in another window than ours.)
        if !tested && !self.live_in(root) {
            log::info!("glass: the live wallpaper is in another window; its edges are not bent");
            self.watching.never = true;
            return;
        }
        let (told, to) = (self.watching.told.clone(), self.msg_hwnd.0 as isize);
        told.store(false, SeqCst);
        let made = r::Watch::new(&self.gpu, root, tested, move || {
            if !told.swap(true, SeqCst) {
                let _ = unsafe { PostMessageW(Some(HWND(to as _)), crate::events::WM_APP_LIQUID, WPARAM(0), LPARAM(0)) };
            }
        });
        match made {
            Ok(w) => {
                log::info!("glass: bending its edges over the live wallpaper");
                self.watching.watch = Some(w);
                self.watching.root = root.0 as isize;
            }
            Err(e) => {
                log::warn!("glass: the desktop can't be looked at ({e}); its edges are not bent");
                self.watching.never = true;
            }
        }
    }

    /// The desktop changed (`WM_APP_LIQUID`): bend the edges over it anew.
    pub fn bend_edges(&mut self) {
        let began = Instant::now();
        self.watching.told.store(false, SeqCst);
        let root = HWND(self.watching.root as _);
        // Keep taking frames while a pane changes size. The compositor keeps its
        // center live, so a frozen edge would drift away from it and jump at rest.
        // Where each screen's window is in the one looked at, and what of it changed because it was drawn here.
        let mut at = vec![];
        let mut ours = vec![];
        unsafe {
            let mut all = RECT::default();
            let _ = GetWindowRect(root, &mut all);
            for k in 0..self.screens.len().max(1) {
                let (h, surf) = if k == self.cur { (self.hwnd, &self.surf) } else { (self.screens[k].hwnd, &self.screens[k].surf) };
                let mut p = POINT::default();
                let _ = ClientToScreen(h, &mut p);
                let (x, y) = (p.x - all.left, p.y - all.top);
                at.push((x, y));
                ours.extend(surf.iter().flat_map(|s| s.bent()).map(|r| RECT { left: r.left + x, top: r.top + y, right: r.right + x, bottom: r.bottom + y }));
            }
        }
        let Some(watch) = &self.watching.watch else { return };
        let done = (|| -> r::R<()> {
            let Some(mut desk) = watch.look(&self.gpu, &ours)? else { return Ok(()) };
            for (k, at) in at.iter().enumerate() {
                let surf = if k == self.cur { &self.surf } else { &self.screens[k].surf };
                if let Some(s) = surf.as_ref().filter(|s| s.bends()) {
                    desk.at = *at;
                    s.bend(&self.gpu, &desk, false)?;
                }
            }
            self.watching.last = Some(desk);
            self.watching.unread = true;
            Ok(())
        })();
        self.note_time(began, "glass");
        if let Err(e) = done {
            // (Explorer restarted, or the graphics device is gone: both say so themselves.)
            log::warn!("glass: bending its edges: {e}");
            (self.watching.watch, self.watching.last) = (None, None);
        }
        if !self.watching.colored {
            self.watch_colors();
        }
    }

    /// Draw moving edges immediately, even between wallpaper frames.
    pub fn bend_reshaped(&mut self, surf: &r::Surface) {
        if !self.glass_up || !surf.reshaped() {
            return;
        }
        let root = HWND(self.watching.root as _);
        let Some(desk) = self.watching.last.as_mut() else { return };
        let (mut all, mut p) = (RECT::default(), POINT::default());
        unsafe {
            let _ = GetWindowRect(root, &mut all);
            let _ = ClientToScreen(self.hwnd, &mut p);
        }
        desk.at = (p.x - all.left, p.y - all.top);
        if let Err(e) = surf.bend(&self.gpu, desk, true) {
            log::warn!("glass: bending its edges on their way: {e}");
        }
        if surf.edges_wait() {
            // (The next picture has it, if there is one: over a wallpaper that stands still none comes.)
            unsafe {
                SetTimer(Some(self.msg_hwnd), crate::app::T_EDGES, 70, None);
            }
        }
    }

    /// Edges still bent from the desktop of before a change of color: from the last picture, which shows it as it is
    /// now, or there would be another.
    pub fn settle_edges(&mut self) {
        self.bend_edges();
        let Some(desk) = self.watching.last.as_mut() else { return };
        let was = (desk.taken, desk.changed.take(), desk.at);
        (desk.taken, desk.changed) = (Some(Instant::now()), Some(vec![]));
        let root = HWND(self.watching.root as _);
        let mut all = RECT::default();
        let _ = unsafe { GetWindowRect(root, &mut all) };
        for k in 0..self.screens.len().max(1) {
            let (h, surf) = if k == self.cur { (self.hwnd, &self.surf) } else { (self.screens[k].hwnd, &self.screens[k].surf) };
            let Some(s) = surf.as_ref().filter(|s| s.edges_wait()) else { continue };
            let mut p = POINT::default();
            let _ = unsafe { ClientToScreen(h, &mut p) };
            desk.at = (p.x - all.left, p.y - all.top);
            if let Err(e) = s.bend(&self.gpu, desk, false) {
                log::warn!("glass: bending its edges at rest: {e}");
            }
        }
        (desk.taken, desk.changed, desk.at) = was;
    }

    /// The desktop is not looked at any more (the live wallpaper is gone, or the graphics device).
    pub fn watch_no_more(&mut self) {
        if std::mem::take(&mut self.watching).colored {
            *self.wall_grid.get_mut() = None;
            self.screens.iter_mut().for_each(|s| *s.wall_grid.get_mut() = None);
        }
    }

    /// The colors behind boxes and widgets, whose letters go by them, from what the live wallpaper shows now
    /// (each second, when it changed).
    fn watch_colors(&mut self) {
        if !std::mem::take(&mut self.watching.unread) {
            return;
        }
        let Some(desk) = &self.watching.last else { return };
        let (dw, dh, px) = match desk.colors(&self.gpu) {
            Ok(c) => c,
            Err(e) => return log::warn!("glass: the live wallpaper's colors: {e}"),
        };
        let root = HWND(self.watching.root as _);
        let mut all = RECT::default();
        let _ = unsafe { GetWindowRect(root, &mut all) };
        const SIDE: f32 = r::COLORS as f32;
        let mut changed = false;
        for k in 0..self.screens.len().max(1) {
            let here = k == self.cur;
            let s = self.screens.get(k);
            let (surf, m, scale) = match s {
                Some(s) if !here => (&s.surf, s.mon_rect, s.scale),
                _ => (&self.surf, self.mon, self.scale),
            };
            let Some(surf) = surf.as_ref().filter(|s| s.bends()) else { continue };
            let (w, h) = (((m.right - m.left) as u32).div_ceil(r::COLORS) as usize, ((m.bottom - m.top) as u32).div_ceil(r::COLORS) as usize);
            let (x0, y0) = (((m.left - all.left) as f32 / SIDE).round() as usize, ((m.top - all.top) as f32 / SIDE).round() as usize);
            let mut colors = vec![[0.0f32; 3]; w * h];
            for (i, c) in colors.iter_mut().enumerate() {
                let (x, y) = ((i % w + x0).min(dw as usize - 1), (i / w + y0).min(dh as usize - 1));
                let p = &px[(y * dw as usize + x) * 4..][..3];
                *c = [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])];
            }
            // What is ours is not the wallpaper (a little more of it: shadows).
            let mut known = vec![true; w * h];
            let cell = |v: f32, n: usize| ((v * scale / SIDE).max(0.0) as usize).min(n);
            for d in surf.drawn() {
                for y in cell(d.top - 8.0, h)..(cell(d.bottom + 8.0, h) + 1).min(h) {
                    known[y * w..][cell(d.left - 8.0, w)..(cell(d.right + 8.0, w) + 1).min(w)].fill(false);
                }
            }
            let Some(new) = whole(w, h, &colors, &known) else { continue };
            let new: Vec<u8> = new.iter().flat_map(|c| [c[0] as u8, c[1] as u8, c[2] as u8, 255]).collect();
            let grid = if here { &self.wall_grid } else { &self.screens[k].wall_grid };
            // (Little changes are none: a light that flickers must not turn letters to and fro.)
            let off = grid.borrow().as_ref().and_then(|g| g.as_ref()).filter(|g| self.watching.colored && g.2.len() == new.len()).is_none_or(|g| g.2.iter().zip(&new).any(|(a, b)| a.abs_diff(*b) > 14));
            if off {
                *grid.borrow_mut() = Some(Some((w as u32, h as u32, new, SIDE)));
                changed = true;
            }
        }
        self.watching.colored = true;
        if changed {
            self.invalidate();
        }
    }
}
