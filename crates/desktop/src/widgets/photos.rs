//! The photo frame: the pictures of a folder (the Pictures folder at first) one after another,
//! crossfading, sliding, zooming, flipping or slowly drifting (Ken Burns). Borderless with a
//! soft shadow, as a print on white paper, or on glass; the picture filling the frame or whole
//! in it. Arrows on its sides when pointed at, the wheel, and a double-click opens the picture.

use crate::beat::Gone;
use super::icons;
use super::gfx::{self, hash01, rf, Face};
use super::{data, dims, ease_in_out, on, widget_radius, Look, Part, Photos};
use crate::app::{ease_out, App};
use deskboxes_core::snapshot::IconImage;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, rgba, Bitmap, Dc, Paint, Shape};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The longest a change of picture takes (a Ken Burns crossfade).
pub const FADE_S: f32 = 1.2;
/// Seconds until the next picture after one that could not be read.
const UNREAD_S: u64 = 2;
const INSET: f32 = 10.0;
/// How far a picture drifts in (Ken Burns), over the time it is shown.
const KB_ZOOM: f32 = 0.12;

/// How a picture gives way to the next.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    Fade,
    Slide,
    Zoom,
    Flip,
    KenBurns,
    Cut,
}

fn change_of(w: &Widget) -> Change {
    match w.opt("transition") {
        "slide" => Change::Slide,
        "zoom" => Change::Zoom,
        "flip" => Change::Flip,
        "kenburns" => Change::KenBurns,
        "none" => Change::Cut,
        _ => Change::Fade,
    }
}

/// One picture of the moment: where, how opaque, moved and scaled how (`zoom` within its frame).
struct Shown<'a> {
    b: &'a Bitmap,
    rc: Rect,
    a: f32,
    dx: f32,
    sx: f32,
    zoom: f32,
    pan: (f32, f32),
}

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
    // (The bitmap's DIPs are its pixels at 96 DPI: scaled to the frame.)
    let dpi = unsafe {
        let (mut x, mut y) = (96.0f32, 96.0f32);
        b.GetDpi(&mut x, &mut y);
        x / 96.0
    };
    let m = windows_numerics::Matrix3x2 { M11: k * dpi, M12: 0.0, M21: 0.0, M22: k * dpi, M31: img.x, M32: img.y };
    dc.fill(Shape::Round(rf(dst), rad), Paint::Bitmap { b: b.clone(), m, alpha: opacity.clamp(0.0, 1.0), cubic: true })
}

/// A picture lying on the desktop: a soft shadow under it.
fn photo_shadow(dc: &Dc, rc: Rect, rad: f32, a: f32) -> r::R<()> {
    if a <= 0.0 {
        return Ok(());
    }
    for i in 1..=5 {
        let g = i as f32 * 1.6;
        r::fill_round(dc, rf(rc.inflate(g).offset(0.0, 1.0 + i as f32 * 0.6)), rad + g, rgba(0, 0, 0, 0.045 * a))?;
    }
    Ok(())
}

impl App {
    fn photos_of(&self, id: u32) -> Option<&Photos> {
        self.wid.photos.get(&(self.cur, id))
    }

    /// What it says when its folder has no pictures.
    fn photos_none(&self, st: &Photos) -> String {
        let folder = st.key.split('|').next().unwrap_or("");
        let name = std::path::Path::new(folder).file_name().map_or(folder.into(), |n| n.to_string_lossy());
        format!("{} {name}", deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WNoPicturesIn))
    }

    pub(super) fn photos_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let Some(st) = self.photos_of(w.id) else { return vec![] };
        if st.listed && st.files.is_empty() {
            return vec![(self.win_ask_places(rc, &self.photos_none(st), self.widget_label("wChooseFolder")).3, Part::Setup)];
        }
        if st.files.len() < 2 || st.cur.is_none() {
            return vec![];
        }
        // (As in Windows' Photos: all along each side, not only on its button.)
        let side = (rc.w * 0.22).clamp(36.0, 64.0);
        vec![(Rect::new(rc.x, rc.y, side, rc.h), Part::Prev), (Rect::new(rc.right() - side, rc.y, side, rc.h), Part::Next)]
    }

    pub(super) fn paint_photos(&self, dc: &Dc, w: &Widget, at: Rect, look: &Look, hov: f32) -> r::R<()> {
        let rad = widget_radius(w);
        let shade = if on(w, "shadow", true) { 1.0 } else { 0.0 };
        let st = self.photos_of(w.id);
        let Some((path, bmp)) = st.and_then(|s| s.cur.as_ref()) else {
            // Nothing to show yet, or nothing there.
            gfx::card_shadow(dc, at, rad, shade * super::REST_SHADOW)?;
            self.glass(dc, at, rad, look)?;
            return match st.filter(|s| s.listed && s.files.is_empty()) {
                Some(st) => self.win_ask(dc, at, &icons::IMAGES, &self.photos_none(st), self.widget_label("wChooseFolder"), w.id, look),
                None => self.icon(dc, &icons::IMAGES, at.x + at.w / 2.0, at.y + at.h / 2.0, look.fg2),
            };
        };
        let st = st.unwrap();
        let frame = w.opt("frame");
        let fill = w.opt("fit") != "fit";
        // (Motion off: no sliding, zooming or flipping, only fading.)
        let change = match change_of(w) {
            Change::Cut => Change::Cut,
            c if self.moves(w) => c,
            _ => Change::Fade,
        };
        let dur = match change {
            Change::Slide => 0.6,
            Change::Zoom => 0.75,
            Change::Flip => 0.7,
            Change::KenBurns => FADE_S,
            _ => 0.7,
        };
        let since = st.shown_at.map(|t| t.gone()).unwrap_or(f32::MAX);
        let raw = if change == Change::Cut { 1.0 } else { (since / dur).min(1.0) };
        let t = ease_out(raw);
        // The paper or glass it is on, and where the picture goes on it.
        let print_rad = if w.opt("radius").is_empty() { 3.0 } else { rad };
        let inner = match frame {
            "print" => {
                photo_shadow(dc, at, print_rad, shade)?;
                let paper = if self.light { rgba(0xFB, 0xFB, 0xF8, 1.0) } else { rgba(0xF2, 0xF1, 0xEC, 1.0) };
                r::fill_round(dc, rf(at), print_rad, paper)?;
                r::stroke_round(dc, rf(at.inflate(-0.5)), (print_rad - 0.5).max(0.0), rgba(0, 0, 0, 0.07), 1.0)?;
                at.inflate(-INSET)
            }
            "glass" => {
                gfx::card_shadow(dc, at, rad, shade * super::REST_SHADOW)?;
                self.glass(dc, at, rad, look)?;
                at.inflate(-INSET)
            }
            _ => at,
        };
        let prad = match frame {
            "print" => (print_rad / 2.0).min(1.5).max(print_rad - INSET),
            "glass" => (rad - INSET / 2.0).max(2.0),
            _ => rad,
        };
        let place = |b: &Bitmap| if fill { inner } else { fit_rect(b, inner, false) };
        let prev = st.prev.as_ref().filter(|_| raw < 1.0);
        // Ken Burns: each picture drifts in slowly, its own way, the whole time it is shown.
        let drift = |seed: u32, k: f32| {
            let ang = hash01(seed, 31) * std::f32::consts::TAU;
            (1.0 + KB_ZOOM * k, (ang.cos() * 0.03 * k, ang.sin() * 0.03 * k))
        };
        let dir = if st.dir < 0 { -1.0 } else { 1.0 };
        let mut pics: Vec<Shown> = Vec::new();
        let one = |b, a| Shown { b, rc: place(b), a, dx: 0.0, sx: 1.0, zoom: 1.0, pan: (0.0, 0.0) };
        // The one before stays whole under the new one only where the new one hides it all; else
        // it fades out as the new one fades in, or it would show through the new one's clear parts
        // (a PNG) or around it (fitted, of another shape).
        let under = |p: &Bitmap, a_new: f32| {
            let (n, o) = (place(bmp), place(p));
            let hidden = st.opaque && n.x <= o.x + 0.5 && n.y <= o.y + 0.5 && n.right() >= o.right() - 0.5 && n.bottom() >= o.bottom() - 0.5;
            if hidden { 1.0 } else { 1.0 - a_new }
        };
        match (change, prev) {
            (Change::KenBurns, p) => {
                let k = (since / st.every.max(1) as f32).min(1.2);
                if let Some(p) = p {
                    let (z, pan) = drift(st.seeds.0, st.prev_k + since / st.every.max(1) as f32);
                    pics.push(Shown { zoom: z, pan, ..one(p, under(p, t)) });
                }
                let (z, pan) = drift(st.seeds.1, k);
                pics.push(Shown { zoom: z, pan, ..one(bmp, if p.is_some() { t } else { 1.0 }) });
            }
            (_, None) | (Change::Cut, _) => pics.push(one(bmp, 1.0)),
            (Change::Fade, Some(p)) => {
                pics.push(one(p, under(p, t)));
                pics.push(one(bmp, t));
            }
            (Change::Zoom, Some(p)) => {
                let a = ease_out((raw * 1.6).min(1.0));
                pics.push(one(p, under(p, a)));
                pics.push(Shown { zoom: 1.0 + 0.1 * (1.0 - t), ..one(bmp, a) });
            }
            (Change::Slide, Some(p)) => {
                let e = ease_in_out(raw);
                let span = inner.w + 16.0;
                pics.push(Shown { dx: -dir * e * span, ..one(p, 1.0) });
                pics.push(Shown { dx: dir * (1.0 - e) * span, ..one(bmp, 1.0) });
            }
            (Change::Flip, Some(p)) => {
                // (Turned over as a card: the old one edge-on, then the new one turning in.)
                let e = ease_in_out(raw);
                if e < 0.5 {
                    pics.push(Shown { sx: (1.0 - e * 2.0).max(0.001), ..one(p, 1.0) });
                } else {
                    pics.push(Shown { sx: ((e - 0.5) * 2.0).max(0.001), ..one(bmp, 1.0) });
                }
            }
        }
        // Their shadows first (one's would darken the other), then the pictures.
        if frame.is_empty() && shade > 0.0 {
            for s in &pics {
                let a = if change == Change::Slide { 1.0 } else { s.a };
                let rc = if change == Change::Slide { place(bmp) } else { s.rc };
                gfx::scaled(dc, rc.x + rc.w / 2.0, rc.y + rc.h / 2.0, s.sx, 1.0, || photo_shadow(dc, rc, prad, a * shade))?;
            }
        }
        let draw = || -> r::R<()> {
            for s in &pics {
                let (cx, cy) = (s.rc.x + s.rc.w / 2.0, s.rc.y + s.rc.h / 2.0);
                r::translated(dc, s.dx, 0.0, || {
                    gfx::scaled(dc, cx, cy, s.sx, 1.0, || {
                        if s.zoom > 1.0 {
                            // (Zoomed within its frame: the frame stays, the picture grows in it.)
                            gfx::round_clipped(dc, &self.gpu.factory, s.rc, prad, || {
                                let (px, py) = (cx + s.pan.0 * s.rc.w, cy + s.pan.1 * s.rc.h);
                                gfx::scaled(dc, px, py, s.zoom, s.zoom, || draw_photo(dc, s.b, s.rc, 0.0, s.a))
                            })
                        } else {
                            draw_photo(dc, s.b, s.rc, prad, s.a)
                        }
                    })
                })?;
            }
            Ok(())
        };
        if change == Change::Slide && prev.is_some() {
            gfx::round_clipped(dc, &self.gpu.factory, inner, prad, draw)?;
        } else {
            draw()?;
        }
        let rc = place(bmp);
        if frame.is_empty() {
            // (A hairline keeps a dark picture's edge on a dark wallpaper.)
            r::stroke_round(dc, rf(rc.inflate(-0.5)), (prad - 0.5).max(0.0), rgba(255, 255, 255, 0.08), 1.0)?;
        }
        if on(w, "caption", false) {
            let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let h = 46.0f32.min(rc.h / 2.0);
            let br = Paint::linear(0.0, rc.bottom() - h, 0.0, rc.bottom(), &[(0.0, rgba(0, 0, 0, 0.0)), (1.0, rgba(0, 0, 0, 0.5))]);
            gfx::fill_round_b(dc, Rect::new(rc.x, rc.bottom() - h, rc.w, h), prad, &br)?;
            self.text(dc, &name, Face::Small, 12.0, 400, rc.x + 12.0, rc.bottom() - 12.0, 0.0, rc.w - 24.0, rgba(255, 255, 255, 0.95))?;
        }
        // Pointed at: the buttons to the pictures before and after, as in Windows' Photos (WinUI's FlipView).
        if hov > 0.01 && st.files.len() > 1 {
            let my = at.y + at.h / 2.0;
            for (pt, icon, cx) in [(Part::Prev, &icons::CARET_LEFT, at.x + 18.0), (Part::Next, &icons::CARET_RIGHT, at.right() - 18.0)] {
                // (Each while the pointer is on its side.)
                let hot = self.widget_hot(w.id, pt);
                let hov = hov * hot;
                if hov <= 0.01 {
                    continue;
                }
                let (fill, line, ink) = if self.light { (rgba(0xF3, 0xF3, 0xF3, 1.0), rgba(0, 0, 0, 0.06), rgba(0, 0, 0, 0.62)) } else { (rgba(0x2D, 0x2D, 0x2D, 1.0), rgba(255, 255, 255, 0.07), rgba(255, 255, 255, 0.79)) };
                let b = Rect::new((cx - 10.0).round(), (my - 23.0).round(), 20.0, 46.0);
                r::fill_round(dc, rf(b), 4.0, gfx::alpha(fill, hov))?;
                r::stroke_round(dc, rf(b.inflate(-0.5)), 3.5, gfx::alpha(line, hov), 1.0)?;
                self.icon_sized(dc, icon, 15.0, b.x + 10.0, b.y + 23.0, gfx::alpha(ink, hov))?;
            }
        }
        Ok(())
    }

    /// List a new folder, revisit an empty one when its retry is due, or advance the slideshow.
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
        if st.take_list_request(&key, crate::beat::now()) {
            if st.key != key {
                self.wid.photo_gen += 1;
                *st = Photos { key, gen: self.wid.photo_gen, px, fill, every, shuffle, ..Default::default() };
            }
            data::list_photos(w.id, st.gen, folder, sub);
            return;
        }
        let size_changed = st.px != px || st.fill != fill;
        let shuffle_changed = st.shuffle != shuffle;
        st.px = px;
        st.fill = fill;
        st.every = every;
        st.shuffle = shuffle;
        if !st.listed || st.files.is_empty() {
            return;
        }
        if shuffle_changed {
            let cur_path = st.cur.as_ref().map(|(p, _)| p.clone());
            if shuffle {
                shuffled(&mut st.files);
            } else {
                st.files.sort();
            }
            st.pos = cur_path.and_then(|cp| st.files.iter().position(|p| p == &cp)).unwrap_or(0);
        }
        if st.loading {
            return;
        }
        if size_changed && st.cur.is_some() {
            Self::photo_load(st, w.id, st.pos);
            return;
        }
        // (`next_at` unset: none was read yet. One that could not be is not read again at once:
        // that had a picture of no picture read over and over.)
        match st.next_at {
            None => Self::photo_load(st, w.id, st.pos),
            Some(t) if Instant::now() >= t => {
                st.dir = 1;
                Self::photo_load(st, w.id, st.pos + 1);
            }
            Some(_) => {}
        }
    }

    /// When the next picture of one of this screen's photo frames is due. (Not of a frame on
    /// another page, or one whose picture is being read: they move on when they are shown or it
    /// has been. Counted in, a time long past kept the timer at its fastest for good.)
    pub(super) fn photos_next(&self) -> Option<Instant> {
        let all = self.shown_widgets().filter(|w| w.kind == "photos").filter_map(|w| self.photos_of(w.id));
        all.filter_map(Photos::next_due).min()
    }

    fn photo_load(st: &mut Photos, id: u32, i: usize) {
        if st.files.is_empty() {
            return;
        }
        st.pos = i % st.files.len();
        st.loading = true;
        data::decode_photo(id, st.gen, st.files[st.pos].clone(), st.px, st.fill);
    }

    pub(super) fn photos_listed(&mut self, id: u32, gen: u64, files: Vec<PathBuf>) {
        let Some(st) = self.wid.photos.values_mut().find(|s| s.gen == gen) else { return };
        log::info!("photo frame {id}: {} picture(s)", files.len());
        st.finish_list(files, crate::beat::now());
        if st.px.0 > 0 {
            Self::photo_load(st, id, 0);
        }
    }

    pub(super) fn photo_decoded(&mut self, id: u32, gen: u64, path: PathBuf, px: (u32, u32), fill: bool, img: Option<IconImage>) {
        let Some(st) = self.wid.photos.values_mut().find(|s| s.gen == gen) else { return };
        st.loading = false;
        // The fit or size can change while WIC is decoding. Keep the requested picture,
        // even if shuffle has since moved it, and skip uploading the obsolete bitmap.
        if st.files.get(st.pos) != Some(&path) {
            let Some(pos) = st.files.iter().position(|p| p == &path) else { return };
            st.pos = pos;
        }
        if st.px != px || st.fill != fill {
            Self::photo_load(st, id, st.pos);
            return;
        }
        let opaque = img.as_ref().is_some_and(|i| i.bgra.chunks_exact(4).all(|p| p[3] == 255));
        let bmp = img.and_then(|i| self.gpu.bitmap(&i).map_err(|e| log::warn!("picture bitmap: {e}")).ok());
        let now = crate::beat::now();
        match bmp {
            Some(b) => {
                st.prev = st.cur.take().map(|(_, b)| b);
                st.cur = Some((path, b));
                st.opaque = opaque;
                st.failed = 0;
                st.seeds = (st.seeds.1, st.pos as u32 ^ (st.gen as u32).wrapping_mul(7919));
                st.prev_k = st.shown_at.map(|t| (t.gone() / st.every.max(1) as f32).min(1.2)).unwrap_or(1.0);
                st.shown_at = Some(now);
                st.next_at = Some(now + Duration::from_secs(st.every));
            }
            // (One that can't be read: the next one soon, unless none could be.)
            None => {
                st.failed += 1;
                let wait = if st.failed < st.files.len() { UNREAD_S.min(st.every) } else { st.every };
                st.next_at = Some(now + Duration::from_secs(wait));
            }
        }
        self.widget_due_all(true);
    }

    /// The picture `by` after (before) the one shown.
    pub(super) fn photos_step(&mut self, id: u32, by: i32) {
        let Some(st) = self.wid.photos.get_mut(&(self.cur, id)) else { return };
        let n = st.files.len();
        if n < 2 || st.loading {
            return;
        }
        let i = (st.pos as i64 + by as i64).rem_euclid(n as i64) as usize;
        st.dir = by.signum();
        Self::photo_load(st, id, i);
    }
}

impl Photos {
    fn take_list_request(&mut self, key: &str, now: Instant) -> bool {
        if self.key != key { return true; }
        // Keep the empty-folder UI while checking, but never start two scans for this generation.
        if self.listed && self.files.is_empty() && self.next_at.is_some_and(|at| now >= at) {
            self.next_at = None;
            return true;
        }
        false
    }

    fn next_due(&self) -> Option<Instant> {
        (!self.loading).then_some(self.next_at).flatten()
    }

    fn finish_list(&mut self, mut files: Vec<PathBuf>, now: Instant) {
        if self.shuffle { shuffled(&mut files); }
        // An offline drive and a folder with no pictures can both become usable. Only revisit
        // empty playlists on the active page/sidebar; back off 30s .. 5m after each finished scan.
        self.next_at = if files.is_empty() {
            let wait = (30u64 << self.empty_lists.min(4)).min(300);
            self.empty_lists = self.empty_lists.saturating_add(1);
            Some(now + Duration::from_secs(wait))
        } else {
            self.empty_lists = 0;
            None
        };
        self.files = files;
        self.listed = true;
        self.pos = 0;
    }
}

/// The pictures in a random order (Fisher–Yates, seeded by the clock).
fn shuffled(files: &mut [PathBuf]) {
    let mut x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
    for i in (1..files.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        files.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

#[cfg(test)]
mod reliability {
    use super::*;
    use std::fs;

    #[test]
    fn empty_scan_delays_are_bounded_and_reset_on_recovery() {
        let mut s = Photos { key: "folder".into(), ..Default::default() };
        let mut now = Instant::now();
        for delay in [30, 60, 120, 240, 300, 300, 300] {
            s.finish_list(vec![], now);
            let due = now + Duration::from_secs(delay);
            assert_eq!(s.next_due(), Some(due));
            assert!(s.take_list_request("folder", due));
            assert!(!s.take_list_request("folder", due));
            now = due;
        }
        s.finish_list(vec!["example.png".into()], now);
        assert!(s.next_due().is_none());
        s.finish_list(vec![], now);
        assert_eq!(s.next_due(), Some(now + Duration::from_secs(30)));
    }

    #[test]
    fn empty_or_offline_folder_is_retried_without_relisting_a_good_playlist() {
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("deskboxes-photo-relist-{}-{unique}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let scratch = Scratch(dir);
        for case in ["empty", "returns"] {
            let folder = scratch.0.join(case);
            if case == "empty" { fs::create_dir(&folder).unwrap(); }
            let key = format!("{}|true", folder.display());
            let mut s = Photos::default();
            let start = Instant::now();
            assert!(s.take_list_request(&key, start));
            s.key = key.clone();
            assert!(!s.take_list_request(&key, start), "initial scan already in flight");
            s.finish_list(data::photo_files(folder.clone(), true), start);
            assert!(s.files.is_empty());
            fs::create_dir_all(folder.join("nested")).unwrap();
            let recovered = folder.join("nested").join("created.PNG");
            fs::write(&recovered, b"synthetic path fixture; no decoding").unwrap();
            fs::write(folder.join("ignore.txt"), b"irrelevant").unwrap();
            let retry = s.next_due().expect("a settled empty list must schedule another check");
            assert!(retry > start);
            assert!(!s.take_list_request(&key, retry - Duration::from_millis(1)));
            assert!(s.take_list_request(&key, retry));
            assert_eq!(s.next_due(), None, "pending list can't spin the timer");
            assert!(!s.take_list_request(&key, retry + Duration::from_secs(999)), "only one scan in flight");
            s.finish_list(data::photo_files(folder, true), retry);
            assert_eq!(s.files, [recovered]);
            assert!(!s.take_list_request(&key, retry + Duration::from_secs(9999)), "no periodic scan of a populated playlist");
            assert!(s.take_list_request("different folder", retry));
        }
    }
}
