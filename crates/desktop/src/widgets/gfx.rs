//! Drawing for widgets: text placed by its baseline, smooth shapes and gradients made from
//! Direct2D geometry, the glass a widget can sit on (made as a box's), and the soft shadow that
//! keeps a widget without a background readable on any wallpaper.

use super::Look;
use crate::app::App;
use deskboxes_core::Rect;
use deskboxes_render::{self as r, rgba, Color, Dc, RectF, TextLayout};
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

impl App {
    /// `s` on one line in `face` at `size` DIPs and `weight` (400 regular, 600 semibold …),
    /// cut with an ellipsis past `max_w`.
    pub(super) fn line(&self, s: &str, face: Face, size: f32, weight: i32, max_w: f32) -> Option<Line> {
        let mut c = self.wid.text.borrow_mut();
        let fam = if face == Face::Icons || c.font.is_empty() { face.family().to_string() } else { c.font.clone() };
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
            let ink = (-o.left, -o.top, max_w.max(1.0) + o.right, size * 3.0 + o.bottom);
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
        if face == Face::Icons || c.font.is_empty() { face.family().to_string() } else { c.font.clone() }
    }

    /// The font the next text is laid out in (a widget's own; "" for Windows').
    pub(super) fn set_font(&self, font: &str) {
        let mut c = self.wid.text.borrow_mut();
        if c.font != font {
            c.font = font.to_string();
        }
    }

    /// Draw `s` with its baseline at `y`: its left edge at `x` (`align` 0), its middle (0.5) or
    /// its right edge (1). Returns its width.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn text(&self, dc: &Dc, s: &str, face: Face, size: f32, weight: i32, x: f32, y: f32, align: f32, max_w: f32, c: Color) -> R<f32> {
        if s.is_empty() || c.a <= 0.0 {
            return Ok(0.0);
        }
        let Some(l) = self.line(s, face, size, weight, max_w) else { return Ok(0.0) };
        r::draw_text(dc, &l.l, x - l.w * align, y - l.base, c)?;
        Ok(l.w)
    }

    pub(super) fn text_width(&self, s: &str, face: Face, size: f32, weight: i32) -> f32 {
        self.line(s, face, size, weight, 10_000.0).map(|l| l.w).unwrap_or(0.0)
    }

    /// A glyph of the icon font, its ink centred on (`cx`, `cy`) (an icon's drawing is not
    /// always in the middle of its em square: a chevron leans to its point).
    pub(super) fn glyph(&self, dc: &Dc, g: &str, size: f32, cx: f32, cy: f32, c: Color) -> R<()> {
        let Some(l) = self.line(g, Face::Icons, size, 400, size * 4.0) else { return Ok(()) };
        let (x0, y0, x1, y1) = l.ink;
        r::draw_text(dc, &l.l, cx - (x0 + x1) / 2.0, cy - (y0 + y1) / 2.0, c)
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

/// A path through `pts` (closed: a polygon).
pub fn polyline(f: &ID2D1Factory1, pts: &[(f32, f32)], closed: bool) -> R<ID2D1PathGeometry1> {
    unsafe {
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
        Ok(g)
    }
}

/// The union of circles (cx, cy, r) and rounded rects: a cloud. Drawn once, so its pieces
/// don't darken where they overlap.
pub fn blob(f: &ID2D1Factory1, circles: &[(f32, f32, f32)], rects: &[(Rect, f32)]) -> R<ID2D1GeometryGroup> {
    unsafe {
        let mut gs: Vec<Option<ID2D1Geometry>> = vec![];
        for &(x, y, rad) in circles {
            gs.push(Some(f.CreateEllipseGeometry(&D2D1_ELLIPSE { point: v2(x, y), radiusX: rad, radiusY: rad })?.cast()?));
        }
        for (rc, rad) in rects {
            gs.push(Some(f.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: rf(*rc), radiusX: *rad, radiusY: *rad })?.cast()?));
        }
        f.CreateGeometryGroup(D2D1_FILL_MODE_WINDING, &gs)
    }
}

/// A crescent moon: a disc less a disc moved by `off` (× radius).
pub fn crescent(f: &ID2D1Factory1, cx: f32, cy: f32, rad: f32, off: (f32, f32)) -> R<ID2D1PathGeometry1> {
    unsafe {
        let a = f.CreateEllipseGeometry(&D2D1_ELLIPSE { point: v2(cx, cy), radiusX: rad, radiusY: rad })?;
        let b = f.CreateEllipseGeometry(&D2D1_ELLIPSE { point: v2(cx + off.0 * rad, cy + off.1 * rad), radiusX: rad * 0.86, radiusY: rad * 0.86 })?;
        let g = f.CreatePathGeometry()?;
        let s = g.Open()?;
        a.CombineWithGeometry(&b, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &s)?;
        s.Close()?;
        Ok(g)
    }
}

pub fn fill(dc: &Dc, g: &ID2D1Geometry, b: &ID2D1Brush) {
    unsafe { dc.FillGeometry(g, b, None) }
}

pub fn fill_c(dc: &Dc, g: &ID2D1Geometry, c: Color) -> R<()> {
    let b = r::brush(dc, c)?;
    fill(dc, g, &b.cast()?);
    Ok(())
}

pub fn stroke_c(dc: &Dc, g: &ID2D1Geometry, c: Color, w: f32, style: &ID2D1StrokeStyle) -> R<()> {
    let b = r::brush(dc, c)?;
    unsafe { dc.DrawGeometry(g, &b, w, style) };
    Ok(())
}

/// A straight line with round ends.
#[allow(clippy::too_many_arguments)]
pub fn seg(dc: &Dc, x0: f32, y0: f32, x1: f32, y1: f32, c: Color, w: f32, style: &ID2D1StrokeStyle) -> R<()> {
    let b = r::brush(dc, c)?;
    unsafe { dc.DrawLine(v2(x0, y0), v2(x1, y1), &b, w, style) };
    Ok(())
}

/// A gradient from (x0, y0) to (x1, y1) through `stops` (position, color).
pub fn linear(dc: &Dc, x0: f32, y0: f32, x1: f32, y1: f32, stops: &[(f32, Color)]) -> R<ID2D1Brush> {
    unsafe {
        let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
        let coll = ID2D1RenderTarget::CreateGradientStopCollection(dc, &st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(x0, y0), endPoint: v2(x1, y1) };
        dc.CreateLinearGradientBrush(&props, None, &coll)?.cast()
    }
}

/// A round gradient: `stops` from the middle (cx, cy) out to `rad`, its light offset by (ox, oy).
#[allow(clippy::too_many_arguments)]
pub fn radial(dc: &Dc, cx: f32, cy: f32, rad: f32, ox: f32, oy: f32, stops: &[(f32, Color)]) -> R<ID2D1Brush> {
    unsafe {
        let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
        let coll = ID2D1RenderTarget::CreateGradientStopCollection(dc, &st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: v2(cx, cy), gradientOriginOffset: v2(ox, oy), radiusX: rad, radiusY: rad };
        dc.CreateRadialGradientBrush(&props, None, &coll)?.cast()
    }
}

pub fn fill_round_b(dc: &Dc, rc: Rect, rad: f32, b: &ID2D1Brush) {
    unsafe { dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(rc), radiusX: rad, radiusY: rad }, b) }
}

pub fn fill_circle_b(dc: &Dc, cx: f32, cy: f32, rad: f32, b: &ID2D1Brush) {
    unsafe { dc.FillEllipse(&D2D1_ELLIPSE { point: v2(cx, cy), radiusX: rad, radiusY: rad }, b) }
}

/// What `f` draws, kept inside the rounded rect `rc` (corners `rad`).
pub fn round_clipped(dc: &Dc, f: &ID2D1Factory1, rc: Rect, rad: f32, draw: impl FnOnce() -> R<()>) -> R<()> {
    unsafe {
        let g: ID2D1Geometry = f.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: rf(rc), radiusX: rad, radiusY: rad })?.cast()?;
        let p = D2D1_LAYER_PARAMETERS1 {
            contentBounds: rf(rc),
            geometricMask: std::mem::ManuallyDrop::new(Some(g)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        dc.PushLayer(&p, None);
        let res = draw();
        dc.PopLayer();
        // (The layer's parameters hold the mask: let it go.)
        drop(std::mem::ManuallyDrop::into_inner(p.geometricMask));
        res
    }
}

/// What `draw` draws, kept inside `rc` and faded out over `fade` at its top (when `top`) and
/// its bottom (when `bottom`): more is there, scrolled out of view.
pub fn faded(dc: &Dc, rc: Rect, fade: f32, top: bool, bottom: bool, draw: impl FnOnce() -> R<()>) -> R<()> {
    let k = (fade / rc.h.max(1.0)).min(0.5);
    let on = rgba(0, 0, 0, 1.0);
    let off = rgba(0, 0, 0, 0.0);
    let stops = [(0.0, if top { off } else { on }), (k, on), (1.0 - k, on), (1.0, if bottom { off } else { on })];
    let b = linear(dc, 0.0, rc.y, 0.0, rc.bottom(), &stops)?;
    unsafe {
        let p = D2D1_LAYER_PARAMETERS1 {
            contentBounds: rf(rc),
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(Some(b)),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        dc.PushLayer(&p, None);
        let res = draw();
        dc.PopLayer();
        drop(std::mem::ManuallyDrop::into_inner(p.opacityBrush));
        res
    }
}

/// A rounded rect (`rad`) with its bottom-right corner folded back `ear` along a diagonal: what
/// a sticky note's paper covers.
pub fn dog_eared(f: &ID2D1Factory1, rc: Rect, rad: f32, ear: f32) -> R<ID2D1Geometry> {
    unsafe {
        let round: ID2D1Geometry = f.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: rf(rc), radiusX: rad, radiusY: rad })?.cast()?;
        let (r, b) = (rc.right(), rc.bottom());
        let cut: ID2D1Geometry = polyline(f, &[(r - ear, b + 1.0), (r + 1.0, b + 1.0), (r + 1.0, b - ear)], true)?.cast()?;
        let out = f.CreatePathGeometry()?;
        let sink = out.Open()?;
        round.CombineWithGeometry(&cut, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink)?;
        sink.Close()?;
        out.cast()
    }
}

/// What `draw` draws, kept inside geometry `g` (in `bounds`).
pub fn masked(dc: &Dc, g: &ID2D1Geometry, bounds: Rect, draw: impl FnOnce() -> R<()>) -> R<()> {
    unsafe {
        let p = D2D1_LAYER_PARAMETERS1 {
            contentBounds: rf(bounds),
            geometricMask: std::mem::ManuallyDrop::new(Some(g.clone())),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        dc.PushLayer(&p, None);
        let res = draw();
        dc.PopLayer();
        drop(std::mem::ManuallyDrop::into_inner(p.geometricMask));
        res
    }
}

/// What `f` draws, scaled by (`sx`, `sy`) about (`cx`, `cy`).
pub fn scaled(dc: &Dc, cx: f32, cy: f32, sx: f32, sy: f32, f: impl FnOnce() -> R<()>) -> R<()> {
    unsafe {
        let mut old = Matrix3x2::identity();
        dc.GetTransform(&mut old);
        let m = Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: cx - sx * cx, M32: cy - sy * cy };
        dc.SetTransform(&(m * old));
        let res = f();
        dc.SetTransform(&old);
        res
    }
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

/// A shadow under a card lifted off the desktop (`k` 0…1: how far lifted).
pub fn lift_shadow(dc: &Dc, rc: Rect, rad: f32, k: f32) -> R<()> {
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

impl App {
    /// A widget's glass, as a box's Mica is made: the blurred wallpaper under it, a luminosity
    /// layer that evens out bright and dark spots, the tint, a hairline edge. `rad` = half the
    /// width: a disc.
    pub(super) fn glass(&self, dc: &Dc, rc: Rect, rad: f32, look: &Look) -> R<()> {
        let blur = look.blur.round() as i32;
        if blur < 1 {
            if let Some(w) = self.above_wall.as_ref().filter(|_| self.is_above()).or(self.wall.as_ref()) {
                r::fill_with_backdrop(dc, w, 1.0 / self.scale, self.mon_offset(), rf(rc), rad)?;
            }
        } else if let Some(bd) = self.backdrops.get(&blur) {
            r::fill_with_backdrop(dc, bd, self.backdrop_down as f32 / self.scale, self.mon_offset(), rf(rc), rad)?;
        }
        let op = look.opacity.clamp(0.0, 1.0);
        let lumc = if look.light { rgba(255, 255, 255, 0.10 + 0.2 * op) } else { rgba(0, 0, 0, 0.10 + 0.2 * op) };
        r::fill_round(dc, rf(rc), rad, lumc)?;
        r::fill_round(dc, rf(rc), rad, Color { a: op, ..look.tint })?;
        let edge = if look.light { rgba(0, 0, 0, 0.10) } else { rgba(255, 255, 255, 0.12) };
        r::stroke_round(dc, rf(rc.inflate(-0.5)), (rad - 0.5).max(0.0), edge, 1.0)
    }

    /// Draw `f` (in the widget's own coordinates, its top-left at 0,0) over a soft dark shadow of
    /// itself, as Windows draws text on the lock screen: readable on any wallpaper. What `f`
    /// draws is recorded once per `sig` and kept.
    pub(super) fn shadowed(&self, dc: &Dc, id: (usize, u32), at: (f32, f32), sig: &str, f: impl FnOnce(&Dc) -> R<()>) -> R<()> {
        let kept = self.wid.shadows.borrow().get(&id).filter(|(s, _)| s == sig).map(|(_, c)| c.clone());
        let cl = match kept {
            Some(c) => c,
            None => unsafe {
                let rdc = &self.gpu.rdc;
                let cl = rdc.CreateCommandList()?;
                rdc.SetTarget(&cl);
                rdc.SetTransform(&Matrix3x2::identity());
                rdc.BeginDraw();
                let res = f(rdc);
                let e = rdc.EndDraw(None, None);
                rdc.SetTarget(None);
                res?;
                e?;
                cl.Close()?;
                self.wid.shadows.borrow_mut().insert(id, (sig.to_string(), cl.clone()));
                cl
            },
        };
        unsafe {
            let shadow = |sigma: f32, a: f32| -> R<ID2D1Image> {
                let fx = dc.CreateEffect(&CLSID_D2D1Shadow)?;
                fx.SetInput(0, &cl, true);
                fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes())?;
                let c: Vec<u8> = [0.0f32, 0.0, 0.0, a].iter().flat_map(|f| f.to_le_bytes()).collect();
                fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &c)?;
                fx.GetOutput()
            };
            r::translated(dc, at.0, at.1, || {
                let wide = shadow(7.0, 0.28)?;
                let near = shadow(1.6, 0.55)?;
                dc.DrawImage(&wide, Some(&v2(0.0, 1.5)), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                dc.DrawImage(&near, Some(&v2(0.0, 1.0)), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                dc.DrawImage(&cl, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                Ok(())
            })
        }
    }
}
