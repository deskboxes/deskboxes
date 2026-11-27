//! The photo frame: the pictures of a folder (the Pictures folder at first) one after another,
//! crossfading. Borderless with a soft shadow, as a print on white paper, or on glass; the
//! picture filling the frame or whole in it. Arrows on its sides when pointed at, the wheel,
//! and a double-click opens the picture.

use super::gfx::{self, alpha, linear, rf, Face};
use super::{data, dims, on, tr, Look, Part, Photos};
use crate::app::{radius, App};
use deskboxes_core::snapshot::IconImage;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, rgba, Bitmap, Dc};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct2D::*;

pub const FADE_S: f32 = 0.7;
const INSET: f32 = 10.0;

/// `b` fitted in `dst` (`fill`: covering it, cut at its sides).
fn fit_rect(b: &Bitmap, dst: Rect, fill: bool) -> Rect {
    let sz = unsafe { b.GetPixelSize() };
    let (iw, ih) = (sz.width.max(1) as f32, sz.height.max(1) as f32);
    let k = if fill { (dst.w / iw).max(dst.h / ih) } else { (dst.w / iw).min(dst.h / ih) };
    let (w, h) = (iw * k, ih * k);
    Rect::new(dst.x + (dst.w - w) / 2.0, dst.y + (dst.h - h) / 2.0, w, h)
}

/// Picture `b` covering `dst` (its middle), corners rounded by `rad`.
fn draw_photo(dc: &Dc, b: &Bitmap, dst: Rect, rad: f32, opacity: f32) -> r::R<()> {
    let img = fit_rect(b, dst, true);
    let sz = unsafe { b.GetPixelSize() };
    let k = img.w / sz.width.max(1) as f32;
    unsafe {
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
        let br = dc.CreateBitmapBrush(b, Some(&props), None)?;
        // (The bitmap's DIPs are its pixels at 96 DPI: scaled to the frame.)
        let dpi = { let (mut x, mut y) = (96.0f32, 96.0f32); b.GetDpi(&mut x, &mut y); x / 96.0 };
        br.SetTransform(&windows_numerics::Matrix3x2 { M11: k * dpi, M12: 0.0, M21: 0.0, M22: k * dpi, M31: img.x, M32: img.y });
        br.SetOpacity(opacity.clamp(0.0, 1.0));
        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(dst), radiusX: rad, radiusY: rad }, &br);
    }
    Ok(())
}

/// A picture lying on the desktop: a soft shadow under it.
fn photo_shadow(dc: &Dc, rc: Rect, rad: f32, a: f32, lift: f32) -> r::R<()> {
    for i in 1..=5 {
        let g = i as f32 * (1.6 + lift * 1.2);
        r::fill_round(dc, rf(rc.inflate(g).offset(0.0, 1.0 + i as f32 * (0.6 + lift))), rad + g, rgba(0, 0, 0, (0.045 + 0.02 * lift) * a))?;
    }
    Ok(())
}

impl App {
    fn photos_of(&self, id: u32) -> Option<&Photos> {
        self.wid.photos.get(&(self.cur, id))
    }

    pub(super) fn photos_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let Some(st) = self.photos_of(w.id) else { return vec![] };
        if st.listed && st.files.is_empty() {
            return vec![(rc, Part::Setup)];
        }
        if st.files.len() < 2 || st.cur.is_none() {
            return vec![];
        }
        let my = rc.h / 2.0 - 18.0;
        vec![(Rect::new(rc.x + 8.0, my, 40.0, 36.0), Part::Prev), (Rect::new(rc.right() - 48.0, my, 40.0, 36.0), Part::Next)]
    }

    pub(super) fn paint_photos(&self, dc: &Dc, w: &Widget, at: Rect, look: &Look, hov: f32, lift: f32) -> r::R<()> {
        let l = self.lang;
        let rad = radius();
        let st = self.photos_of(w.id);
        let Some((path, bmp)) = st.and_then(|s| s.cur.as_ref()) else {
            // Nothing to show yet, or nothing there.
            gfx::lift_shadow(dc, at, rad, lift)?;
            self.glass(dc, at, rad, look)?;
            let (cx, cy) = (at.x + at.w / 2.0, at.y + at.h / 2.0);
            self.glyph(dc, "\u{EB9F}", 28.0, cx, cy - 18.0, look.fg3)?;
            if st.map(|s| s.listed && s.files.is_empty()).unwrap_or(false) {
                let folder = st.map(|s| s.key.split('|').next().unwrap_or("").to_string()).unwrap_or_default();
                let name = std::path::Path::new(&folder).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(folder);
                let t = format!("{} {name}", tr(l, "No pictures in", "Brak zdjęć w folderze"));
                self.text(dc, &t, Face::Text, 13.5, 600, cx, cy + 20.0, 0.5, at.w - 24.0, look.fg)?;
                self.text(dc, tr(l, "Click to choose a folder", "Kliknij, aby wybrać folder"), Face::Text, 12.0, 400, cx, cy + 39.0, 0.5, at.w - 24.0, look.fg2)?;
            }
            return Ok(());
        };
        let st = st.unwrap();
        let frame = w.opt("frame");
        let fill = w.opt("fit") != "fit";
        let fade = st.shown_at.map(|t| (t.elapsed().as_secs_f32() / FADE_S).min(1.0)).unwrap_or(1.0);
        let t = crate::app::ease_out(fade);
        // The paper or glass it is on, and where the picture goes on it.
        let inner = match frame {
            "print" => {
                photo_shadow(dc, at, 3.0, 1.0, lift)?;
                let paper = if self.light { rgba(0xFB, 0xFB, 0xF8, 1.0) } else { rgba(0xF2, 0xF1, 0xEC, 1.0) };
                r::fill_round(dc, rf(at), 3.0, paper)?;
                r::stroke_round(dc, rf(at.inflate(-0.5)), 2.5, rgba(0, 0, 0, 0.07), 1.0)?;
                at.inflate(-INSET)
            }
            "glass" => {
                gfx::lift_shadow(dc, at, rad, lift)?;
                self.glass(dc, at, rad, look)?;
                at.inflate(-INSET)
            }
            _ => at,
        };
        let prad = match frame {
            "print" => 1.5,
            "glass" => (rad - INSET / 2.0).max(2.0),
            _ => rad,
        };
        let shown = |b: &Bitmap| if fill { inner } else { fit_rect(b, inner, false) };
        let prev = st.prev.as_ref().filter(|_| t < 1.0);
        for (b, a) in prev.map(|b| (b, 1.0 - t)).into_iter().chain(std::iter::once((bmp, if prev.is_some() { t } else { 1.0 }))) {
            let rc = shown(b);
            if frame.is_empty() {
                photo_shadow(dc, rc, prad, a, lift)?;
            }
        }
        if let Some(p) = prev {
            draw_photo(dc, p, shown(p), prad, 1.0)?;
        }
        let rc = shown(bmp);
        draw_photo(dc, bmp, rc, prad, if prev.is_some() { t } else { 1.0 })?;
        if frame.is_empty() {
            // (A hairline keeps a dark picture's edge on a dark wallpaper.)
            r::stroke_round(dc, rf(rc.inflate(-0.5)), (prad - 0.5).max(0.0), rgba(255, 255, 255, 0.08), 1.0)?;
        }
        if on(w, "caption", false) {
            let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let h = 46.0f32.min(rc.h / 2.0);
            let br = linear(dc, 0.0, rc.bottom() - h, 0.0, rc.bottom(), &[(0.0, rgba(0, 0, 0, 0.0)), (1.0, rgba(0, 0, 0, 0.5))])?;
            gfx::fill_round_b(dc, Rect::new(rc.x, rc.bottom() - h, rc.w, h), prad, &br);
            self.text(dc, &name, Face::Text, 12.5, 600, rc.x + 12.0, rc.bottom() - 12.0, 0.0, rc.w - 24.0, rgba(255, 255, 255, 0.95))?;
        }
        // Pointed at: the arrows to the pictures before and after.
        if hov > 0.01 && st.files.len() > 1 {
            let part = self.wid.hover_part;
            let my = at.y + at.h / 2.0;
            for (pt, g, cx) in [(Part::Prev, "\u{E76B}", at.x + 28.0), (Part::Next, "\u{E76C}", at.right() - 28.0)] {
                let a = if part == Some(pt) { 0.6 } else { 0.38 };
                r::fill_round(dc, r::rect(cx - 16.0, my - 16.0, 32.0, 32.0), 16.0, rgba(0, 0, 0, a * hov))?;
                self.glyph(dc, g, 12.0, cx, my, rgba(255, 255, 255, 0.95 * hov))?;
            }
        }
        let _ = alpha;
        Ok(())
    }

    /// Photo frame `w` on this screen: its folder listed when it is new or another, the next
    /// picture decoded when it is due.
    pub(super) fn photos_due(&mut self, w: &Widget) {
        let folder = if w.opt("folder").is_empty() { data::pictures_dir() } else { PathBuf::from(w.opt("folder")) };
        let sub = on(w, "sub", true);
        let key = format!("{}|{sub}", folder.display());
        let (dw, dh) = dims(w);
        let px = ((dw * self.scale).round() as u32, (dh * self.scale).round() as u32);
        let every = w.opt("every").parse::<u64>().unwrap_or(60).clamp(5, 24 * 3600);
        let fill = w.opt("fit") != "fit";
        let shuffle = on(w, "shuffle", true);
        let st = self.wid.photos.entry((self.cur, w.id)).or_default();
        if st.key != key {
            self.wid.photo_gen += 1;
            let gen = self.wid.photo_gen;
            *st = Photos { key, gen, px, fill, every, shuffle, ..Default::default() };
            data::list_photos(w.id, gen, folder, sub);
            return;
        }
        st.px = px;
        st.fill = fill;
        st.every = every;
        st.shuffle = shuffle;
        if !st.listed || st.files.is_empty() || st.loading {
            return;
        }
        let due = st.cur.is_none() || st.next_at.map(|t| Instant::now() >= t).unwrap_or(false);
        if due {
            let i = if st.cur.is_none() { st.pos } else { (st.pos + 1) % st.files.len() };
            Self::photo_load(st, w.id, i);
        }
    }

    fn photo_load(st: &mut Photos, id: u32, i: usize) {
        if st.files.is_empty() {
            return;
        }
        st.pos = i % st.files.len();
        st.loading = true;
        data::decode_photo(id, st.gen, st.files[st.pos].clone(), st.px, st.fill);
    }

    pub(super) fn photos_listed(&mut self, id: u32, gen: u64, mut files: Vec<PathBuf>) {
        let Some(st) = self.wid.photos.values_mut().find(|s| s.gen == gen) else { return };
        log::info!("photo frame {id}: {} picture(s)", files.len());
        if st.shuffle {
            // (Fisher–Yates, seeded by the clock.)
            let mut x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
            for i in (1..files.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                files.swap(i, (x % (i as u64 + 1)) as usize);
            }
        }
        st.files = files;
        st.listed = true;
        st.pos = 0;
        if st.px.0 > 0 {
            Self::photo_load(st, id, 0);
        }
    }

    pub(super) fn photo_decoded(&mut self, _id: u32, gen: u64, path: PathBuf, img: Option<IconImage>) {
        let bmp = img.and_then(|i| self.gpu.bitmap(&i).map_err(|e| log::warn!("picture bitmap: {e}")).ok());
        let Some(st) = self.wid.photos.values_mut().find(|s| s.gen == gen) else { return };
        st.loading = false;
        let now = Instant::now();
        match bmp {
            Some(b) => {
                st.prev = st.cur.take().map(|(_, b)| b);
                st.cur = Some((path, b));
                st.shown_at = Some(now);
                st.next_at = Some(now + Duration::from_secs(st.every));
            }
            // (One that can't be read: the next one soon.)
            None => st.next_at = Some(now + Duration::from_secs(2)),
        }
        self.widget_tick();
    }

    /// The picture `by` after (before) the one shown.
    pub(super) fn photos_step(&mut self, id: u32, by: i32) {
        let Some(st) = self.wid.photos.get_mut(&(self.cur, id)) else { return };
        let n = st.files.len();
        if n < 2 || st.loading {
            return;
        }
        let i = (st.pos as i64 + by as i64).rem_euclid(n as i64) as usize;
        Self::photo_load(st, id, i);
    }
}
