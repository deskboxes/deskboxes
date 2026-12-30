//! Drawing for widgets: text placed by its baseline, smooth shapes and gradients made from
//! Direct2D geometry, the glass a widget can sit on (made as a box's), and the soft shadow that
//! keeps a widget without a background readable on any wallpaper.

use super::{Ground, Look};
use crate::app::App;
use deskboxes_core::Rect;
use deskboxes_render::{self as r, rgba, Color, Dc, Hash, Layer, Paint, Path, RectF, Shape, TextLayout};
use std::collections::HashMap;
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_numerics::{Matrix3x2, Vector2};

pub type R<T> = r::R<T>;

pub fn rf(x: Rect) -> RectF {
    RectF { left: x.x, top: x.y, right: x.right(), bottom: x.bottom() }
}

pub fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

/// `c` with its alpha multiplied by `a`.
pub fn alpha(c: Color, a: f32) -> Color {
    Color { a: c.a * a, ..c }
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

/// Relative luminance (0 black … 1 white).
pub fn lum(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

pub fn hex(s: &str) -> Option<Color> {
    let h = s.trim().trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6)?;
    Some(rgba((v >> 16) as u8, (v >> 8) as u8, v as u8, 1.0))
}

// ------------------------------------------------------------------ text

/// The typefaces: Windows 11's own (Segoe UI Variable: Display for big numbers, Text for
/// reading, Small for captions) and its icon font.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    Display,
    Text,
    Small,
    Icons,
}

impl Face {
    pub fn family(self) -> &'static str {
        match self {
            Face::Display => "Segoe UI Variable Display",
            Face::Text => "Segoe UI Variable Text",
            Face::Small => "Segoe UI Variable Small",
            Face::Icons => "Segoe Fluent Icons",
        }
    }
}

/// A line of text laid out: its width, where its baseline is from its top, and the box its
/// ink fills (left, top, right, bottom from its top-left: a glyph is centred by that).
#[derive(Clone)]
pub struct Line {
    pub l: TextLayout,
    pub w: f32,
    pub base: f32,
    pub ink: (f32, f32, f32, f32),
}

type TextKey = (String, String, u32, i32, u32);

/// Text formats and laid-out lines, kept between frames (a clock lays out one new line a second).
#[derive(Default)]
pub struct TextCache {
    formats: HashMap<(String, u32, i32), IDWriteTextFormat>,
    lines: HashMap<TextKey, Line>,
    /// The font the widget being drawn chose for its text ("" Windows' own).
    font: String,
}

/// Stands for the fonts of the style Glass, where they are on this PC. (They may not come with Deskboxes.)
const GLASS_FONT: &str = "\u{1}glass";

/// Whether they are.
pub fn glass_fonts() -> bool {
    static HERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HERE.get_or_init(|| ["SF Pro Text", "SF Pro Display"].into_iter().all(deskboxes_render::has_font))
}

fn family_in(font: &str, face: Face) -> String {
    match face {
        Face::Icons => face.family().to_string(),
        _ if font.is_empty() => face.family().to_string(),
        _ if font == GLASS_FONT => if face == Face::Display { "SF Pro Display" } else { "SF Pro Text" }.to_string(),
        _ => font.to_string(),
    }
}

impl App {
    /// `s` on one line in `face` at `size` DIPs and `weight` (400 regular, 600 semibold …),
    /// cut with an ellipsis past `max_w`.
    pub(super) fn line(&self, s: &str, face: Face, size: f32, weight: i32, max_w: f32) -> Option<Line> {
        let mut c = self.wid.text.borrow_mut();
        let fam = family_in(&c.font, face);
        let key = (s.to_string(), fam, (size * 8.0).round() as u32, weight, max_w.max(0.0).round() as u32);
        if let Some(l) = c.lines.get(&key) {
            return Some(l.clone());
        }
        let fk = (key.1.clone(), key.2, weight);
        let tf = match c.formats.get(&fk) {
            Some(tf) => tf.clone(),
            None => unsafe {
                let fam = HSTRING::from(fk.0.as_str());
                let tf = self
                    .gpu
                    .dwrite
                    .CreateTextFormat(PCWSTR(fam.as_ptr()), None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, windows::core::w!(""))
                    .ok()?;
                let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                c.formats.insert(fk, tf.clone());
                tf
            },
        };
        let line = unsafe {
            let w16: Vec<u16> = s.encode_utf16().collect();
            let l = self.gpu.dwrite.CreateTextLayout(&w16, &tf, max_w.max(1.0), size * 3.0).ok()?;
            // Display's numbers (a clock, a temperature, a price) in tabular figures: a time
            // keeps its width as its digits change.
            if face == Face::Display {
                if let Ok(t) = self.gpu.dwrite.CreateTypography() {
                    let _ = t.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 });
                    let _ = l.SetTypography(&t, DWRITE_TEXT_RANGE { startPosition: 0, length: w16.len() as u32 });
                }
            }
            if let Ok(sign) = self.gpu.dwrite.CreateEllipsisTrimmingSign(&l) {
                let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = l.SetTrimming(&t, &sign);
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            let mut lm = [DWRITE_LINE_METRICS::default(); 1];
            let mut n = 0u32;
            let _ = l.GetLineMetrics(Some(&mut lm), &mut n);
            // (Overhangs are measured from the layout's box: its width and height as made.)
            let o = l.GetOverhangMetrics().unwrap_or_default();
            let fin = |v: f32| if v.is_finite() { v.clamp(-2000.0, 2000.0) } else { 0.0 };
            let ink = (-fin(o.left), -fin(o.top), max_w.max(1.0) + fin(o.right), size * 3.0 + fin(o.bottom));
            Line { l, w: m.width.min(max_w.max(1.0)), base: lm[0].baseline, ink }
        };
        if c.lines.len() > 600 {
            c.lines.clear();
        }
        c.lines.insert(key, line.clone());
        Some(line)
    }

    /// The font family text in `face` is laid out in now (the widget's own, else Windows').
    pub(super) fn family(&self, face: Face) -> String {
        let c = self.wid.text.borrow();
        family_in(&c.font, face)
    }

    /// The font the next text is laid out in (a widget's own; "" for Windows').
    /// The font of `w`: the one chosen for it, else its style's.
    pub(super) fn set_font_of(&self, w: &deskboxes_core::Widget) {
        self.set_font(if w.opt("font").is_empty() && super::is_glass(w) && glass_fonts() { GLASS_FONT } else { w.opt("font") });
    }

    /// The next text is that of something in the style Glass, or Windows'.
    pub(crate) fn set_font_glass(&self, glass: bool) {
        self.set_font(if glass && glass_fonts() { GLASS_FONT } else { "" });
    }

    pub(crate) fn set_font(&self, font: &str) {
        let mut c = self.wid.text.borrow_mut();
        if c.font != font {
            c.font = font.to_string();
        }
    }

    /// Draw `s` with its baseline at `y`: its left edge at `x` (`align` 0), its middle (0.5) or
    /// its right edge (1). Returns its width.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn text(&self, dc: &Dc, s: &str, face: Face, size: f32, weight: i32, x: f32, y: f32, align: f32, max_w: f32, c: Color) -> R<f32> {
        if s.is_empty() || c.a <= 0.0 {
            return Ok(0.0);
        }
        let Some(l) = self.line(s, face, size, weight, max_w) else { return Ok(0.0) };
        let (left, top, shade) = (x - l.w * align, r::on_pixel(y, self.scale) - l.base, self.wid.shade.get());
        // (Only the letters on the glass itself, light or dark as they are there: not those on a button.)
        let light = c.r + c.g + c.b > 1.5;
        if shade.abs() > 0.0 && light == (shade > 0.0) {
            let shade = shade.abs();
            r::draw_text_soft_color(dc, &l.l, left, top, c, if light { rgba(0, 0, 0, shade) } else { rgba(255, 255, 255, shade) })?;
        } else {
            r::draw_text(dc, &l.l, left, top, c)?;
        }
        // (Cut off: its tooltip says all of it, in every widget.)
        if let Some((id, from)) = self.wid.cut_in.get().filter(|_| face != Face::Icons && l.w > max_w - 2.0 * size && self.text_width(s, face, size, weight) > max_w + 0.5) {
            let (at, k) = (dc.at(), from.M11.max(0.01));
            let r = Rect::new(x - l.w * align + (at.M31 - from.M31) / k, y - size + (at.M32 - from.M32) / k, l.w, size * 1.4);
            self.wid.cut.borrow_mut().entry(id).or_default().push((r, s.to_string()));
        }
        Ok(l.w)
    }

    /// `s` in the widget's font over up to `most` lines `width` wide, centered. (Both the format and
    /// the layout are kept: it is drawn again each second.)
    pub(super) fn para(&self, s: &str, size: f32, weight: i32, width: f32, line_h: f32, most: u32) -> Option<TextLayout> {
        let tf = {
            let mut c = self.wid.text.borrow_mut();
            let fam = family_in(&c.font, Face::Text);
            // (Apart from `line`'s, which do not wrap.)
            let key = (fam, (size * 8.0).round() as u32 | 1 << 31, weight);
            match c.formats.get(&key) {
                Some(f) => f.clone(),
                None => {
                    let f = self.gpu.text_format_weight(&key.0, size, weight).ok()?;
                    c.formats.insert(key, f.clone());
                    f
                }
            }
        };
        self.gpu.label(&tf, s, width, line_h, most, true).ok()
    }

    /// A large number, at `x` by what is seen of it: a "1" has much room on both sides, and would stand apart from
    /// the lines over and under it. Its width as `text` gives it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn figure(&self, dc: &Dc, s: &str, size: f32, weight: i32, x: f32, y: f32, align: f32, max_w: f32, c: Color) -> R<f32> {
        // (Small letters have a little room too.)
        const ROOM: f32 = 0.8;
        let off = self.line(s, Face::Display, size, weight, max_w).map_or(0.0, |l| (1.0 - align) * (ROOM - l.ink.0) + align * (l.w - l.ink.2 - ROOM));
        self.text(dc, s, Face::Display, size, weight, x + off, y, align, max_w, c)
    }

    pub(crate) fn text_width(&self, s: &str, face: Face, size: f32, weight: i32) -> f32 {
        self.line(s, face, size, weight, 10_000.0).map(|l| l.w).unwrap_or(0.0)
    }

    /// A glyph of the icon font, its ink centred on (`cx`, `cy`) (an icon's drawing is not
    /// always in the middle of its em square: a chevron leans to its point).
    pub(crate) fn glyph(&self, dc: &Dc, g: &str, size: f32, cx: f32, cy: f32, c: Color) -> R<()> {
        let Some(l) = self.line(g, Face::Icons, size, 400, size * 4.0) else { return Ok(()) };
        let (x0, y0, x1, y1) = l.ink;
        r::draw_text(dc, &l.l, cx - (x0 + x1) / 2.0, r::on_pixel(cy - (y0 + y1) / 2.0 + l.base, self.scale) - l.base, c)
    }
}

// ------------------------------------------------------------------ geometry

pub struct Shapes {
    pub round: ID2D1StrokeStyle,
}

impl Shapes {
    pub fn new(f: &ID2D1Factory1) -> R<Shapes> {
        let p = D2D1_STROKE_STYLE_PROPERTIES1 {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
            transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
        };
        Ok(Shapes { round: unsafe { f.CreateStrokeStyle(&p, None)?.cast()? } })
    }
}

/// The box around `pts`.
fn around(pts: &[(f32, f32)]) -> RectF {
    let side = |f: fn(f32, f32) -> f32, at: fn(&(f32, f32)) -> f32| pts.iter().map(at).reduce(f).unwrap_or(0.0);
    RectF { left: side(f32::min, |p| p.0), top: side(f32::min, |p| p.1), right: side(f32::max, |p| p.0), bottom: side(f32::max, |p| p.1) }
}

/// A path through `pts` (closed: a polygon).
pub fn polyline(f: &ID2D1Factory1, pts: &[(f32, f32)], closed: bool) -> R<Path> {
    let h = pts.iter().fold(Hash::new(1).u(closed as u64), |h, (x, y)| h.f(*x).f(*y)).done();
    Path::kept(f, h, around(pts), || unsafe {
        let g = f.CreatePathGeometry()?;
        let s = g.Open()?;
        if let Some(&(x, y)) = pts.first() {
            s.BeginFigure(v2(x, y), if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
            for &(x, y) in &pts[1..] {
                s.AddLine(v2(x, y));
            }
            s.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        }
        s.Close()?;
        g.cast()
    })
}

/// `lines` one under the other as one shape, each as wide as it is: a corner that sticks out is round.
pub fn stepped(f: &ID2D1Factory1, lines: &[Rect], rad: f32) -> R<Path> {
    // (Down the right side, up the left one.)
    let side = |r: &Rect, right: bool| if right { r.right() } else { r.x };
    let mut pts: Vec<(f32, f32)> = lines.iter().flat_map(|r| [(side(r, true), r.y), (side(r, true), r.bottom())]).collect();
    pts.extend(lines.iter().rev().flat_map(|r| [(side(r, false), r.bottom()), (side(r, false), r.y)]));
    pts.dedup_by(|a, b| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01);
    let key = pts.iter().fold(Hash::new(23).f(rad), |h, (x, y)| h.f(*x).f(*y)).done();
    let n = pts.len();
    let mut steps = vec![];
    for i in 0..n {
        let (a, p, b) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let ((ux, uy), (vx, vy)) = ((p.0 - a.0, p.1 - a.1), (b.0 - p.0, b.1 - p.1));
        let (la, lb) = (ux.hypot(uy), vx.hypot(vy));
        // (Clockwise: a turn to the right sticks out.)
        let r = if ux * vy - uy * vx > 0.0 { rad.min(la / 2.0).min(lb / 2.0) } else { 0.0 };
        let (from, to) = ((p.0 - ux / la * r, p.1 - uy / la * r), (p.0 + vx / lb * r, p.1 + vy / lb * r));
        steps.push(if i == 0 { Step::Move(from.0, from.1) } else { Step::Line(from.0, from.1) });
        if r > 0.0 {
            steps.push(Step::Arc { r: (r, r), turn: 0.0, large: false, clockwise: true, to });
        }
    }
    steps.push(Step::Close);
    steps_path(f, key, around(&pts), &steps, false)
}

/// One step of an SVG path, in absolute coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Move(f32, f32),
    Line(f32, f32),
    /// The control point, then the end.
    Quad([f32; 4]),
    /// The two control points, then the end.
    Cubic([f32; 6]),
    /// Radii, how far the ellipse is turned (degrees), the larger of the two arcs, clockwise, the end.
    Arc { r: (f32, f32), turn: f32, large: bool, clockwise: bool, to: (f32, f32) },
    Close,
}

/// The steps of SVG path data (`M L H V C S Q T A Z`, the small letters relative to where the
/// pen is). None: not path data.
pub fn svg_steps(d: &str) -> Option<Vec<Step>> {
    let b = d.as_bytes();
    let mut i = 0;
    let skip = |i: &mut usize| {
        while *i < b.len() && matches!(b[*i], b' ' | b',' | b'\t' | b'\n' | b'\r') {
            *i += 1;
        }
    };
    // A number ends where one more could not continue it: "2.6471.079-.2307" is three.
    let num = |i: &mut usize| -> Option<f32> {
        skip(i);
        let from = *i;
        if *i < b.len() && matches!(b[*i], b'+' | b'-') {
            *i += 1;
        }
        let digits = |i: &mut usize| {
            let at = *i;
            while *i < b.len() && b[*i].is_ascii_digit() {
                *i += 1;
            }
            *i > at
        };
        let whole = digits(i);
        let part = *i < b.len() && b[*i] == b'.' && {
            *i += 1;
            digits(i)
        };
        if !whole && !part {
            return None;
        }
        if *i < b.len() && matches!(b[*i], b'e' | b'E') {
            *i += 1;
            if *i < b.len() && matches!(b[*i], b'+' | b'-') {
                *i += 1;
            }
            if !digits(i) {
                return None;
            }
        }
        d[from..*i].parse::<f32>().ok().filter(|v| v.is_finite())
    };
    // (An arc's flags are a letter each: "012.28" is 0, 1, 2.28.)
    let flag = |i: &mut usize| -> Option<bool> {
        skip(i);
        let f = matches!(b.get(*i)?, b'0' | b'1').then(|| b[*i] == b'1')?;
        *i += 1;
        Some(f)
    };
    let mut out = Vec::new();
    let (mut pen, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    // The last control point of a cubic (for S) and of a quadratic (for T).
    let (mut last_c, mut last_q): (Option<(f32, f32)>, Option<(f32, f32)>) = (None, None);
    let mut cmd = 0u8;
    loop {
        skip(&mut i);
        if i >= b.len() {
            break;
        }
        if b[i].is_ascii_alphabetic() {
            cmd = b[i];
            i += 1;
            if cmd.eq_ignore_ascii_case(&b'z') {
                out.push(Step::Close);
                pen = start;
                (last_c, last_q) = (None, None);
                continue;
            }
        } else if cmd == 0 || cmd.eq_ignore_ascii_case(&b'z') {
            return None;
        }
        let o = if cmd.is_ascii_lowercase() { pen } else { (0.0, 0.0) };
        let pt = |i: &mut usize| -> Option<(f32, f32)> { Some((num(i)? + o.0, num(i)? + o.1)) };
        let (c, q) = match cmd.to_ascii_uppercase() {
            b'M' => {
                pen = pt(&mut i)?;
                start = pen;
                out.push(Step::Move(pen.0, pen.1));
                // (More pairs after it are lines.)
                cmd = if cmd == b'm' { b'l' } else { b'L' };
                (None, None)
            }
            b'L' => {
                pen = pt(&mut i)?;
                out.push(Step::Line(pen.0, pen.1));
                (None, None)
            }
            b'H' => {
                pen.0 = num(&mut i)? + o.0;
                out.push(Step::Line(pen.0, pen.1));
                (None, None)
            }
            b'V' => {
                pen.1 = num(&mut i)? + o.1;
                out.push(Step::Line(pen.0, pen.1));
                (None, None)
            }
            b'C' | b'S' => {
                let c1 = if cmd.eq_ignore_ascii_case(&b'c') { pt(&mut i)? } else { last_c.map_or(pen, |(x, y)| (2.0 * pen.0 - x, 2.0 * pen.1 - y)) };
                let (c2, to) = (pt(&mut i)?, pt(&mut i)?);
                out.push(Step::Cubic([c1.0, c1.1, c2.0, c2.1, to.0, to.1]));
                pen = to;
                (Some(c2), None)
            }
            b'Q' | b'T' => {
                let c1 = if cmd.eq_ignore_ascii_case(&b'q') { pt(&mut i)? } else { last_q.map_or(pen, |(x, y)| (2.0 * pen.0 - x, 2.0 * pen.1 - y)) };
                let to = pt(&mut i)?;
                out.push(Step::Quad([c1.0, c1.1, to.0, to.1]));
                pen = to;
                (None, Some(c1))
            }
            b'A' => {
                let (rx, ry, turn) = (num(&mut i)?, num(&mut i)?, num(&mut i)?);
                let (large, clockwise) = (flag(&mut i)?, flag(&mut i)?);
                let to = pt(&mut i)?;
                out.push(Step::Arc { r: (rx.abs(), ry.abs()), turn, large, clockwise, to });
                pen = to;
                (None, None)
            }
            _ => return None,
        };
        (last_c, last_q) = (c, q);
    }
    Some(out)
}

/// SVG path data `d` (a constant: kept by its address) as a path in its `view`-square, filled by
/// SVG's rule (nonzero: a hole is a contour turning the other way).
pub fn svg_path(f: &ID2D1Factory1, d: &'static str, view: f32) -> R<Path> {
    let h = Hash::new(6).u(d.as_ptr() as u64).u(d.len() as u64).done();
    Path::kept(f, h, RectF { left: 0.0, top: 0.0, right: view, bottom: view }, || unsafe {
        let g = f.CreatePathGeometry()?;
        let s = g.Open()?;
        s.SetFillMode(D2D1_FILL_MODE_WINDING);
        let (mut open, mut start) = (false, v2(0.0, 0.0));
        for step in svg_steps(d).unwrap_or_default() {
            // (A line or curve right after a close starts where that contour started.)
            if !open && !matches!(step, Step::Move(..) | Step::Close) {
                s.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
                open = true;
            }
            match step {
                Step::Move(x, y) => {
                    if open {
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    start = v2(x, y);
                    s.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                }
                Step::Line(x, y) => s.AddLine(v2(x, y)),
                Step::Quad([x1, y1, x, y]) => s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: v2(x1, y1), point2: v2(x, y) }),
                Step::Cubic([x1, y1, x2, y2, x, y]) => s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v2(x1, y1), point2: v2(x2, y2), point3: v2(x, y) }),
                Step::Arc { r, turn, large, clockwise, to } => s.AddArc(&D2D1_ARC_SEGMENT {
                    point: v2(to.0, to.1),
                    size: D2D_SIZE_F { width: r.0, height: r.1 },
                    rotationAngle: turn,
                    sweepDirection: if clockwise { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                    arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                }),
                Step::Close => {
                    if open {
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                }
            }
        }
        if open {
            s.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        s.Close()?;
        g.cast()
    })
}

/// SVG path data `d` (in a `view`-square) filled with `p`: its point `from` at `to`, `k` times as large.
#[allow(clippy::too_many_arguments)]
pub fn svg_fill(dc: &Dc, f: &ID2D1Factory1, d: &'static str, view: f32, from: (f32, f32), to: (f32, f32), k: f32, p: &Paint) -> R<()> {
    let g = svg_path(f, d, view)?;
    dc.moved(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: to.0 - from.0 * k, M32: to.1 - from.1 * k }, || fill(dc, &g, p))
}

fn round_rect(f: &ID2D1Factory1, rc: Rect, rad: f32) -> R<ID2D1Geometry> {
    unsafe { f.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: rf(rc), radiusX: rad, radiusY: rad })?.cast() }
}

pub fn fill(dc: &Dc, g: &Path, p: &Paint) -> R<()> {
    dc.fill(Shape::Path(g.clone()), p.clone())
}

pub fn fill_c(dc: &Dc, g: &Path, c: Color) -> R<()> {
    dc.fill(Shape::Path(g.clone()), c)
}

pub fn stroke_c(dc: &Dc, g: &Path, c: Color, w: f32, style: &ID2D1StrokeStyle) -> R<()> {
    dc.stroke(Shape::Path(g.clone()), c, w, Some(style))
}

/// A straight line with round ends.
#[allow(clippy::too_many_arguments)]
pub fn seg(dc: &Dc, x0: f32, y0: f32, x1: f32, y1: f32, c: Color, w: f32, style: &ID2D1StrokeStyle) -> R<()> {
    dc.stroke(Shape::Line(x0, y0, x1, y1), c, w, Some(style))
}

pub fn fill_round_b(dc: &Dc, rc: Rect, rad: f32, p: &Paint) -> R<()> {
    dc.fill(Shape::Round(rf(rc), rad), p.clone())
}

pub fn fill_circle_b(dc: &Dc, cx: f32, cy: f32, rad: f32, p: &Paint) -> R<()> {
    dc.fill(Shape::Circle(cx, cy, rad), p.clone())
}

/// The same picture without its colors. (The clear look of the style Glass has none.)
pub fn grayed(img: &deskboxes_core::snapshot::IconImage) -> deskboxes_core::snapshot::IconImage {
    let mut img = img.clone();
    img.bgra.chunks_exact_mut(4).for_each(|p| {
        let l = (u32::from(p[0]) * 29 + u32::from(p[1]) * 150 + u32::from(p[2]) * 77) / 256;
        // (Never more than its opacity: they are multiplied by that.)
        let l = l.min(u32::from(p[3])) as u8;
        p[..3].fill(l);
    });
    img
}

/// What `f` draws, kept inside the rounded rect `rc` (corners `rad`).
pub fn round_clipped(dc: &Dc, f: &ID2D1Factory1, rc: Rect, rad: f32, draw: impl FnOnce() -> R<()>) -> R<()> {
    let g = Path::kept(f, Hash::new(4).rect(rf(rc)).f(rad).done(), rf(rc), || round_rect(f, rc, rad))?;
    masked(dc, &g, rc, draw)
}

/// What `draw` draws, cut off at `rc`'s edges.
pub fn cut_off(dc: &Dc, rc: Rect, draw: impl FnOnce() -> R<()>) -> R<()> {
    deskboxes_render::push_clip(dc, rf(rc));
    let res = draw();
    deskboxes_render::pop_clip(dc);
    res
}

/// How far lyrics fade out where more of them is. (Only lyrics: a list is cut off straight, as Windows'.)
pub const FADE: f32 = 22.0;

/// What `draw` draws, kept inside `rc` and faded out over `fade` at its top (when `top`) and
/// its bottom (when `bottom`): more is there, scrolled out of view.
pub fn faded(dc: &Dc, rc: Rect, fade: f32, top: bool, bottom: bool, draw: impl FnOnce() -> R<()>) -> R<()> {
    faded_by(dc, rc, if top { fade } else { 0.0 }, if bottom { fade } else { 0.0 }, draw)
}

/// `faded`, with a length of its own at each end (0: a plain edge).
pub fn faded_by(dc: &Dc, rc: Rect, top: f32, bottom: f32, draw: impl FnOnce() -> R<()>) -> R<()> {
    if top <= 0.0 && bottom <= 0.0 {
        return cut_off(dc, rc, draw);
    }
    let k = |fade: f32| (fade / rc.h.max(1.0)).clamp(0.0, 0.5);
    let on = rgba(0, 0, 0, 1.0);
    let edge = |fade: f32| if fade > 0.0 { rgba(0, 0, 0, 0.0) } else { on };
    let stops = [(0.0, edge(top)), (k(top), on), (1.0 - k(bottom), on), (1.0, edge(bottom))];
    dc.push_layer(Layer { bounds: rf(rc), opacity: 1.0, mask: None, fade: Some(Paint::linear(0.0, rc.y, 0.0, rc.bottom(), &stops)) })?;
    let res = draw();
    dc.pop_layer();
    res
}

/// A rounded rect (`rad`) with its bottom-right corner folded back `ear` along a diagonal: what
/// a sticky note's paper covers.
pub fn dog_eared(f: &ID2D1Factory1, rc: Rect, rad: f32, ear: f32) -> R<Path> {
    Path::kept(f, Hash::new(5).rect(rf(rc)).f(rad).f(ear).done(), rf(rc), || unsafe {
        let round = round_rect(f, rc, rad)?;
        let (r, b) = (rc.right(), rc.bottom());
        let cut = polyline(f, &[(r - ear, b + 1.0), (r + 1.0, b + 1.0), (r + 1.0, b - ear)], true)?;
        let out = f.CreatePathGeometry()?;
        let sink = out.Open()?;
        round.CombineWithGeometry(&cut.g, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink)?;
        sink.Close()?;
        out.cast()
    })
}

/// A tab as WinUI's TabView draws one: round at its top, and at its bottom either round as well
/// (`foot` 0) or running out to both sides into the page it stands on, `foot` wide.
pub fn tab_shape(f: &ID2D1Factory1, rc: Rect, top: f32, bottom: f32, foot: f32) -> R<Path> {
    let (l, t, r, b) = (rc.x, rc.y, rc.right(), rc.bottom());
    let top = top.min(rc.w / 2.0).min(rc.h / 2.0);
    let arc = |r: f32, clockwise: bool, x: f32, y: f32| Step::Arc { r: (r, r), turn: 0.0, large: false, clockwise, to: (x, y) };
    let mut s = vec![Step::Move(l - foot, b)];
    if foot > 0.05 {
        s.push(arc(foot, false, l, b - foot));
    } else {
        s = vec![Step::Move(l + bottom, b), arc(bottom.max(0.01), true, l, b - bottom)];
    }
    s.extend([Step::Line(l, t + top), arc(top.max(0.01), true, l + top, t), Step::Line(r - top, t), arc(top.max(0.01), true, r, t + top)]);
    if foot > 0.05 {
        s.extend([Step::Line(r, b - foot), arc(foot, false, r + foot, b)]);
    } else {
        s.extend([Step::Line(r, b - bottom), arc(bottom.max(0.01), true, r - bottom, b)]);
    }
    s.push(Step::Close);
    let key = Hash::new(8).rect(rf(rc)).f(top).f(bottom).f(foot).done();
    steps_path(f, key, rf(Rect::new(l - foot, t, rc.w + 2.0 * foot, rc.h)), &s, false)
}

/// A tab beside the open one (`open`: its shape): that and its line are on top, so this ends there.
/// (Both are see-through: where they lay on each other, a lighter corner showed.)
pub fn tab_beside(f: &ID2D1Factory1, rc: Rect, top: f32, bottom: f32, open: Option<(Rect, f32, f32, f32)>) -> R<Path> {
    let Some((o, otop, obottom, foot)) = open.filter(|(o, _, _, foot)| (o.x - foot - 1.0) < rc.right() && (o.right() + foot + 1.0) > rc.x) else {
        return tab_shape(f, rc, top, bottom, 0.0);
    };
    Path::kept(f, Hash::new(11).rect(rf(rc)).f(top).f(bottom).rect(rf(o)).f(otop).f(obottom).f(foot).done(), rf(rc), || unsafe {
        let whole = tab_shape(f, rc, top, bottom, 0.0)?;
        let over = Rect::new(o.x - 1.0, o.y - 1.0, o.w + 2.0, o.h + 1.0);
        let cut = tab_shape(f, over, otop + 1.0, obottom, foot)?;
        let out = f.CreatePathGeometry()?;
        let sink = out.Open()?;
        whole.g.CombineWithGeometry(&cut.g, D2D1_COMBINE_MODE_EXCLUDE, None, 0.05, &sink)?;
        sink.Close()?;
        out.cast()
    })
}

/// `rc` with round corners, and a tab-shaped hole in it (a title bar darker than its open tab).
pub fn with_hole(f: &ID2D1Factory1, rc: Rect, rad: f32, hole: Option<(Rect, f32, f32, f32)>) -> R<Path> {
    let (tab, top, bottom, foot) = hole.unwrap_or((Rect::new(rc.x, rc.y, 0.0, 0.0), 0.0, 0.0, 0.0));
    Path::kept(f, Hash::new(10).rect(rf(rc)).f(rad).rect(rf(tab)).f(top).f(bottom).f(foot).done(), rf(rc), || unsafe {
        let round = round_rect(f, rc, rad)?;
        if hole.is_none() {
            return Ok(round);
        }
        let cut = tab_shape(f, tab, top, bottom, foot)?;
        let out = f.CreatePathGeometry()?;
        let sink = out.Open()?;
        round.CombineWithGeometry(&cut.g, D2D1_COMBINE_MODE_EXCLUDE, None, 0.1, &sink)?;
        sink.Close()?;
        out.cast()
    })
}

fn steps_path(f: &ID2D1Factory1, key: u64, bounds: RectF, steps: &[Step], line: bool) -> R<Path> {
    Path::kept(f, key, bounds, || unsafe {
        let g = f.CreatePathGeometry()?;
        let s = g.Open()?;
        let begin = if line { D2D1_FIGURE_BEGIN_HOLLOW } else { D2D1_FIGURE_BEGIN_FILLED };
        for step in steps {
            match *step {
                Step::Move(x, y) => s.BeginFigure(v2(x, y), begin),
                Step::Line(x, y) => s.AddLine(v2(x, y)),
                Step::Arc { r, turn, large, clockwise, to } => s.AddArc(&D2D1_ARC_SEGMENT {
                    point: v2(to.0, to.1),
                    size: D2D_SIZE_F { width: r.0, height: r.1 },
                    rotationAngle: turn,
                    sweepDirection: if clockwise { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                    arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                }),
                Step::Close => s.EndFigure(D2D1_FIGURE_END_CLOSED),
                Step::Quad(_) | Step::Cubic(_) => {}
            }
        }
        if line {
            s.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        s.Close()?;
        g.cast()
    })
}

/// The parts of a cloud 1 wide with its foot at 0, left of the middle negative: (x, y, radius) of its three bulges.
const CLOUD: [(f32, f32, f32); 3] = [(-0.3125, -0.1875, 0.1875), (-0.045, -0.366, 0.307), (0.255, -0.2455, 0.2455)];

/// The path of `parts` put together (`out` false: taken away) one after another.
unsafe fn combined(f: &ID2D1Factory1, parts: &[(ID2D1Geometry, bool)]) -> R<ID2D1Geometry> {
    let mut all: Option<ID2D1Geometry> = None;
    for (g, add) in parts {
        let Some(a) = all.take() else {
            all = Some(g.clone());
            continue;
        };
        let out = f.CreatePathGeometry()?;
        let sink = out.Open()?;
        a.CombineWithGeometry(g, if *add { D2D1_COMBINE_MODE_UNION } else { D2D1_COMBINE_MODE_EXCLUDE }, None, 0.01, &sink)?;
        sink.Close()?;
        all = Some(out.cast()?);
    }
    all.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))
}

unsafe fn disc_path(f: &ID2D1Factory1, x: f32, y: f32, r: f32) -> R<ID2D1Geometry> {
    f.CreateEllipseGeometry(&D2D1_ELLIPSE { point: v2(x, y), radiusX: r, radiusY: r })?.cast()
}

/// A cloud `k` wide around `x` with its foot at `y`, `more` larger on all sides.
unsafe fn cloud_parts(f: &ID2D1Factory1, x: f32, y: f32, k: f32, more: f32, add: bool) -> R<Vec<(ID2D1Geometry, bool)>> {
    let mut all = vec![];
    for (cx, cy, r) in CLOUD {
        all.push((disc_path(f, x + cx * k, y + cy * k, r * k + more)?, add));
    }
    // (Between the outer two, down to the foot.)
    let (l, r) = (CLOUD[0], CLOUD[2]);
    let between = f.CreateRectangleGeometry(&RectF { left: x + l.0 * k, top: y - 0.25 * k, right: x + r.0 * k, bottom: y + more })?;
    all.push((between.cast()?, add));
    Ok(all)
}

/// A cloud `k` wide around `x` with its foot at `y`.
pub fn cloud(f: &ID2D1Factory1, x: f32, y: f32, k: f32) -> R<Path> {
    let bounds = RectF { left: x - k * 0.5, top: y - k * 0.68, right: x + k * 0.51, bottom: y };
    Path::kept(f, Hash::new(21).f(x).f(y).f(k).done(), bounds, || unsafe { combined(f, &cloud_parts(f, x, y, k, 0.0, true)?) })
}

/// All around the same cloud, `room` far, with a gap at it.
pub fn around_cloud(f: &ID2D1Factory1, x: f32, y: f32, k: f32, room: f32) -> R<Path> {
    let all = RectF { left: x - k * 0.5 - room, top: y - k - room, right: x + k * 0.5 + room, bottom: y + room };
    Path::kept(f, Hash::new(24).f(x).f(y).f(k).f(room).done(), all, || unsafe {
        let mut parts: Vec<(ID2D1Geometry, bool)> = vec![(f.CreateRectangleGeometry(&all)?.cast()?, true)];
        parts.extend(cloud_parts(f, x, y, k, 0.05 * k, false)?);
        combined(f, &parts)
    })
}

/// A crescent moon `d` across around (`x`, `y`), open to the upper right, its tips a little round. `behind`: the cloud
/// (`cloud`'s x, y, k) it is behind, with a gap around that.
pub fn moon(f: &ID2D1Factory1, x: f32, y: f32, d: f32, behind: Option<(f32, f32, f32)>) -> R<Path> {
    let h = behind.map_or(Hash::new(22), |(a, b, c)| Hash::new(23).f(a).f(b).f(c)).f(x).f(y).f(d).done();
    let bounds = RectF { left: x - d * 0.5, top: y - d * 0.5, right: x + d * 0.52, bottom: y + d * 0.5 };
    Path::kept(f, h, bounds, || unsafe {
        let tip = 0.036 * d;
        let (cx, cy, cut) = (x + 0.282 * d, y - 0.288 * d, 0.364 * d);
        let thin = combined(f, &[(disc_path(f, x, y, 0.5 * d - tip)?, true), (disc_path(f, cx, cy, cut + tip)?, false)])?;
        // (Round tips: thinner by them, then with a round line around it.)
        let line = f.CreatePathGeometry()?;
        let sink = line.Open()?;
        let round = D2D1_STROKE_STYLE_PROPERTIES1 { lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 1.0, ..Default::default() };
        let style: ID2D1StrokeStyle = f.CreateStrokeStyle(&round, None)?.cast()?;
        thin.Widen(2.0 * tip, &style, None, 0.01, &sink)?;
        sink.Close()?;
        let mut parts = vec![(thin, true), (line.cast()?, true)];
        if let Some((a, b, k)) = behind {
            parts.extend(cloud_parts(f, a, b, k, 0.05 * k, false)?);
        }
        combined(f, &parts)
    })
}

/// What `draw` draws, kept inside path `g` (in `bounds`).
pub fn masked(dc: &Dc, g: &Path, bounds: Rect, draw: impl FnOnce() -> R<()>) -> R<()> {
    dc.push_layer(Layer { bounds: rf(bounds), opacity: 1.0, mask: Some(g.clone()), fade: None })?;
    let res = draw();
    dc.pop_layer();
    res
}

/// What `f` draws, scaled by (`sx`, `sy`) about (`cx`, `cy`).
pub fn scaled(dc: &Dc, cx: f32, cy: f32, sx: f32, sy: f32, f: impl FnOnce() -> R<()>) -> R<()> {
    dc.moved(&Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: cx - sx * cx, M32: cy - sy * cy }, f)
}

/// A number 0…1 that stays the same for `i` (and `salt`): where a raindrop starts, how fast.
pub fn hash01(i: u32, salt: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x & 0xFF_FFFF) as f32 / 16_777_216.0
}

/// A soft shadow under a card (`k` 0…1: how strong).
/// The shadow of a flyout, `size` wide: in steps too small to be seen one by one.
pub fn soft_shadow(dc: &Dc, at: Rect, rad: f32, size: usize, a: f32) -> R<()> {
    for i in 1..=size {
        let (spread, k) = (i as f32, 1.0 - i as f32 / (size + 1) as f32);
        r::fill_round(dc, rf(at.offset(0.0, spread * 0.4).inflate(spread)), rad + spread, rgba(0, 0, 0, 0.36 / size as f32 * k * a))?;
    }
    Ok(())
}

/// WinUI's ProgressRing at `part` of its way, around (`cx`, `cy`).
pub fn ring(dc: &Dc, f: &ID2D1Factory1, (cx, cy): (f32, f32), rad: f32, part: f32, c: Color, style: &ID2D1StrokeStyle) -> R<()> {
    let n = (part.clamp(0.0, 1.0) * 48.0).ceil() as usize;
    if n < 1 {
        return Ok(());
    }
    let pts: Vec<(f32, f32)> = (0..=n).map(|i| part * std::f32::consts::TAU * i as f32 / n as f32).map(|t| (cx + rad * t.sin(), cy - rad * t.cos())).collect();
    stroke_c(dc, &polyline(f, &pts, false)?, c, 3.0, style)
}

pub fn card_shadow(dc: &Dc, rc: Rect, rad: f32, k: f32) -> R<()> {
    if k <= 0.01 {
        return Ok(());
    }
    for i in 1..=7 {
        let g = i as f32 * 2.2;
        r::fill_round(dc, rf(rc.inflate(g).offset(0.0, 2.0 + i as f32 * 1.2)), rad + g, rgba(0, 0, 0, 0.035 * k))?;
    }
    Ok(())
}

// ------------------------------------------------------------------ the surface

/// How strong the wash under a pane's own color is, at its `opacity`: the same in every pane, so
/// each lets as much through as its Transparency says.
pub fn under(opacity: f32) -> f32 {
    0.1 + 0.2 * opacity.clamp(0.0, 1.0)
}

impl App {
    /// A widget's glass, as a box's Mica is made: the blurred wallpaper under it, a luminosity
    /// layer that evens out bright and dark spots, the tint, a hairline edge. `rad` = half the
    /// width: a disc.
    pub(super) fn glass(&self, dc: &Dc, rc: Rect, rad: f32, look: &Look) -> R<()> {
        self.glass_backdrop(dc, rc, rad, look)?;
        if look.ground != Ground::Glass {
            return self.glass_outline(dc, rc, rad, look);
        }
        if self.settings.widget_accent_glass {
            // Light catches the upper corner. Keep opacity constant across the pane so the
            // wallpaper and the user's blur setting still do the work underneath.
            let tint = |amount| Color { a: look.opacity.clamp(0.0, 1.0), ..mix(look.tint, look.accent, amount) };
            let wash = Paint::radial(rc.x + rc.w * 0.1, rc.y, rc.w.max(rc.h) * 0.94, 0.0, 0.0, &[
                (0.0, tint(if look.light { 0.10 } else { 0.15 })),
                (1.0, tint(0.0)),
            ]);
            fill_round_b(dc, rc, rad, &wash)?;
        } else {
            r::fill_round(dc, rf(rc), rad, Color { a: look.opacity.clamp(0.0, 1.0), ..look.tint })?;
        }
        self.glass_outline(dc, rc, rad, look)
    }

    /// What is under a widget's tint (`Look::fill`): all of it where that is a material or a card.
    pub(super) fn glass_backdrop(&self, dc: &Dc, rc: Rect, rad: f32, look: &Look) -> R<()> {
        match look.ground {
            Ground::Made(m) => return self.material(dc, rc, rad, m),
            Ground::Card => return r::fill_round(dc, rf(rc), rad, super::card(look.light).0),
            Ground::Glass => {}
        }
        if let Some(panel) = look.panel {
            return r::fill_round(dc, rf(rc), rad, Color { a: under(look.opacity), ..panel });
        }
        self.frost(dc, rc, rad, look.blur.round() as i32)?;
        let op = under(look.opacity);
        let lumc = if look.light { rgba(255, 255, 255, op) } else { rgba(0, 0, 0, op) };
        r::fill_round(dc, rf(rc), rad, lumc)
    }

    /// Draw `f` (in the widget's own coordinates, its top-left at 0,0) over a soft dark shadow of
    /// itself, as Windows draws text on the lock screen: readable on any wallpaper. What `f`
    /// draws is recorded once per `sig` and kept.
    pub(super) fn shadowed(&self, dc: &Dc, id: (usize, u32), at: (f32, f32), sig: &str, f: impl FnOnce(&Dc) -> R<()>) -> R<()> {
        let kept = self.wid.shadows.borrow().get(&id).filter(|(s, _)| s == sig).map(|(_, c)| c.clone());
        let cl = match kept {
            Some(c) => c,
            None => {
                let cl = self.gpu.recorded(f)?;
                self.wid.shadows.borrow_mut().insert(id, (sig.to_string(), cl.clone()));
                cl
            }
        };
        r::translated(dc, at.0, at.1, || dc.shadowed(&cl))
    }

    pub(super) fn glass_outline(&self, dc: &Dc, rc: Rect, rad: f32, look: &Look) -> R<()> {
        let light = look.light;
        let line = match look.ground {
            // (WinUI's `SurfaceStrokeColorDefault`, around its windows and flyouts.)
            // (Around a card in the sidebar too: the line of WinUI's cards is black, and not there on a dark one.)
            // (Glass has an edge.)
            Ground::Made(m) if m.kind == r::Kind::Liquid => return Ok(()),
            Ground::Made(_) | Ground::Card => Some(rgba(0x75, 0x75, 0x75, 0.4)),
            Ground::Glass => None,
        };
        if let Some(c) = line {
            return r::stroke_round(dc, rf(rc.inflate(-0.5)), (rad - 0.5).max(0.0), c, 1.0);
        }
        if !self.settings.widget_accent_glass {
            let edge = if light { rgba(0, 0, 0, 0.10) } else { rgba(255, 255, 255, 0.12) };
            return r::stroke_round(dc, rf(rc.inflate(-0.5)), (rad - 0.5).max(0.0), edge, 1.0);
        }
        let (top, bottom) = if light {
            (rgba(0, 0, 0, 0.06), rgba(0, 0, 0, 0.16))
        } else {
            (rgba(255, 255, 255, 0.22), rgba(255, 255, 255, 0.075))
        };
        let rim = Paint::linear(rc.x, rc.y, rc.x, rc.bottom(), &[(0.0, top), (1.0, bottom)]);
        dc.stroke(Shape::Round(rf(rc.inflate(-0.5)), (rad - 0.5).max(0.0)), rim, 1.0, None)
    }
}
