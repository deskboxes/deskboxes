//! The desktop as it last was, kept as a picture (`still.bin` next to the snapshot) and shown at
//! once at the next start, until the desktop itself is drawn. At sign-in the graphics driver, the
//! fonts and the wallpaper take most of a second to come (`start_device`); the picture needs none
//! of them: a plain window, painted with GDI, from one file.
//!
//! Kept: the pixels where the desktop shows something, over the wallpaper where that shows through
//! them; elsewhere the window lets Windows' own wallpaper through (a color key: of the layered
//! windows painted with GDI, Progman shows a child's only when its opacity or key is set, not one
//! with an alpha of its own). What a widget shows is left out, only its glass is there: an hour-old
//! clock would jump. Not shown over a live wallpaper: it has Windows' under its glass.
//!
//! The window is a thread's own, which answers its messages: the main thread is busy starting.

use crate::app::{App, Drag, T_OVER_ICONS, T_STILL};
use deskboxes_render as r;
use deskboxes_shell::{hide, reg, wallpaper};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const MAGIC: &[u8; 8] = b"DBXSTIL1";

/// One screen's picture.
#[derive(Clone, Debug, PartialEq)]
struct Shot {
    /// Its top-left on the screen, its size, px.
    at: [i32; 4],
    /// The pieces that show something: x, y, width, height in it.
    parts: Vec<[u32; 4]>,
    /// Their pixels (BGRX), one piece's rows after another's.
    px: Vec<u8>,
}

/// One screen's frame, to make a picture of.
struct Frame {
    at: [i32; 4],
    /// Origin (x, y) and width (px) of the rendered `px` rectangle inside `at`.
    origin: (u32, u32),
    stride: u32,
    /// Premultiplied BGRA of the occupied bounding rect (`origin` + `stride`).
    px: Vec<u8>,
    /// Precomputed pieces inside `at` (`pieces(w, h, &reach)`).
    parts: Vec<[u32; 4]>,
    behind: Behind,
}

/// The wallpaper behind a frame.
#[derive(Clone, Default)]
struct Behind {
    /// Its file (none: only the desktop's color), DWPOS_*, where the monitor's top-left is in the
    /// frame, and the monitor's size.
    path: String,
    pos: i32,
    at: (i32, i32),
    size: (i32, i32),
    /// The desktop's color.
    bg: [u8; 3],
}

/// The wallpaper's pixels, where they are.
struct Wall {
    img: Option<deskboxes_core::snapshot::IconImage>,
    /// Where the picture is in the frame: left, top, and its pixels per pixel there.
    left: f32,
    top: f32,
    per: (f32, f32),
    bg: [u8; 3],
}

impl Behind {
    fn read(&self) -> Wall {
        let (mw, mh) = (self.size.0 as f32, self.size.1 as f32);
        let init = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let img = crate::app::decode_wallpaper(&self.path, self.pos, mw, mh, 1);
        if init.is_ok() {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
        let Some((img, (ow, oh))) = img else { return Wall { img: None, left: 0.0, top: 0.0, per: (1.0, 1.0), bg: self.bg } };
        let d = r::wallpaper_rect(self.pos, ow as f32, oh as f32, mw, mh);
        let per = (img.w as f32 / (d.right - d.left).max(1.0), img.h as f32 / (d.bottom - d.top).max(1.0));
        Wall { left: self.at.0 as f32 + d.left, top: self.at.1 as f32 + d.top, per, img: Some(img), bg: self.bg }
    }
}

impl Wall {
    /// The wallpaper at a pixel of the frame (blue, green, red).
    fn at(&self, x: i32, y: i32) -> [u8; 3] {
        let Some(img) = &self.img else { return self.bg };
        let (u, v) = ((x as f32 + 0.5 - self.left) * self.per.0, (y as f32 + 0.5 - self.top) * self.per.1);
        if u < 0.0 || v < 0.0 || u >= img.w as f32 || v >= img.h as f32 {
            return self.bg;
        }
        let (u, v) = ((u - 0.5).max(0.0), (v - 0.5).max(0.0));
        let (x0, y0) = (u as u32, v as u32);
        let (x1, y1) = ((x0 + 1).min(img.w - 1), (y0 + 1).min(img.h - 1));
        let (fx, fy) = (u - x0 as f32, v - y0 as f32);
        let px = |x: u32, y: u32, i: usize| img.bgra[((y * img.w + x) * 4) as usize + i] as f32;
        let sample = |i| {
            let a = px(x0, y0, i) * (1.0 - fx) + px(x1, y0, i) * fx;
            let b = px(x0, y1, i) * (1.0 - fx) + px(x1, y1, i) * fx;
            a * (1.0 - fy) + b * fy
        };
        let left = 255.0 - sample(3);
        let mut out = [0u8; 3];
        for (i, o) in out.iter_mut().enumerate() {
            *o = (sample(i) + f32::from(self.bg[i]) * left / 255.0 + 0.5) as u8;
        }
        out
    }
}

// ------------------------------------------------------------------ what it is for

/// What the picture must have been made for: this version, these screens, this wallpaper and look.
fn key(desktop: bool, fixture: &str) -> String {
    let (mut path, pos, color) = wallpaper::from_registry();
    if let Ok(p) = std::env::var("DESKBOXES_WALLPAPER") {
        path = p;
    }
    let file = std::fs::metadata(&path).ok().map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())));
    format!(
        "{}|{desktop}|{fixture}|{:?}|{}|{}|{path}|{file:?}|{pos}|{color}",
        env!("CARGO_PKG_VERSION"),
        screens(),
        reg::apps_use_light_theme(),
        reg::desktop_icon_size()
    )
}

/// Where the monitors are, and their scales.
pub fn screens() -> Vec<[i32; 5]> {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> windows::core::BOOL {
        let v = unsafe { &mut *(l.0 as *mut Vec<[i32; 5]>) };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut x, mut y) = (96u32, 96u32);
        unsafe {
            let _ = GetMonitorInfoW(h, &mut mi);
            let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(h, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut x, &mut y);
        }
        let m = mi.rcMonitor;
        v.push([m.left, m.top, m.right, m.bottom, x as i32]);
        TRUE
    }
    let mut v: Vec<[i32; 5]> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v.sort();
    v
}

// ------------------------------------------------------------------ the file

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetCompressionWorkSpaceSize(format: u16, compress: *mut u32, fragment: *mut u32) -> i32;
    fn RtlCompressBuffer(format: u16, from: *const u8, from_len: u32, to: *mut u8, to_len: u32, chunk: u32, len: *mut u32, work: *mut u8) -> i32;
    fn RtlDecompressBufferEx(format: u16, to: *mut u8, to_len: u32, from: *const u8, from_len: u32, len: *mut u32, work: *mut u8) -> i32;
}

const XPRESS: u16 = 3;
/// Packed (and unpacked, on several threads) in pieces of this many bytes.
const PIECE: usize = 512 << 10;

fn work_space() -> (usize, usize) {
    let (mut a, mut b) = (0u32, 0u32);
    if unsafe { RtlGetCompressionWorkSpaceSize(XPRESS, &mut a, &mut b) } < 0 {
        return (1 << 20, 1 << 20);
    }
    (a as usize, b as usize)
}

/// Each pixel as what it adds to the one before it.
fn differences(px: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len());
    let mut last = [0u8; 4];
    for p in px.chunks_exact(4) {
        for i in 0..4 {
            out.push(p[i].wrapping_sub(last[i]));
            last[i] = p[i];
        }
    }
    out
}

fn add_up(px: &mut [u8]) {
    let mut last = 0u32;
    for p in px.chunks_exact_mut(4) {
        let d = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        // (Each of the four bytes by itself.)
        last = ((last & 0x7f7f_7f7f) + (d & 0x7f7f_7f7f)) ^ ((last ^ d) & 0x8080_8080);
        p.copy_from_slice(&last.to_le_bytes());
    }
}

/// `px` packed: each piece's length and packed length (the same: as it is), then its bytes.
fn pack(px: &[u8]) -> Vec<u8> {
    let mut work = vec![0u8; work_space().0];
    let mut out = vec![];
    for piece in px.chunks(PIECE) {
        let d = differences(piece);
        let mut to = vec![0u8; d.len()];
        let mut n = 0u32;
        let ok = unsafe { RtlCompressBuffer(XPRESS, d.as_ptr(), d.len() as u32, to.as_mut_ptr(), to.len() as u32, 4096, &mut n, work.as_mut_ptr()) } >= 0;
        let body = if ok && (n as usize) < d.len() { &to[..n as usize] } else { &d[..] };
        out.extend_from_slice(&(d.len() as u32).to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
    }
    out
}

fn unpack(mut b: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut out = vec![0u8; len];
    let mut jobs: Vec<(&mut [u8], &[u8])> = vec![];
    let mut rest = &mut out[..];
    while !rest.is_empty() {
        let (raw, packed) = (u32_at(b, 0)? as usize, u32_at(b, 4)? as usize);
        if raw == 0 || raw > rest.len() || raw > PIECE || !raw.is_multiple_of(4) || packed > raw {
            return None;
        }
        let body = b.get(8..8 + packed)?;
        b = &b[8 + packed..];
        let (to, more) = rest.split_at_mut(raw);
        rest = more;
        jobs.push((to, body));
    }
    let (_, work_len) = work_space();
    let one = |to: &mut [u8], body: &[u8]| -> bool {
        if body.len() == to.len() {
            to.copy_from_slice(body);
        } else {
            let mut work = vec![0u8; work_len];
            let mut n = 0u32;
            if unsafe { RtlDecompressBufferEx(XPRESS, to.as_mut_ptr(), to.len() as u32, body.as_ptr(), body.len() as u32, &mut n, work.as_mut_ptr()) } < 0 || n as usize != to.len() {
                return false;
            }
        }
        add_up(to);
        true
    };
    let ok = std::thread::scope(|s| {
        let threads = jobs.len().min(4);
        let mut each: Vec<Vec<(&mut [u8], &[u8])>> = (0..threads).map(|_| vec![]).collect();
        for (i, j) in jobs.into_iter().enumerate() {
            each[i % threads].push(j);
        }
        let mut mine = each.pop().unwrap_or_default();
        let others: Vec<_> = each.into_iter().map(|v| s.spawn(move || v.into_iter().all(|(to, b)| one(to, b)))).collect();
        let a = mine.drain(..).all(|(to, b)| one(to, b));
        others.into_iter().all(|h| h.join().unwrap_or(false)) && a
    });
    ok.then_some(out)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn encode(key: &str, shots: &[Shot]) -> Vec<u8> {
    let mut b = MAGIC.to_vec();
    let put = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    put(&mut b, key.len() as u32);
    b.extend_from_slice(key.as_bytes());
    put(&mut b, shots.len() as u32);
    for s in shots {
        for v in s.at {
            put(&mut b, v as u32);
        }
        put(&mut b, s.parts.len() as u32);
        for v in s.parts.iter().flatten() {
            put(&mut b, *v);
        }
        let px = pack(&s.px);
        put(&mut b, s.px.len() as u32);
        put(&mut b, px.len() as u32);
        b.extend_from_slice(&px);
    }
    b
}

/// A screen's picture still packed.
struct Packed<'a> {
    at: [i32; 4],
    parts: Vec<[u32; 4]>,
    len: usize,
    px: &'a [u8],
}

impl Packed<'_> {
    fn unpack(self) -> Option<Shot> {
        Some(Shot { at: self.at, parts: self.parts, px: unpack(self.px, self.len)? })
    }

    /// Where on the screen it shows something.
    fn bounds(&self) -> Option<RECT> {
        let first = self.parts.first()?;
        let (l, t, r, b) = self.parts.iter().fold((first[0], first[1], 0, 0), |(l, t, r, b), p| (l.min(p[0]), t.min(p[1]), r.max(p[0] + p[2]), b.max(p[1] + p[3])));
        let (x, y) = (self.at[0], self.at[1]);
        Some(RECT { left: x + l as i32, top: y + t as i32, right: x + r as i32, bottom: y + b as i32 })
    }
}

/// What the file has, if it was made for `key`.
fn open<'a>(b: &'a [u8], key: &str) -> Option<Vec<Packed<'a>>> {
    let mut at = 0usize;
    let mut take = |n: usize| -> Option<&'a [u8]> {
        let s = b.get(at..at.checked_add(n)?)?;
        at += n;
        Some(s)
    };
    let num = |b: &[u8]| u32_at(b, 0);
    if take(8)? != MAGIC {
        return None;
    }
    let len = num(take(4)?)? as usize;
    if take(len)? != key.as_bytes() {
        return None;
    }
    let n = num(take(4)?)?;
    if n > 16 {
        return None;
    }
    let mut shots = vec![];
    for _ in 0..n {
        let mut at = [0i32; 4];
        for v in &mut at {
            *v = num(take(4)?)? as i32;
        }
        let placed = at[..2].iter().all(|v| (-100_000..=100_000).contains(v));
        if !placed || !(1..=16384).contains(&at[2]) || !(1..=16384).contains(&at[3]) {
            return None;
        }
        let (w, h) = (at[2] as u32, at[3] as u32);
        let mut parts = vec![];
        let mut bytes = 0usize;
        for _ in 0..num(take(4)?)? {
            let mut p = [0u32; 4];
            for v in &mut p {
                *v = num(take(4)?)?;
            }
            if p[2] == 0 || p[3] == 0 || p[0] >= w || p[1] >= h || p[2] > w - p[0] || p[3] > h - p[1] {
                return None;
            }
            bytes += p[2] as usize * p[3] as usize * 4;
            parts.push(p);
        }
        // (The pieces are apart: together no more than the screen.)
        let (len, packed) = (num(take(4)?)? as usize, num(take(4)?)? as usize);
        if len != bytes || bytes > w as usize * h as usize * 4 {
            return None;
        }
        shots.push(Packed { at, parts, len, px: take(packed)? });
    }
    Some(shots)
}

// ------------------------------------------------------------------ making one

/// What shows something is kept in whole squares of this size (px).
const TILE: i32 = 16;

/// The pieces of a screen that `reach` touches, whole squares put together.
fn pieces(w: i32, h: i32, reach: &[[i32; 4]]) -> Vec<[u32; 4]> {
    let (across, down) = ((w + TILE - 1) / TILE, (h + TILE - 1) / TILE);
    let mut on = vec![false; (across * down).max(0) as usize];
    for [l, t, r, b] in reach {
        let (l, t, r, b) = ((*l).clamp(0, w), (*t).clamp(0, h), (*r).clamp(0, w), (*b).clamp(0, h));
        if l >= r || t >= b {
            continue;
        }
        for y in t / TILE..=(b - 1) / TILE {
            on[(y * across + l / TILE) as usize..=(y * across + (r - 1) / TILE) as usize].fill(true);
        }
    }
    let mut out: Vec<[u32; 4]> = vec![];
    // The pieces that reach down to the row before: the same run below makes one taller.
    let mut before: Vec<usize> = vec![];
    for y in 0..down {
        let mut here = vec![];
        let mut x = 0;
        while x < across {
            if !on[(y * across + x) as usize] {
                x += 1;
                continue;
            }
            let from = x;
            while x < across && on[(y * across + x) as usize] {
                x += 1;
            }
            let (px, py) = (from * TILE, y * TILE);
            let (pw, ph) = ((x * TILE).min(w) - px, (py + TILE).min(h) - py);
            match before.iter().copied().find(|&i| out[i][0] == px as u32 && out[i][2] == pw as u32) {
                Some(i) => {
                    out[i][3] += ph as u32;
                    here.push(i);
                }
                None => {
                    out.push([px as u32, py as u32, pw as u32, ph as u32]);
                    here.push(out.len() - 1);
                }
            }
        }
        before = here;
    }
    out
}

impl Frame {
    fn shot(&self) -> Shot {
        let parts = self.parts.clone();
        let mut px = Vec::with_capacity(parts.iter().map(|p| (p[2] * p[3] * 4) as usize).sum());
        // (Read when something lets a little of it through, as a shadow does.)
        let mut wall: Option<Wall> = None;
        let (ox, oy) = self.origin;
        let stride = self.stride as usize;
        for [x, y, pw, ph] in &parts {
            for row in *y..y + ph {
                let i = ((row - oy) as usize * stride + (*x - ox) as usize) * 4;
                for (col, p) in self.px[i..i + *pw as usize * 4].chunks_exact(4).enumerate() {
                    if p[3] == 0 {
                        // Nothing: the wallpaper itself.
                        px.extend_from_slice(&[KEY[0], KEY[1], KEY[2], 255]);
                        continue;
                    }
                    let mut q = [p[0], p[1], p[2], 255];
                    if p[3] < 255 {
                        let bg = wall.get_or_insert_with(|| self.behind.read()).at(*x as i32 + col as i32, row as i32);
                        let left = 255 - p[3] as u32;
                        for (c, bg) in q.iter_mut().zip(bg) {
                            *c = (*c as u32 + (bg as u32 * left + 127) / 255).min(255) as u8;
                        }
                    }
                    if q[..3] == KEY {
                        q[0] += 1;
                    }
                    px.extend_from_slice(&q);
                }
            }
        }
        Shot { at: self.at, parts, px }
    }
}

// ------------------------------------------------------------------ showing it

/// The color (blue, green, red) that lets Windows' wallpaper through. No pixel of a picture is it.
const KEY: [u8; 3] = [1, 2, 3];

struct Now {
    /// It may be shown (Deskboxes is on, and no update installs first).
    go: bool,
    /// No picture is shown from now on (one shown stays until `over`).
    late: bool,
    over: bool,
    /// Put back over the desktop's window once (`keep_over`).
    raise: bool,
    /// The thread showing it.
    tid: u32,
    /// For `--check-frames`: what was read.
    kept: Option<Vec<Shot>>,
}

static NOW: Mutex<Now> = Mutex::new(Now { go: false, late: false, over: false, raise: false, tid: 0, kept: None });
static CHANGED: Condvar = Condvar::new();

fn now() -> MutexGuard<'static, Now> {
    NOW.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct Begin {
    pub file: PathBuf,
    /// On the real desktop (else where the test windows of `fixture` are).
    pub desktop: bool,
    pub fixture: String,
    pub t0: Instant,
    /// Keep what was read (`App::still_compare`).
    pub check: bool,
}

/// Get the last picture ready on a thread of its own, which shows it once `go` was called and
/// Explorer's desktop is there.
pub fn begin(b: Begin) {
    if let Err(e) = std::thread::Builder::new().name("still".into()).spawn(move || unsafe { show(b) }) {
        log::warn!("still: no thread: {e}");
    }
}

/// The picture may be shown.
pub fn go() {
    now().go = true;
    CHANGED.notify_all();
}

/// The desktop itself is about to be shown: a picture not on screen yet is not shown any more.
pub fn hold() {
    now().late = true;
    CHANGED.notify_all();
}

/// The desktop's window was shown over the picture, but its live glass is not on screen yet: the
/// picture (if one is shown) is put back over it until `over`.
pub fn keep_over() {
    let mut n = now();
    n.raise = true;
    CHANGED.notify_all();
    if n.tid != 0 {
        let _ = unsafe { PostThreadMessageW(n.tid, WM_APP, WPARAM(0), LPARAM(0)) };
    }
}

/// The desktop itself is shown: the picture goes.
pub fn over() {
    let mut n = now();
    (n.late, n.over) = (true, true);
    CHANGED.notify_all();
    if n.tid != 0 {
        let _ = unsafe { PostThreadMessageW(n.tid, WM_APP, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = ValidateRect(Some(h), None);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

/// A screen's picture as its window shows it.
struct Pane {
    /// Where on the screen (px).
    at: RECT,
    dc: HDC,
    bmp: HBITMAP,
}

// Made on one thread, painted from on another, by one at a time.
unsafe impl Send for Pane {}

impl Pane {
    unsafe fn new(at: RECT, s: &Shot) -> Option<Pane> {
        let (l, t) = ((at.left - s.at[0]) as u32, (at.top - s.at[1]) as u32);
        let (w, h) = (at.right.checked_sub(at.left)?, at.bottom.checked_sub(at.top)?);
        if w <= 0 || h <= 0 {
            return None;
        }
        let pixels = (w as usize).checked_mul(h as usize)?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dc = CreateCompatibleDC(None);
        if bits.is_null() || dc.is_invalid() || SelectObject(dc, bmp.into()).is_invalid() {
            if !dc.is_invalid() {
                let _ = DeleteDC(dc);
            }
            let _ = DeleteObject(bmp.into());
            return None;
        }
        let to = std::slice::from_raw_parts_mut(bits as *mut u32, pixels);
        to.fill(u32::from_le_bytes([KEY[0], KEY[1], KEY[2], 0]));
        let mut from = &s.px[..];
        for [x, y, pw, ph] in &s.parts {
            for row in 0..*ph {
                let i = (y - t + row) as usize * w as usize + (x - l) as usize;
                let (line, rest) = from.split_at(*pw as usize * 4);
                for (d, p) in to[i..i + *pw as usize].iter_mut().zip(line.chunks_exact(4)) {
                    *d = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                }
                from = rest;
            }
        }
        Some(Pane { at, dc, bmp })
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bmp.into());
        }
    }
}

/// The windows showing it; gone with this.
struct Shown(Vec<HWND>);

impl Drop for Shown {
    fn drop(&mut self) {
        for h in &self.0 {
            let _ = unsafe { DestroyWindow(*h) };
        }
    }
}

unsafe fn show(b: Begin) {
    let ms = || b.t0.elapsed().as_secs_f64() * 1000.0;
    // Explorer's icons are there (Deskboxes was turned off, or ended and gave them back): the
    // picture would be over them, both to be seen.
    if b.desktop && hide::reg_hidden() != Some(true) {
        return;
    }
    // (Over a live wallpaper too: the picture is made over one as well now, its glass the blurred
    // copy of the picture Windows was given, and it stays until the live glass shows.)
    let (tell, told) = std::sync::mpsc::channel::<Vec<RECT>>();
    let reading = {
        let (file, desktop, fixture, check) = (b.file.clone(), b.desktop, b.fixture.clone(), b.check);
        std::thread::spawn(move || {
            let bytes = std::fs::read(file).ok()?;
            let shots: Vec<(RECT, Packed)> = open(&bytes, &key(desktop, &fixture))?.into_iter().filter_map(|s| Some((s.bounds()?, s))).collect();
            tell.send(shots.iter().map(|s| s.0).collect()).ok()?;
            let mut panes = vec![];
            let mut kept = vec![];
            for (at, s) in shots {
                let s = s.unpack()?;
                panes.push(Pane::new(at, &s)?);
                if check {
                    kept.push(s);
                }
            }
            if check {
                now().kept = Some(kept);
            }
            Some((bytes.len(), panes))
        })
    };
    // The window class meanwhile, and the first window of it: what a first window loads.
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hinst.into(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("DeskboxesStill"), ..Default::default() };
    RegisterClassW(&wc);
    if let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("DeskboxesStill"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(hinst.into()), None) {
        let _ = DestroyWindow(h);
    }
    let Ok(places) = told.recv() else { return };
    let t_told = ms();
    // Explorer's desktop: there already, or (at sign-in) any moment.
    let mut parent = HWND::default();
    while b.desktop && parent.is_invalid() {
        parent = hide::host();
        if !parent.is_invalid() {
            break;
        }
        if now().late {
            return;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    let t_parent = ms();
    // The windows, seen through until painted.
    let key = COLORREF(u32::from_le_bytes([KEY[2], KEY[1], KEY[0], 0]));
    let mut shown = Shown(vec![]);
    for at in &places {
        let mut p = POINT { x: at.left, y: at.top };
        if b.desktop {
            let _ = ScreenToClient(parent, &mut p);
        }
        let (w, h) = (at.right - at.left, at.bottom - at.top);
        // (Not telling Explorer, which is busy starting, of a child window: it would be waited for.)
        let ex = WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOPARENTNOTIFY;
        let style = if b.desktop { WS_CHILD | WS_CLIPSIBLINGS } else { WS_POPUP };
        let Ok(win) = CreateWindowExW(ex, w!("DeskboxesStill"), None, style, p.x, p.y, w, h, b.desktop.then_some(parent), None, Some(hinst.into()), None) else { return };
        shown.0.push(win);
        let _ = SetLayeredWindowAttributes(win, key, 0, LWA_COLORKEY | LWA_ALPHA);
        let _ = SetWindowPos(win, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    let t_windows = ms();
    let Ok(Some((bytes, panes))) = reading.join() else { return };
    let t_ready = ms();
    struct TidGuard;
    impl Drop for TidGuard {
        fn drop(&mut self) {
            now().tid = 0;
        }
    }
    let _tid_guard = {
        let mut n = now();
        while !n.go && !n.late {
            n = CHANGED.wait(n).unwrap_or_else(|p| p.into_inner());
        }
        if n.late || panes.is_empty() {
            return;
        }
        n.tid = windows::Win32::System::Threading::GetCurrentThreadId();
        TidGuard
    };
    let t_go = ms();
    for (win, p) in shown.0.iter().zip(&panes) {
        let dc = GetDC(Some(*win));
        let _ = BitBlt(dc, 0, 0, p.at.right - p.at.left, p.at.bottom - p.at.top, Some(p.dc), 0, 0, SRCCOPY);
        ReleaseDC(Some(*win), dc);
    }
    let _ = GdiFlush();
    if now().late {
        return;
    }
    for win in &shown.0 {
        let _ = SetLayeredWindowAttributes(*win, key, 255, LWA_COLORKEY | LWA_ALPHA);
    }
    drop(panes);
    log::info!(
        "PHASE still shown ms={:.1} (file open {t_told:.1}, desktop there {t_parent:.1}, windows {t_windows:.1}, unpacked {t_ready:.1}, may be shown {t_go:.1}); {} KB, {} screen(s)",
        ms(),
        bytes >> 10,
        shown.0.len()
    );
    // Until the desktop itself is there: over Explorer's icon view, which may come after it.
    let limit = Instant::now();
    loop {
        MsgWaitForMultipleObjects(None, false, 15, QS_ALLINPUT);
        let mut m = MSG::default();
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&m);
        }
        let (late, over, raise) = {
            let mut n = now();
            (n.late, n.over, std::mem::take(&mut n.raise))
        };
        if over || limit.elapsed().as_secs() > 60 {
            break;
        }
        if raise {
            for win in &shown.0 {
                let _ = SetWindowPos(*win, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            log::info!("still: kept over the desktop until its live glass shows");
        }
        if b.desktop && !late && under_icons(parent, &shown.0) {
            for win in &shown.0 {
                let _ = SetWindowPos(*win, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
    // (What replaces it is on its way: two frames later it is on screen.)
    for _ in 0..2 {
        let _ = DwmFlush();
    }
    drop(shown);
    drop(_tid_guard);
    log::info!("still: gone at {:.1} ms", ms());
}

/// Explorer's icon view is over the picture.
unsafe fn under_icons(parent: HWND, shown: &[HWND]) -> bool {
    let view = hide::defview();
    let mut h = GetWindow(parent, GW_CHILD).unwrap_or_default();
    while !h.is_invalid() && !shown.contains(&h) {
        if h == view {
            return true;
        }
        h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
    }
    false
}

// ------------------------------------------------------------------ keeping it up to date

/// The picture of the desktop as it is now.
#[derive(Default)]
pub struct Still {
    /// What the desktop shows has changed since the picture: when, the last time.
    due: Option<Instant>,
    /// What the picture shows (`List::sign` of its screens).
    sign: u64,
    /// The picture is being drawn: widgets without what they show.
    pub drawing: bool,
    /// Checks of `still_over_icons` left to do.
    pub checks: u32,
}

/// The picture is made once nothing has changed for this long.
const REST: Duration = Duration::from_secs(3);

/// How often the picture kept was thrown away: one being written then is not kept.
static FORGOTTEN: AtomicU32 = AtomicU32::new(0);
/// Latest queued write job: an older job waking up behind a newer one does not overwrite it.
static JOB_GEN: AtomicU64 = AtomicU64::new(0);

/// Where the picture is kept.
pub fn file(paths: &crate::Paths) -> PathBuf {
    paths.snapshot.with_file_name("still.bin")
}

/// Which test screens a picture is of.
pub fn fixture_of(args: &crate::Args) -> String {
    match &args.desktop_dir {
        Some(d) => format!("{}|{}|{}", d.display(), args.screens.as_deref().unwrap_or(""), args.one_screen),
        None => String::new(),
    }
}

/// Whether this run shows a picture and keeps it.
pub fn wanted(args: &crate::Args) -> bool {
    if args.window {
        args.still
    } else {
        !args.no_hide && args.desktop_dir.is_none()
    }
}

impl App {
    /// Came up before Explorer had: its icon view (empty, but it takes the mouse) can come over our
    /// windows while it goes on starting. Back under them, for the first half minute.
    pub fn still_over_icons(&mut self) {
        self.still.checks = self.still.checks.saturating_sub(1);
        if self.still.checks == 0 {
            unsafe {
                let _ = KillTimer(Some(self.msg_hwnd), T_OVER_ICONS);
            }
        }
        if !self.desktop_mode || self.is_above() {
            return;
        }
        let others = self.screens.iter().enumerate().filter(|(k, _)| *k != self.cur).map(|(_, s)| s.hwnd);
        for h in others.chain([self.hwnd]).filter(|h| !h.is_invalid()) {
            unsafe {
                if under_icons(hide::host(), &[h]) {
                    log::info!("Explorer's icon view came over the desktop: back under it");
                    let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }

    /// What the desktop shows has changed.
    pub fn still_soon(&mut self) {
        if !self.quitting && wanted(&self.args) && self.still.due.replace(Instant::now()).is_none() {
            self.still_again(REST);
        }
    }

    fn still_again(&self, after: Duration) {
        unsafe { SetTimer(Some(self.msg_hwnd), T_STILL, after.as_millis() as u32 + 10, None) };
    }

    pub fn still_timer(&mut self) {
        match self.still.due {
            Some(t) if t.elapsed() < REST => self.still_again(REST - t.elapsed()),
            Some(_) if self.tracking_leave => {
                // Pointer rests on the desktop: pause the timer instead of waking every 3 s;
                // `still_resume` restarts it once the pointer leaves (`WM_MOUSELEAVE`).
                unsafe {
                    let _ = KillTimer(Some(self.msg_hwnd), T_STILL);
                }
            }
            Some(_) if !self.still_possible() => self.still_again(REST),
            due => {
                unsafe {
                    let _ = KillTimer(Some(self.msg_hwnd), T_STILL);
                }
                self.still.due = None;
                if due.is_some() {
                    if let Some(j) = self.still_job() {
                        j.later();
                    }
                }
            }
        }
    }

    /// Resume a still capture that paused while the pointer rested on the desktop.
    pub fn still_resume(&mut self) {
        if !self.quitting && wanted(&self.args) && self.still.due.is_some() {
            self.still_again(REST);
        }
    }

    /// The picture kept shows what is not to be seen any more (privacy mode): it goes now, not with
    /// the next one.
    pub fn still_forget(&mut self) {
        if wanted(&self.args) {
            FORGOTTEN.fetch_add(1, SeqCst);
            self.still.sign = 0;
            let _ = std::fs::remove_file(file(&self.paths));
        }
    }

    /// The session ends: a change the picture does not have yet goes into it.
    pub fn still_at_end(&mut self) {
        if wanted(&self.args) && self.still.due.take().is_some() && self.still_possible() {
            if let Some(j) = self.still_job() {
                j.write();
            }
        }
    }

    /// The desktop is as a start would show it, but for what is selected or pointed at: nothing is
    /// moving, being dragged, typed, searched or shown otherwise for now.
    fn still_possible(&self) -> bool {
        let s = &self.search;
        self.scanned_once
            && self.frame_ok
            && self.device.lost.is_none()
            && matches!(self.drag, Drag::None)
            && self.drop_at.is_none()
            && self.rename.is_none()
            && self.box_edit.is_none()
            && self.revealed.is_empty()
            && !self.diag
            && !(s.open || s.focused || s.panel || s.filter.is_some() || s.scope.is_some())
            && !self.tucked.0
            && !self.is_above()
            && self.page_frame().is_none()
            && !self.motion().other
    }

    /// The picture of the desktop as it is now, if it is another than the one kept.
    fn still_job(&mut self) -> Option<Job> {
        let t = Instant::now();
        let lists = self.still_lists();
        let sign = lists.iter().fold(lists.len() as u64, |h, d| h.rotate_left(9) ^ d.list.sign());
        if lists.is_empty() || sign == self.still.sign {
            return None;
        }
        let t_lists = t.elapsed();
        let frames = lists.iter().map(|d| d.frame(&self.gpu)).collect::<r::R<Vec<_>>>().map_err(|e| log::warn!("still: {e}")).ok()?;
        self.gpu.trim();
        self.still.sign = sign;
        log::info!("still: {} screen(s) drawn in {:.1} ms (recorded in {:.1})", frames.len(), t.elapsed().as_secs_f64() * 1000.0, t_lists.as_secs_f64() * 1000.0);
        let gen = JOB_GEN.fetch_add(1, SeqCst) + 1;
        Some(Job {
            file: file(&self.paths),
            key: key(!self.args.window, &fixture_of(&self.args)),
            frames,
            forgotten: FORGOTTEN.load(SeqCst),
            gen,
        })
    }

    /// Every screen's frame as a start shows it: nothing selected, pointed at or in use, the main
    /// screen the one in use.
    fn still_lists(&mut self) -> Vec<Drawn> {
        let t = Instant::now();
        let cur = self.cur;
        let sel = std::mem::take(&mut self.sel);
        let hover = self.hover.take();
        let marks = std::mem::take(&mut self.highlights);
        let hdr = self.hover_hdr.take();
        let tip = self.tip.take();
        let past = t.checked_sub(Duration::from_secs(5)).unwrap_or(t);
        let active = std::mem::replace(&mut self.desk_active, (false, past));
        let on_box = std::mem::replace(&mut self.blend_hover, (None, None, past));
        self.still.drawing = true;
        let lists: Vec<Drawn> = (0..self.screens.len().max(1))
            .filter_map(|k| {
                self.use_screen(k);
                // (Over a live wallpaper too: its glass is the blurred copy of the picture Windows
                // was given, as `glass_live` is off while this is drawn.)
                self.paint_inactive = k != 0;
                let d = self.still_list();
                self.paint_inactive = false;
                d
            })
            .collect();
        self.still.drawing = false;
        self.use_screen(cur);
        (self.sel, self.hover, self.highlights, self.hover_hdr, self.tip) = (sel, hover, marks, hdr, tip);
        (self.desk_active, self.blend_hover) = (active, on_box);
        lists
    }

    /// The frame of the screen in use, as recorded for a picture.
    fn still_list(&mut self) -> Option<Drawn> {
        let (w, h) = self.surf.as_ref().map(|s| (s.w as i32, s.h as i32))?;
        self.prepare();
        let (rdc, dip) = (self.gpu.rdc.clone(), self.size_dip);
        *self.paint_memo.borrow_mut() = Some(Default::default());
        let back = r::List::new(&rdc, dip.0, dip.1, |dc| self.paint_back(dc));
        let list = r::List::new(&rdc, dip.0, dip.1, |dc| self.paint_frame(dc));
        *self.paint_memo.borrow_mut() = None;
        let (back, list) = (back.ok()?.count(), list.ok()?);
        let (path, pos, color) = &self.wall_used;
        let (c, m) = (color.to_le_bytes(), &self.mon);
        let at = (m.left - self.origin_px.x, m.top - self.origin_px.y);
        let behind = Behind { path: path.clone(), pos: *pos, at, size: (m.right - m.left, m.bottom - m.top), bg: [c[2], c[1], c[0]] };
        Some(Drawn { at: [self.origin_px.x, self.origin_px.y, w, h], scale: self.scale, back, list, behind })
    }

    /// `--check-frames`: the first frames against the picture shown before them.
    pub fn still_compare(&mut self) {
        let Some(shots) = now().kept.take() else { return };
        for (at, f) in self.still_lists().iter().map(|d| (d.at, d.frame(&self.gpu))) {
            let Ok(f) = f else { continue };
            let now = f.shot();
            let Some(was) = shots.iter().find(|s| s.at == at) else {
                if now.parts.is_empty() {
                    continue;
                }
                log::error!("CHECK still: no picture at {at:?} (but at {:?})", shots.iter().map(|s| s.at).collect::<Vec<_>>());
                continue;
            };
            let (mut n, mut worst) = (0u32, 0u8);
            for (a, b) in was.px.chunks_exact(4).zip(now.px.chunks_exact(4)) {
                let d = (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0);
                n += (d > 0) as u32;
                worst = worst.max(d);
            }
            let same = was.parts == now.parts;
            log::log!(
                if same && n == 0 { log::Level::Info } else { log::Level::Error },
                "CHECK still at {at:?}: {} px in {} piece(s), the same pieces {same}; {n} px differ, by at most {worst}",
                now.px.len() / 4,
                now.parts.len()
            );
        }
    }
}

/// A screen's frame as recorded.
struct Drawn {
    at: [i32; 4],
    scale: f32,
    /// How many of its first entries are the wallpaper.
    back: usize,
    list: r::List,
    behind: Behind,
}

impl Drawn {
    fn frame(&self, gpu: &r::Gpu) -> r::R<Frame> {
        let at = |v: f32, by: i32| (v.clamp(-1e5, 1e5) * self.scale).round() as i32 + by;
        let reach: Vec<[i32; 4]> = self.list.reach(self.back).iter().map(|b| [at(b.left, -2), at(b.top, -2), at(b.right, 2), at(b.bottom, 2)]).collect();
        let parts = pieces(self.at[2], self.at[3], &reach);
        if parts.is_empty() {
            return Ok(Frame { at: self.at, origin: (0, 0), stride: 0, px: vec![], parts, behind: self.behind.clone() });
        }
        // Render only the occupied bounding rectangle instead of a full-screen render target + staging texture.
        let (ox, oy, right, bottom) = parts.iter().fold((u32::MAX, u32::MAX, 0u32, 0u32), |(l, t, r, b), p| {
            (l.min(p[0]), t.min(p[1]), r.max(p[0] + p[2]), b.max(p[1] + p[3]))
        });
        let (ow, oh) = (right - ox, bottom - oy);
        let px = self.list.pixels_rect(gpu, self.scale, ox as i32, oy as i32, ow, oh)?;
        Ok(Frame { at: self.at, origin: (ox, oy), stride: ow, px, parts, behind: self.behind.clone() })
    }
}

/// A picture to write.
struct Job {
    file: PathBuf,
    key: String,
    frames: Vec<Frame>,
    forgotten: u32,
    gen: u64,
}

impl Job {
    /// On a thread behind everything else.
    fn later(self) {
        let r = std::thread::Builder::new().name("still-write".into()).spawn(move || {
            unsafe {
                use windows::Win32::System::Threading::*;
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            self.write();
        });
        if let Err(e) = r {
            log::warn!("still: no thread: {e}");
        }
    }

    fn write(self) {
        // One at a time: changes are seconds apart, but for one at the end.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
        if FORGOTTEN.load(SeqCst) != self.forgotten || JOB_GEN.load(SeqCst) != self.gen {
            return;
        }
        let t = Instant::now();
        let shots: Vec<Shot> = self.frames.iter().map(|f| f.shot()).collect();
        let b = encode(&self.key, &shots);
        if FORGOTTEN.load(SeqCst) != self.forgotten || JOB_GEN.load(SeqCst) != self.gen {
            return;
        }
        match deskboxes_core::persist::write_atomic(&self.file, &b) {
            Ok(()) => log::info!("still: {} KB shown kept as {} KB in {:.0} ms", shots.iter().map(|s| s.px.len()).sum::<usize>() >> 10, b.len() >> 10, t.elapsed().as_secs_f64() * 1000.0),
            Err(e) => log::warn!("still: {e}"),
        }
        // (Thrown away meanwhile: one that was made before that.)
        if FORGOTTEN.load(SeqCst) != self.forgotten {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_interpolates_alpha_with_color() {
        let wall = Wall {
            img: Some(deskboxes_core::snapshot::IconImage { w: 2, h: 1, bgra: vec![0, 0, 0, 0, 0, 0, 200, 255] }),
            left: -0.5,
            top: 0.0,
            per: (1.0, 1.0),
            bg: [100, 100, 100],
        };
        assert_eq!(wall.at(0, 0), [50, 50, 150]);
    }

    fn unpacked(b: &[u8], key: &str) -> Option<Vec<Shot>> {
        open(b, key)?.into_iter().map(Packed::unpack).collect()
    }

    /// A frame of `w` × `h` with something at each of `reach`.
    fn frame(w: i32, h: i32, reach: &[[i32; 4]]) -> Frame {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            // (A slope, some noise, and the key's own color here and there.)
            let v = ((x * 3 + y * 5) % 251) as u8;
            p.copy_from_slice(&if x % 37 == 0 { [1, 2, 3, 255] } else { [v, v ^ (y as u8 & 7), (x * y % 255) as u8, 255] });
        }
        let parts = pieces(w, h, reach);
        Frame { at: [-100, 50, w, h], origin: (0, 0), stride: w as u32, px, parts, behind: Behind { bg: [9, 8, 7], ..Default::default() } }
    }

    #[test]
    fn pieces_cover_what_is_shown_once() {
        let reach = [[3, 3, 100, 60], [90, 40, 200, 47], [-50, 190, 10, 400], [299, 199, 400, 300], [50, 50, 50, 90], [0, 100, 300, 101]];
        let got = pieces(300, 200, &reach);
        let mut times = vec![0u8; 300 * 200];
        for [x, y, w, h] in &got {
            assert!(x + w <= 300 && y + h <= 200);
            for r in *y..y + h {
                for c in *x..x + w {
                    times[(r * 300 + c) as usize] += 1;
                }
            }
        }
        for y in 0..200 {
            for x in 0..300 {
                let inside = reach.iter().any(|[l, t, r, b]| x >= *l && x < *r && y >= *t && y < *b);
                let n = times[(y * 300 + x) as usize];
                assert!(n <= 1, "{x},{y} in {n} pieces");
                assert!(!inside || n == 1, "{x},{y} left out");
            }
        }
        // A box is one piece, not a row of them for each line.
        assert_eq!(pieces(640, 480, &[[32, 32, 320, 320]]), [[32, 32, 288, 288]]);
        assert!(pieces(640, 480, &[]).is_empty());
    }

    #[test]
    fn a_picture_comes_back_as_it_was() {
        // (Larger than a piece of packing, so that several threads unpack it.)
        let shots = vec![frame(1000, 700, &[[0, 0, 1000, 600], [10, 650, 60, 700]]).shot(), frame(64, 64, &[]).shot()];
        assert!(shots[0].px.len() > 2 * PIECE);
        assert!(shots[0].px.chunks_exact(4).all(|p| p[..3] != KEY && p[3] == 255));
        let b = encode("k", &shots);
        assert!(b.len() < shots[0].px.len());
        assert_eq!(unpacked(&b, "k").as_ref(), Some(&shots));
        assert_eq!(unpacked(&b, "another"), None);
    }

    #[test]
    fn where_no_wallpaper_is_the_color_shows() {
        let f = Frame { at: [0, 0, 16, 16], origin: (0, 0), stride: 16, px: [100, 0, 50, 128].repeat(256), parts: vec![[0, 0, 16, 16]], behind: Behind { bg: [255, 200, 0], ..Default::default() } };
        assert_eq!(f.shot().px[..4], [227, 100, 50, 255]);
    }

    #[test]
    fn where_nothing_is_drawn_the_wallpaper_itself_shows() {
        let mut px = [0, 0, 0, 0].repeat(256);
        px[..4].copy_from_slice(&[1, 2, 3, 255]);
        px[4..8].copy_from_slice(&[40, 50, 60, 255]);
        let s = Frame { at: [0, 0, 16, 16], origin: (0, 0), stride: 16, px, parts: vec![[0, 0, 16, 16]], behind: Behind::default() }.shot();
        assert_eq!(s.px[..12], [2, 2, 3, 255, 40, 50, 60, 255, 1, 2, 3, 255]);
        assert!(s.px[8..].chunks_exact(4).all(|p| p[..3] == KEY));
    }

    #[test]
    fn the_wallpaper_behind_is_where_it_is_on_the_screen() {
        // Two by two, shown twice as large, 10 px in.
        let img = deskboxes_core::snapshot::IconImage { w: 2, h: 2, bgra: vec![0, 0, 0, 255, 200, 0, 0, 255, 0, 100, 0, 255, 200, 100, 0, 255] };
        let w = Wall { img: Some(img), left: 10.0, top: 0.0, per: (0.5, 0.5), bg: [7, 8, 9] };
        assert_eq!(w.at(9, 0), [7, 8, 9]);
        assert_eq!(w.at(14, 0), [7, 8, 9]);
        assert_eq!(w.at(10, 0), [0, 0, 0]);
        assert_eq!(w.at(13, 3), [200, 100, 0]);
        // In between: some of both.
        assert_eq!(w.at(11, 0), [50, 0, 0]);
        assert_eq!(w.at(12, 0), [150, 0, 0]);
    }

    #[test]
    fn a_damaged_file_is_no_picture() {
        let shots = vec![frame(400, 300, &[[16, 16, 200, 200]]).shot()];
        let b = encode("k", &shots);
        for cut in (0..b.len()).step_by(97) {
            assert_eq!(unpacked(&b[..cut], "k"), None, "cut at {cut}");
        }
        // Any byte turned: no picture, or one of the same size (never a crash).
        for i in 0..b.len() {
            let mut c = b.clone();
            c[i] ^= 0x41;
            for s in unpacked(&c, "k").into_iter().flatten() {
                assert_eq!(s.px.len(), s.parts.iter().map(|p| (p[2] * p[3] * 4) as usize).sum::<usize>());
            }
        }
        assert_eq!(unpacked(b"", "k"), None);
        assert_eq!(unpacked(MAGIC, ""), None);
    }
}
