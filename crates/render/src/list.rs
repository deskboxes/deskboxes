//! What a frame draws, as a list: the scene is drawn onto a `Dc`, which either draws at once (a
//! picture made in memory) or keeps what was asked for. A window's frame is kept, compared with the
//! list its surface shows, and only the pixels under what differs are drawn again (`Surface::show`).
//!
//! Why this is exact: what an entry draws depends only on what it was asked for (hashed, `Op::hash`,
//! with the clips and layers around it) and on what is under it. A pixel that no changed, added,
//! removed or reordered entry reaches (`Op::bounds`) has the same entries over it in the same order
//! as before, so it is what it was. Pictures, texts and paths are told apart by their address: the
//! list holds them, so an address is not reused while it is compared against. They must not change
//! once drawn (a picture is made anew instead).

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

// ------------------------------------------------------------------ hashing

/// A hash made of parts (not for untrusted input: the parts are our own drawing's).
#[derive(Clone, Copy)]
pub struct Hash(u64);

impl Hash {
    pub fn new(kind: u64) -> Hash {
        Hash(0x9E37_79B9_7F4A_7C15 ^ kind.wrapping_mul(0x517C_C1B7_2722_0A95))
    }
    pub fn u(mut self, v: u64) -> Hash {
        self.0 = (self.0.rotate_left(23) ^ v).wrapping_mul(0x9FB2_1C65_1E98_DF25);
        self
    }
    pub fn f(self, v: f32) -> Hash {
        self.u(v.to_bits() as u64)
    }
    pub fn fs(self, v: &[f32]) -> Hash {
        v.iter().fold(self, |h, x| h.f(*x))
    }
    pub fn rect(self, r: RectF) -> Hash {
        self.f(r.left).f(r.top).f(r.right).f(r.bottom)
    }
    pub fn color(self, c: Color) -> Hash {
        self.f(c.r).f(c.g).f(c.b).f(c.a)
    }
    pub fn done(self) -> u64 {
        let mut x = self.0;
        x ^= x >> 32;
        x = x.wrapping_mul(0xD6E8_FEB8_6659_FD93);
        x ^ (x >> 32)
    }
}

/// Keys that are hashes already.
#[derive(Default, Clone, Copy)]
pub(crate) struct AsIs(u64);
impl std::hash::Hasher for AsIs {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for x in b {
            self.0 = self.0.rotate_left(8) ^ *x as u64;
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = v;
    }
}
pub(crate) type Hashed<V> = HashMap<u64, V, std::hash::BuildHasherDefault<AsIs>>;

// ------------------------------------------------------------------ rectangles

pub(crate) const NOWHERE: RectF = RectF { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };

pub(crate) fn empty(r: &RectF) -> bool {
    // (Also when a side is not a number.)
    !(r.right > r.left && r.bottom > r.top)
}

pub(crate) fn meet(a: &RectF, b: &RectF) -> RectF {
    RectF { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) }
}

fn join(a: &RectF, b: &RectF) -> RectF {
    if empty(a) {
        return *b;
    }
    if empty(b) {
        return *a;
    }
    RectF { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}

fn overlap(a: &RectF, b: &RectF) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn grown(r: &RectF, by: f32) -> RectF {
    RectF { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

/// The box around `r` moved by `m`.
fn through(m: &Matrix3x2, r: &RectF) -> RectF {
    if m.M12 == 0.0 && m.M21 == 0.0 && m.M11 > 0.0 && m.M22 > 0.0 {
        return RectF { left: r.left * m.M11 + m.M31, top: r.top * m.M22 + m.M32, right: r.right * m.M11 + m.M31, bottom: r.bottom * m.M22 + m.M32 };
    }
    let at = |x: f32, y: f32| (x * m.M11 + y * m.M21 + m.M31, x * m.M12 + y * m.M22 + m.M32);
    let p = [at(r.left, r.top), at(r.right, r.top), at(r.left, r.bottom), at(r.right, r.bottom)];
    RectF {
        left: p.iter().map(|p| p.0).fold(f32::MAX, f32::min),
        top: p.iter().map(|p| p.1).fold(f32::MAX, f32::min),
        right: p.iter().map(|p| p.0).fold(f32::MIN, f32::max),
        bottom: p.iter().map(|p| p.1).fold(f32::MIN, f32::max),
    }
}

// ------------------------------------------------------------------ what can be drawn

/// A shape's outline, known by `hash` (what it was made from) and by the box around it.
#[derive(Clone)]
pub struct Path {
    pub g: ID2D1Geometry,
    hash: u64,
    bounds: RectF,
}

impl Path {
    pub fn new(g: ID2D1Geometry, hash: u64, bounds: RectF) -> Path {
        Path { g, hash, bounds }
    }

    /// The path made from what `hash` stands for: made once (`make`), then kept for a while.
    pub fn kept(f: &ID2D1Factory1, hash: u64, bounds: RectF, make: impl FnOnce() -> R<ID2D1Geometry>) -> R<Path> {
        // (A path belongs to its factory, which it keeps alive: its address is not reused.)
        let key = Hash(hash).u(f.as_raw() as u64).done();
        if let Some(g) = PATHS.with(|k| k.borrow().get(&key).cloned()) {
            return Ok(Path { g, hash, bounds });
        }
        let g = make()?;
        PATHS.with(|k| {
            let mut k = k.borrow_mut();
            if k.len() >= 256 {
                k.clear();
            }
            k.insert(key, g.clone());
        });
        Ok(Path { g, hash, bounds })
    }
}

#[derive(Clone)]
pub enum Shape {
    Rect(RectF),
    Round(RectF, f32),
    /// Middle and radius.
    Circle(f32, f32, f32),
    Line(f32, f32, f32, f32),
    Path(Path),
}

impl Shape {
    fn hash(&self, h: Hash) -> Hash {
        match self {
            Shape::Rect(r) => h.u(1).rect(*r),
            Shape::Round(r, rad) => h.u(2).rect(*r).f(*rad),
            Shape::Circle(x, y, rad) => h.u(3).f(*x).f(*y).f(*rad),
            Shape::Line(a, b, c, d) => h.u(4).f(*a).f(*b).f(*c).f(*d),
            Shape::Path(p) => h.u(5).u(p.hash),
        }
    }

    fn bounds(&self) -> RectF {
        match self {
            Shape::Rect(r) | Shape::Round(r, _) => *r,
            Shape::Circle(x, y, rad) => RectF { left: x - rad, top: y - rad, right: x + rad, bottom: y + rad },
            Shape::Line(a, b, c, d) => RectF { left: a.min(*c), top: b.min(*d), right: a.max(*c), bottom: b.max(*d) },
            Shape::Path(p) => p.bounds,
        }
    }
}

/// A gradient between two points (from, to) or out from a middle (x, y, radius, its light's offset).
pub struct Gradient {
    hash: u64,
    at: [f32; 5],
    stops: Vec<(f32, Color)>,
}

#[derive(Clone)]
pub enum Paint {
    Solid(Color),
    Linear(Rc<Gradient>),
    Radial(Rc<Gradient>),
    /// A picture placed by the matrix, its edges carried on past it.
    Bitmap { b: Bitmap, m: Matrix3x2, alpha: f32, cubic: bool },
}

impl From<Color> for Paint {
    fn from(c: Color) -> Paint {
        Paint::Solid(c)
    }
}

impl Paint {
    pub fn linear(x0: f32, y0: f32, x1: f32, y1: f32, stops: &[(f32, Color)]) -> Paint {
        Paint::Linear(Gradient::new(1, [x0, y0, x1, y1, 0.0], stops))
    }

    pub fn radial(cx: f32, cy: f32, rad: f32, ox: f32, oy: f32, stops: &[(f32, Color)]) -> Paint {
        Paint::Radial(Gradient::new(2, [cx, cy, rad, ox, oy], stops))
    }

    fn hash(&self, h: Hash) -> Hash {
        match self {
            Paint::Solid(c) => h.u(1).color(*c),
            Paint::Linear(g) | Paint::Radial(g) => h.u(2).u(g.hash),
            Paint::Bitmap { b, m, alpha, cubic } => h.u(3).u(b.as_raw() as u64).fs(&[m.M11, m.M12, m.M21, m.M22, m.M31, m.M32, *alpha]).u(*cubic as u64),
        }
    }

    /// Nothing at all would show.
    fn clear(&self) -> bool {
        match self {
            Paint::Solid(c) => c.a <= 0.0,
            Paint::Bitmap { alpha, .. } => *alpha <= 0.0,
            _ => false,
        }
    }

    fn brush(&self, dc: &ID2D1DeviceContext) -> R<ID2D1Brush> {
        unsafe {
            Ok(match self {
                Paint::Solid(c) => brush(dc, *c)?.cast()?,
                Paint::Linear(g) | Paint::Radial(g) => gradient_brush(dc, g, matches!(self, Paint::Linear(_)))?,
                Paint::Bitmap { b, m, alpha, cubic } => {
                    let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                        extendModeX: D2D1_EXTEND_MODE_CLAMP,
                        extendModeY: D2D1_EXTEND_MODE_CLAMP,
                        interpolationMode: if *cubic { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC } else { D2D1_INTERPOLATION_MODE_LINEAR },
                    };
                    let br = dc.CreateBitmapBrush(b, Some(&props), None)?;
                    br.SetTransform(m);
                    br.SetOpacity(unit(*alpha));
                    br.cast()?
                }
            })
        }
    }
}

fn unit(x: f32) -> f32 {
    if x.is_finite() {
        x.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl Gradient {
    fn new(kind: u64, at: [f32; 5], stops: &[(f32, Color)]) -> Rc<Gradient> {
        let h = stops.iter().fold(Hash::new(kind).fs(&at), |h, (p, c)| h.f(*p).color(*c));
        Rc::new(Gradient { hash: h.done(), at, stops: stops.to_vec() })
    }
}

/// Brushes kept per Direct2D device: solid ones by color, gradients by what they are made of.
/// (Direct2D brushes belong to the device and work on every context it owns, so we never pin a
/// DirectComposition `BeginDraw` context across `EndDraw`.)
struct Kept {
    dev: ID2D1Device,
    solid: HashMap<[u32; 4], ID2D1SolidColorBrush, std::hash::BuildHasherDefault<ColorHasher>>,
    gradients: Hashed<ID2D1Brush>,
}

/// A color's bits mixed (a frame asks for a brush with each thing it draws).
#[derive(Default, Clone, Copy)]
struct ColorHasher(u64);
impl std::hash::Hasher for ColorHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, b: &[u8]) {
        for x in b.chunks(8) {
            let mut v = [0u8; 8];
            v[..x.len()].copy_from_slice(x);
            self.0 = (self.0.rotate_left(23) ^ u64::from_le_bytes(v)).wrapping_mul(0x9FB2_1C65_1E98_DF25);
        }
    }
}

type KeptInk = HashMap<u64, (TextLayout, RectF), std::hash::BuildHasherDefault<PtrHasher>>;

thread_local! {
    static KEPT: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
    static LAST: RefCell<Vec<(ID2D1CommandList, RectF)>> = const { RefCell::new(Vec::new()) };
    static PATHS: RefCell<Hashed<ID2D1Geometry>> = RefCell::new(Hashed::default());
    static INK: RefCell<(KeptInk, KeptInk)> = RefCell::new(Default::default());
    /// The context recorded drawings are measured on (the one they were recorded on).
    static SHADOW_DC: RefCell<Option<ID2D1DeviceContext>> = const { RefCell::new(None) };
}

/// Drop cached ink measurements (which hold `TextLayout` COM refs) when label caches are cleared.
pub(crate) fn forget_ink() {
    // (`try_with` here and in `forget_device`: a `Gpu` kept in a thread-local is dropped while the
    // thread ends, when these may be gone already; `with` then panicked in a destructor and the
    // process ended with a fail-fast at every exit, 0xC0000409.)
    let _ = INK.try_with(|k| {
        let mut k = k.borrow_mut();
        k.0.clear();
        k.1.clear();
    });
}

/// Drop cached device-bound brushes and command-list helpers when a `Gpu` is replaced or dropped.
pub(crate) fn forget_device(dev: &ID2D1Device) {
    let raw = dev.as_raw();
    let _ = KEPT.try_with(|k| k.borrow_mut().retain(|e| e.dev.as_raw() != raw));
    let _ = PATHS.try_with(|k| k.borrow_mut().clear());
    forget_ink();
    glass::forget_compositor();
    let drop_shadow = SHADOW_DC
        .try_with(|d| {
            let matches = d.borrow().as_ref().and_then(|dc| unsafe { dc.GetDevice() }.ok()).is_some_and(|dd| dd.as_raw() == raw);
            if matches {
                *d.borrow_mut() = None;
            }
            matches
        })
        .unwrap_or(false);
    if drop_shadow {
        let _ = LAST.try_with(|l| l.borrow_mut().clear());
    }
}

fn kept<T>(dc: &ID2D1DeviceContext, f: impl FnOnce(&mut Kept) -> R<T>) -> R<T> {
    let dev = unsafe { dc.GetDevice()? };
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        // (The device is held: a new one can't be made at the address of one kept here.)
        let i = match k.iter().position(|e| e.dev.as_raw() == dev.as_raw()) {
            Some(i) => i,
            None => {
                if k.len() >= 4 {
                    k.remove(0);
                }
                k.push(Kept { dev, solid: Default::default(), gradients: Default::default() });
                k.len() - 1
            }
        };
        f(&mut k[i])
    })
}

/// A solid brush of color `c` for `dc`. Kept per drawing context and color (a frame fills and
/// writes with a few dozen colors, and made one brush per rectangle and label): the brushes
/// handed out are never changed, so two in use at once are two brushes.
fn brush(dc: &ID2D1DeviceContext, c: Color) -> R<ID2D1SolidColorBrush> {
    let key = [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()];
    kept(dc, |k| {
        if let Some(b) = k.solid.get(&key) {
            return Ok(b.clone());
        }
        if k.solid.len() >= 512 {
            k.solid.clear();
        }
        let b = unsafe { dc.CreateSolidColorBrush(&c, None)? };
        k.solid.insert(key, b.clone());
        Ok(b)
    })
}

fn gradient_brush(dc: &ID2D1DeviceContext, g: &Gradient, linear: bool) -> R<ID2D1Brush> {
    kept(dc, |k| {
        if let Some(b) = k.gradients.get(&g.hash) {
            return Ok(b.clone());
        }
        if k.gradients.len() >= 64 {
            k.gradients.clear();
        }
        let b: ID2D1Brush = unsafe {
            let st: Vec<D2D1_GRADIENT_STOP> = g.stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
            let coll = ID2D1RenderTarget::CreateGradientStopCollection(dc, &st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            let [a, b, c, d, e] = g.at;
            if linear {
                let p = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: a, Y: b }, endPoint: Vector2 { X: c, Y: d } };
                dc.CreateLinearGradientBrush(&p, None, &coll)?.cast()?
            } else {
                let p = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { X: a, Y: b }, gradientOriginOffset: Vector2 { X: d, Y: e }, radiusX: c, radiusY: c };
                dc.CreateRadialGradientBrush(&p, None, &coll)?.cast()?
            }
        };
        k.gradients.insert(g.hash, b.clone());
        Ok(b)
    })
}

/// Parts of a text drawn in another color (UTF-16 start and length).
pub struct Recolored {
    pub groups: Vec<(Color, Vec<(u32, u32)>)>,
}

/// What a layer does to what is drawn in it.
pub struct Layer {
    pub bounds: RectF,
    pub opacity: f32,
    pub mask: Option<Path>,
    pub fade: Option<Paint>,
}

enum What {
    Fill(Shape, Paint),
    Stroke(Shape, Paint, f32, Option<ID2D1StrokeStyle>),
    Masked { mask: Bitmap, dst: RectF, src: Option<RectF>, paint: Paint },
    Bitmap { b: Bitmap, dst: RectF, src: Option<RectF>, alpha: f32 },
    Text { l: TextLayout, x: f32, y: f32, paint: Paint, clear_type: bool, recolored: Option<Rc<Recolored>>, shadow: bool },
    /// Recorded drawing over soft dark shadows of itself.
    Shadowed(ID2D1CommandList),
    /// What is behind the window shows here, blurred by this much (DIPs; none: as it is), or as a
    /// material.
    Glass { r: RectF, rad: f32, blur: f32, material: Option<Material>, mask: Option<(Bitmap, f32)> },
    /// A lens over what was drawn so far (`Gpu::liquid`: what bends it).
    Lens { l: Rc<liquid::Liquid>, r: RectF, rad: f32, look: liquid::LensLook },
    Clip(RectF),
    Layer(Box<Layer>),
    EndClip,
    EndLayer,
}

impl What {
    /// The pictures it shows.
    fn pictures(&self) -> [Option<&Bitmap>; 2] {
        fn of(p: &Paint) -> Option<&Bitmap> {
            match p {
                Paint::Bitmap { b, .. } => Some(b),
                _ => None,
            }
        }
        match self {
            What::Fill(_, p) | What::Stroke(_, p, ..) | What::Text { paint: p, .. } => [of(p), None],
            What::Masked { mask, paint, .. } => [Some(mask), of(paint)],
            What::Bitmap { b, .. } => [Some(b), None],
            _ => [None, None],
        }
    }
}

struct Op {
    what: What,
    /// From what it was drawn in to the surface's DIPs.
    xf: Matrix3x2,
    /// What it draws, with the clips and layers it is in (0: an end, which draws nothing).
    hash: u64,
    /// Where on the surface (DIPs): all it can reach. A clip's or layer's: all that is in it.
    bounds: RectF,
    /// A clip's or layer's end.
    end: u32,
}

// ------------------------------------------------------------------ texts' extents

/// The box around a text's ink, from where it is drawn. Kept while it is being drawn (measured
/// once: that walks its glyphs).
pub(crate) fn ink(l: &TextLayout) -> RectF {
    let key = l.as_raw() as u64;
    INK.with(|k| {
        let mut k = k.borrow_mut();
        let (now, before) = &mut *k;
        if let Some((_, r)) = now.get(&key) {
            return *r;
        }
        let e = match before.remove(&key) {
            Some(e) => e,
            None => (l.clone(), measure_ink(l)),
        };
        let r = e.1;
        now.insert(key, e);
        // (Two generations: what has not been drawn for a whole one is let go.)
        if now.len() >= 2048 {
            *before = std::mem::take(now);
        }
        r
    })
}

#[derive(Default, Clone, Copy)]
struct PtrHasher(u64);
impl std::hash::Hasher for PtrHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {}
    fn write_u64(&mut self, v: u64) {
        self.0 = (v >> 4).wrapping_mul(0x9FB2_1C65_1E98_DF25);
    }
}

/// Where a text's ink is from where it is drawn: what its glyphs reach past its box, and its lines.
fn measure_ink(l: &TextLayout) -> RectF {
    unsafe {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        let lines = RectF { left: m.left, top: m.top, right: m.left + m.width.max(m.widthIncludingTrailingWhitespace), bottom: m.top + m.height };
        let (w, h) = (l.GetMaxWidth(), l.GetMaxHeight());
        match l.GetOverhangMetrics() {
            Ok(o) => {
                let ink = RectF { left: -o.left, top: -o.top, right: w + o.right, bottom: h + o.bottom };
                // (Nothing visible in it: no extent of its own.)
                if empty(&ink) || !(ink.left > -1e6 && ink.top > -1e6 && ink.right < 1e6 && ink.bottom < 1e6) {
                    lines
                } else {
                    join(&lines, &ink)
                }
            }
            Err(_) => grown(&lines, 40.0),
        }
    }
}

// ------------------------------------------------------------------ drawing onto

/// What the scene is drawn onto: a Direct2D context, at once, or a list.
pub struct Dc {
    d2d: ID2D1DeviceContext,
    rec: Option<RefCell<Rec>>,
}

/// A list being made.
struct Rec {
    ops: Vec<Op>,
    parts: Vec<Part>,
    at: At,
    /// What was around each clip and layer not ended yet.
    around: Vec<(usize, RectF, u64)>,
}

/// Where a list being made has got to: how what is drawn next is moved, kept in, and the clips and
/// layers around it.
#[derive(Clone, Copy)]
struct At {
    xf: Matrix3x2,
    clip: RectF,
    within: u64,
}

/// A run of a list that can be made again on its own (a widget).
struct Part {
    key: u64,
    start: usize,
    end: usize,
    at: At,
}

impl Dc {
    /// Drawing at once, onto `d2d`.
    pub fn now(d2d: &ID2D1DeviceContext) -> Dc {
        Dc { d2d: d2d.clone(), rec: None }
    }

    fn recorder(d2d: &ID2D1DeviceContext, at: At) -> Dc {
        Dc { d2d: d2d.clone(), rec: Some(RefCell::new(Rec { ops: Vec::with_capacity(256), parts: vec![], at, around: vec![] })) }
    }

    /// The Direct2D context, to make things with, and (a picture in memory: `Gpu::offscreen`) to
    /// draw on as it is. What is drawn straight onto it is not in a list: a window's scene must
    /// not.
    pub fn d2d(&self) -> &ID2D1DeviceContext {
        &self.d2d
    }

    /// How what is drawn now is moved.
    pub fn at(&self) -> Matrix3x2 {
        match &self.rec {
            Some(rec) => rec.borrow().at.xf,
            None => {
                let mut m = Matrix3x2::identity();
                unsafe { self.d2d.GetTransform(&mut m) };
                m
            }
        }
    }

    /// What `f` draws is a part of the list by itself, which can be made again alone
    /// (`Surface::redo`).
    pub fn part<T>(&self, key: u64, f: impl FnOnce() -> T) -> T {
        let Some(rec) = &self.rec else { return f() };
        let (start, at) = {
            let r = rec.borrow();
            (r.ops.len(), r.at)
        };
        let out = f();
        let mut r = rec.borrow_mut();
        let end = r.ops.len();
        r.parts.push(Part { key, start, end, at });
        out
    }

    /// What `f` draws, moved by `m`.
    pub fn moved<T>(&self, m: &Matrix3x2, f: impl FnOnce() -> R<T>) -> R<T> {
        match &self.rec {
            Some(rec) => {
                let old = rec.borrow().at.xf;
                rec.borrow_mut().at.xf = *m * old;
                let r = f();
                rec.borrow_mut().at.xf = old;
                r
            }
            None => unsafe {
                let mut old = Matrix3x2::identity();
                self.d2d.GetTransform(&mut old);
                self.d2d.SetTransform(&(*m * old));
                let r = f();
                self.d2d.SetTransform(&old);
                r
            },
        }
    }

    fn draw(&self, what: What) -> R<()> {
        let Some(rec) = &self.rec else { return what.draw(&self.d2d, &mut TextMode::Found) };
        let mut rec = rec.borrow_mut();
        let at = rec.at;
        // (Antialiased edges reach into the next pixel.)
        let bounds = meet(&grown(&through(&at.xf, &what.extent()), 1.5), &at.clip);
        if empty(&bounds) {
            return Ok(());
        }
        let hash = what.hash(Hash::new(at.within).fs(&[at.xf.M11, at.xf.M12, at.xf.M21, at.xf.M22, at.xf.M31, at.xf.M32])).done();
        rec.ops.push(Op { what, xf: at.xf, hash, bounds, end: 0 });
        Ok(())
    }

    /// A clip or layer: what is drawn until `end_group` is kept in `bounds` (as drawn in).
    fn group(&self, what: What, bounds: RectF) -> R<()> {
        let Some(rec) = &self.rec else { return what.draw(&self.d2d, &mut TextMode::Found) };
        let mut rec = rec.borrow_mut();
        let at = rec.at;
        let i = rec.ops.len();
        rec.around.push((i, at.clip, at.within));
        let hash = what.hash(Hash::new(at.within).fs(&[at.xf.M11, at.xf.M12, at.xf.M21, at.xf.M22, at.xf.M31, at.xf.M32])).done();
        rec.at.clip = meet(&at.clip, &grown(&through(&at.xf, &bounds), 1.5));
        rec.at.within = hash;
        rec.ops.push(Op { what, xf: at.xf, hash, bounds: NOWHERE, end: 0 });
        Ok(())
    }

    fn end_group(&self, what: What) {
        let Some(rec) = &self.rec else {
            let _ = what.draw(&self.d2d, &mut TextMode::Found);
            return;
        };
        let mut rec = rec.borrow_mut();
        let Some((i, clip, within)) = rec.around.pop() else { return };
        rec.at.clip = clip;
        rec.at.within = within;
        // (Only elide an empty group when no `Part` starts inside it, else `Part.start` would go out of bounds.)
        if rec.ops.len() == i + 1 && rec.parts.last().is_none_or(|p| p.start <= i) {
            rec.ops.pop();
            return;
        }
        let xf = rec.at.xf;
        let close = if matches!(rec.ops[i].what, What::Layer(_)) { What::EndLayer } else { What::EndClip };
        rec.ops.push(Op { what: close, xf, hash: 0, bounds: NOWHERE, end: 0 });
    }

    pub fn fill(&self, s: Shape, p: impl Into<Paint>) -> R<()> {
        let p = p.into();
        if p.clear() {
            return Ok(());
        }
        self.draw(What::Fill(s, p))
    }

    /// (A `style` with mitered corners could reach past what is counted for: ours are round.)
    pub fn stroke(&self, s: Shape, p: impl Into<Paint>, width: f32, style: Option<&ID2D1StrokeStyle>) -> R<()> {
        let p = p.into();
        if p.clear() {
            return Ok(());
        }
        self.draw(What::Stroke(s, p, width, style.cloned()))
    }

    pub fn masked(&self, mask: &Bitmap, dst: RectF, src: Option<RectF>, paint: Paint) -> R<()> {
        self.draw(What::Masked { mask: mask.clone(), dst, src, paint })
    }

    pub fn bitmap(&self, b: &Bitmap, dst: RectF, src: Option<RectF>, alpha: f32) {
        if alpha > 0.0 {
            let _ = self.draw(What::Bitmap { b: b.clone(), dst, src, alpha });
        }
    }

    pub fn text(&self, l: &TextLayout, x: f32, y: f32, c: Color, clear_type: bool, recolored: Option<Rc<Recolored>>) -> R<()> {
        self.painted_text(l, x, y, c.into(), clear_type, recolored)
    }

    pub fn painted_text(&self, l: &TextLayout, x: f32, y: f32, paint: Paint, clear_type: bool, recolored: Option<Rc<Recolored>>) -> R<()> {
        if paint.clear() && recolored.is_none() {
            return Ok(());
        }
        self.draw(What::Text { l: l.clone(), x, y, paint, clear_type, recolored, shadow: false })
    }

    /// Text in `c` alone, its emoji too: a shadow under the text itself, where those have their own colors.
    pub fn text_shadow(&self, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
        let paint = Paint::from(c);
        if paint.clear() {
            return Ok(());
        }
        self.draw(What::Text { l: l.clone(), x, y, paint, clear_type: false, recolored: None, shadow: true })
    }

    /// Recorded drawing (`Gpu::recorded`) over soft dark shadows of itself.
    pub fn shadowed(&self, cl: &ID2D1CommandList) -> R<()> {
        self.draw(What::Shadowed(cl.clone()))
    }

    /// What is behind the window shows in `r` (rounded by `rad`), not what was drawn there so far:
    /// as it is, or blurred by `blur` DIPs where that can be had (`LiveGlass`).
    pub fn glass(&self, r: RectF, rad: f32, blur: f32) -> R<()> {
        self.draw(What::Glass { r, rad, blur, material: None, mask: None })
    }

    /// `m` in `r` (rounded by `rad`), made by the compositor (`LiveGlass`), not what was drawn there
    /// so far.
    pub fn material(&self, r: RectF, rad: f32, m: Material) -> R<()> {
        self.draw(What::Glass { r, rad, blur: m.blur(), material: Some(m), mask: None })
    }

    /// Blur the moving wallpaper through an icon's alpha channel. The desktop
    /// surface here is already transparent, so never cut a rectangular hole.
    pub fn icon_glass(&self, icon: &Bitmap, r: RectF, blur: f32, opacity: f32) -> R<()> {
        self.draw(What::Glass { r, rad: 0.0, blur, material: None, mask: Some((icon.clone(), unit(opacity))) })
    }

    /// A lens at `r` (rounded by `rad`) that bends what was drawn there so far. (Not in a layer, nor turned.)
    pub fn lens(&self, gpu: &Gpu, r: RectF, rad: f32, look: liquid::LensLook) -> R<()> {
        if look.lift <= 0.004 {
            return Ok(());
        }
        self.draw(What::Lens { l: gpu.liquid()?, r, rad, look })
    }

    pub fn push_clip(&self, r: RectF) {
        let _ = self.group(What::Clip(r), r);
    }

    pub fn pop_clip(&self) {
        self.end_group(What::EndClip);
    }

    pub fn push_layer(&self, l: Layer) -> R<()> {
        let b = l.bounds;
        self.group(What::Layer(Box::new(l)), b)
    }

    pub fn pop_layer(&self) {
        self.end_group(What::EndLayer);
    }
}

// ------------------------------------------------------------------ drawing

/// How a context draws text now, so that is set only when it changes (each change ends what
/// Direct2D is gathering to draw at once). Drawing at once: as it was found, and left so.
enum TextMode {
    Found,
    ClearType(bool),
}

impl What {
    fn hash(&self, h: Hash) -> Hash {
        match self {
            What::Fill(s, p) => p.hash(s.hash(h.u(1))),
            What::Stroke(s, p, w, st) => p.hash(s.hash(h.u(2))).f(*w).u(st.as_ref().map_or(0, |s| s.as_raw() as u64)),
            What::Masked { mask, dst, src, paint } => {
                let h = paint.hash(h.u(11).u(mask.as_raw() as u64).rect(*dst));
                match src {
                    Some(s) => h.rect(*s),
                    None => h,
                }
            }
            What::Bitmap { b, dst, src, alpha } => {
                let h = h.u(3).u(b.as_raw() as u64).rect(*dst).f(*alpha);
                match src {
                    Some(s) => h.rect(*s),
                    None => h,
                }
            }
            What::Text { l, x, y, paint, clear_type, recolored, shadow } => {
                let h = paint.hash(h.u(4).u(l.as_raw() as u64).f(*x).f(*y)).u(*clear_type as u64 | (*shadow as u64) << 1);
                match recolored {
                    Some(r) => r.groups.iter().fold(h, |h, (color, ranges)| {
                        ranges.iter().fold(h.color(*color), |h, (a, n)| h.u(*a as u64).u(*n as u64))
                    }),
                    None => h,
                }
            }
            What::Shadowed(cl) => h.u(5).u(cl.as_raw() as u64),
            // (The blur is not drawn here: the same hole.)
            What::Glass { mask: Some(_), r, .. } => h.u(12).rect(*r),
            What::Glass { r, rad, .. } => h.u(10).rect(*r).f(*rad),
            What::Lens { r, rad, look, .. } => h.u(13).rect(*r).fs(&[*rad, look.lift]).u(u64::from(look.thumb) | u64::from(look.light) << 1),
            What::Clip(r) => h.u(6).rect(*r),
            What::Layer(l) => {
                let h = h.u(7).rect(l.bounds).f(l.opacity).u(l.mask.as_ref().map_or(0, |m| m.hash));
                match &l.fade {
                    Some(p) => p.hash(h),
                    None => h,
                }
            }
            What::EndClip => h.u(8),
            What::EndLayer => h.u(9),
        }
    }

    /// All it can reach, as drawn in (before it is moved).
    fn extent(&self) -> RectF {
        match self {
            What::Fill(s, _) => s.bounds(),
            What::Stroke(s, _, w, _) => grown(&s.bounds(), w * 0.5),
            What::Bitmap { dst, .. } | What::Masked { dst, .. } => *dst,
            What::Glass { r, .. } => *r,
            What::Lens { r, .. } => grown(r, liquid::LENS_ROOM),
            What::Text { l, x, y, .. } => {
                let i = ink(l);
                RectF { left: i.left + x - 1.0, top: i.top + y - 1.0, right: i.right + x + 1.0, bottom: i.bottom + y + 1.0 }
            }
            What::Shadowed(cl) => {
                let r = shadowed_extent(cl);
                if empty(&r) { NOWHERE } else { grown(&r, SHADOW_REACH) }
            }
            What::Clip(_) | What::Layer(_) | What::EndClip | What::EndLayer => NOWHERE,
        }
    }

    fn draw(&self, dc: &ID2D1DeviceContext, st: &mut TextMode) -> R<()> {
        unsafe {
            match self {
                What::Fill(s, p) => {
                    let b = p.brush(dc)?;
                    match s {
                        Shape::Rect(r) => dc.FillRectangle(r, &b),
                        Shape::Round(r, rad) => dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: *r, radiusX: *rad, radiusY: *rad }, &b),
                        Shape::Circle(x, y, rad) => dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: *x, Y: *y }, radiusX: *rad, radiusY: *rad }, &b),
                        Shape::Line(..) => {}
                        Shape::Path(g) => dc.FillGeometry(&g.g, &b, None),
                    }
                }
                What::Stroke(s, p, w, style) => {
                    let b = p.brush(dc)?;
                    let style = style.as_ref();
                    match s {
                        Shape::Rect(r) => dc.DrawRectangle(r, &b, *w, style),
                        Shape::Round(r, rad) => dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: *r, radiusX: *rad, radiusY: *rad }, &b, *w, style),
                        Shape::Circle(x, y, rad) => dc.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: *x, Y: *y }, radiusX: *rad, radiusY: *rad }, &b, *w, style),
                        Shape::Line(a, c, d, e) => dc.DrawLine(Vector2 { X: *a, Y: *c }, Vector2 { X: *d, Y: *e }, &b, *w, style),
                        Shape::Path(g) => dc.DrawGeometry(&g.g, &b, *w, style),
                    }
                }
                What::Masked { mask, dst, src, paint } => {
                    let brush = paint.brush(dc)?;
                    // FillOpacityMask requires aliased geometry. The bitmap itself supplies edge coverage.
                    let aa = dc.GetAntialiasMode();
                    dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                    dc.FillOpacityMask(mask, &brush, Some(dst), src.as_ref().map(|r| r as *const _));
                    dc.SetAntialiasMode(aa);
                }
                What::Bitmap { b, dst, src, alpha } => {
                    let mut m = Matrix3x2::identity();
                    dc.GetTransform(&mut m);
                    let sx = m.M11.hypot(m.M12);
                    let sy = m.M21.hypot(m.M22);
                    let (sw, sh) = match src {
                        Some(s) => ((s.right - s.left).abs(), (s.bottom - s.top).abs()),
                        None => {
                            let sz = b.GetPixelSize();
                            (sz.width as f32, sz.height as f32)
                        }
                    };
                    let dw = (dst.right - dst.left).abs() * sx;
                    let dh = (dst.bottom - dst.top).abs() * sy;
                    // Drawn at its own size (most icons): bilinear is the same picture and avoids
                    // 36-tap cubic sampling. Any scaling keeps HIGH_QUALITY_CUBIC (bilinear blurred
                    // icons drawn 13 % smaller, and pictures drawn larger).
                    let near = |d: f32, s: f32| (d - s).abs() <= (s * 0.02).max(0.5);
                    let mode = if near(dw, sw) && near(dh, sh) {
                        D2D1_INTERPOLATION_MODE_LINEAR
                    } else {
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
                    };
                    dc.DrawBitmap(b, Some(dst), *alpha, mode, src.as_ref().map(|s| s as *const _), None);
                }
                What::Text { l, x, y, paint, clear_type, recolored, shadow } => {
                    let mode = |ct: bool| if ct { D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE } else { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE };
                    let mut found = None;
                    match st {
                        TextMode::Found if *clear_type => {
                            found = Some(dc.GetTextAntialiasMode());
                            dc.SetTextAntialiasMode(mode(true));
                        }
                        TextMode::ClearType(now) if *now != *clear_type => {
                            dc.SetTextAntialiasMode(mode(*clear_type));
                            *now = *clear_type;
                        }
                        _ => {}
                    }
                    let mut tinted = false;
                    let res: R<()> = (|| {
                        if let Some(r) = recolored {
                            tinted = true;
                            for (color, ranges) in &r.groups {
                                let other: windows::core::IUnknown = brush(dc, *color)?.cast()?;
                                for (start, n) in ranges {
                                    let _ = l.SetDrawingEffect(&other, DWRITE_TEXT_RANGE { startPosition: *start, length: *n });
                                }
                            }
                        }
                        let b = paint.brush(dc)?;
                        dc.DrawTextLayout(Vector2 { X: *x, Y: *y }, l, &b, if *shadow { D2D1_DRAW_TEXT_OPTIONS_NONE } else { D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT });
                        Ok(())
                    })();
                    if tinted {
                        if let Some(r) = recolored {
                            for (start, n) in r.groups.iter().flat_map(|(_, ranges)| ranges) {
                                let _ = l.SetDrawingEffect(None::<&windows::core::IUnknown>, DWRITE_TEXT_RANGE { startPosition: *start, length: *n });
                            }
                        }
                    }
                    if let Some(m) = found {
                        dc.SetTextAntialiasMode(m);
                    }
                    res?;
                }
                What::Shadowed(cl) => {
                    let shadow = |sigma: f32, a: f32| -> R<ID2D1Image> {
                        let fx = dc.CreateEffect(&CLSID_D2D1Shadow)?;
                        fx.SetInput(0, cl, true);
                        fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes())?;
                        let c: Vec<u8> = [0.0f32, 0.0, 0.0, a].iter().flat_map(|f| f.to_le_bytes()).collect();
                        fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &c)?;
                        fx.GetOutput()
                    };
                    let (wide, near) = (shadow(7.0, 0.28)?, shadow(1.6, 0.55)?);
                    dc.DrawImage(&wide, Some(&Vector2 { X: 0.0, Y: 1.5 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                    dc.DrawImage(&near, Some(&Vector2 { X: 0.0, Y: 1.0 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                    dc.DrawImage(cl, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                }
                What::Glass { mask: Some(_), .. } => {}
                // (`Onto` does it.)
                What::Lens { .. } => {}
                What::Glass { r, rad, .. } => {
                    let b = brush(dc, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 })?;
                    dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
                    dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: *r, radiusX: *rad, radiusY: *rad }, &b);
                    dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
                }
                What::Clip(r) => dc.PushAxisAlignedClip(r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
                What::EndClip => dc.PopAxisAlignedClip(),
                What::Layer(l) => {
                    let fade = l.fade.as_ref().map(|p| p.brush(dc)).transpose()?;
                    let p = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: l.bounds,
                        geometricMask: std::mem::ManuallyDrop::new(l.mask.as_ref().map(|m| m.g.clone())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: unit(l.opacity),
                        opacityBrush: std::mem::ManuallyDrop::new(fade),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    dc.PushLayer(&p, None);
                    // (The layer's parameters hold them: let them go.)
                    drop(std::mem::ManuallyDrop::into_inner(p.geometricMask));
                    drop(std::mem::ManuallyDrop::into_inner(p.opacityBrush));
                }
                What::EndLayer => dc.PopLayer(),
            }
            Ok(())
        }
    }
}

/// How far a `shadowed` drawing's shadows reach past it (the wide one's blur: three times 7).
const SHADOW_REACH: f32 = 24.0;

/// The box around a recorded drawing (asked once: that walks it).
fn shadowed_extent(cl: &ID2D1CommandList) -> RectF {
    LAST.with(|l| {
        let mut l = l.borrow_mut();
        if let Some(e) = l.iter().find(|e| e.0.as_raw() == cl.as_raw()) {
            return e.1;
        }
        let r = match SHADOW_DC.with(|d| d.borrow().as_ref().map(|d| unsafe { d.GetImageLocalBounds(cl) })) {
            Some(Ok(r)) if empty(&r) => NOWHERE,
            Some(Ok(r)) => r,
            _ => RectF { left: 0.0, top: 0.0, right: 4000.0, bottom: 4000.0 },
        };
        if l.len() >= 32 {
            l.remove(0);
        }
        l.push((cl.clone(), r));
        r
    })
}

impl Gpu {
    /// What `f` draws, recorded (for `Dc::shadowed`).
    pub fn recorded(&self, f: impl FnOnce(&Dc) -> R<()>) -> R<ID2D1CommandList> {
        unsafe {
            let rdc = &self.rdc;
            let cl = rdc.CreateCommandList()?;
            rdc.SetTarget(&cl);
            rdc.SetTransform(&Matrix3x2::identity());
            rdc.BeginDraw();
            let res = f(&Dc::now(rdc));
            let e = rdc.EndDraw(None, None);
            rdc.SetTarget(None);
            res?;
            e?;
            cl.Close()?;
            SHADOW_DC.with(|d| *d.borrow_mut() = Some(rdc.clone()));
            Ok(cl)
        }
    }

}

// ------------------------------------------------------------------ a list

pub struct List {
    ops: Vec<Op>,
    parts: Vec<Part>,
}

/// A place where what is behind the window shows blurred (DIPs of its surface).
#[derive(Clone, PartialEq, Debug)]
pub struct Glass {
    pub mask: Option<Bitmap>,
    pub r: RectF,
    /// Only in here.
    pub clip: RectF,
    pub rad: f32,
    pub blur: f32,
    /// Made of this, not only blurred.
    pub material: Option<Material>,
    pub opacity: f32,
}

// A backdrop effect runs on every wallpaper frame, even when Deskboxes
// itself is idle. Share one effect across nearby, disjoint icon silhouettes.
// Keep the source bitmaps alive so their identities remain valid cache keys.
pub(super) struct IconBatch {
    icons: Vec<Glass>,
    scale: f32,
    mask: Bitmap,
}

impl IconBatch {
    fn matches(&self, icons: &[Glass], scale: f32) -> bool {
        // Uniform fades and scrolling don't change the mask itself.
        let dx = icons[0].r.left - self.icons[0].r.left;
        let dy = icons[0].r.top - self.icons[0].r.top;
        self.scale == scale && self.icons.len() == icons.len() && self.icons.iter().zip(icons).all(|(a, b)| {
            a.mask == b.mask && a.r.left + dx == b.r.left && a.r.right + dx == b.r.right
                && a.r.top + dy == b.r.top && a.r.bottom + dy == b.r.bottom
        })
    }

    fn draw(gpu: &Gpu, icons: &[Glass], scale: f32, bounds: RectF) -> R<Self> {
        let w = ((bounds.right - bounds.left) * scale).ceil() as u32;
        let h = ((bounds.bottom - bounds.top) * scale).ceil() as u32;
        let mask = gpu.offscreen(w, h, |dc| {
            for icon in icons {
                let r = icon.r;
                let dest = rect((r.left - bounds.left) * scale, (r.top - bounds.top) * scale,
                                (r.right - r.left) * scale, (r.bottom - r.top) * scale);
                // Match CompositionSurfaceBrush's bilinear sampling.
                unsafe { dc.d2d().DrawBitmap(icon.mask.as_ref().unwrap(), Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None) };
            }
            Ok(())
        })?;
        Ok(Self { icons: icons.to_vec(), scale, mask })
    }
}

/// Keep clips, opacity and stacking order on the compositor. Never make a
/// screen-sized texture for scattered icons, or blur across overlapping masks.
fn batch_icons(gpu: &Gpu, panes: &mut Vec<Glass>, scale: f32, cache: &mut Vec<IconBatch>) {
    let mut read = 0;
    let mut write = 0;
    let mut used = 0;
    let mut budget = 2 * 1024 * 1024; // pixels, across this surface
    // Anchor batches to geometry. A local fade splits only its own group.
    // Keep the original grouping for subpixel masks: a different origin could
    // change bilinear sampling along their edges.
    let aligned = panes.iter().filter(|g| g.mask.is_some()).all(|g| {
        [g.r.left, g.r.top, g.r.right, g.r.bottom].into_iter().all(|x| (x * scale).fract() == 0.0)
    });
    let mut group_end = 0;
    while read < panes.len() {
        let first = &panes[read];
        let mut bounds = first.r;
        let mut end = read + 1;
        let mut pixels = 0;
        if first.mask.is_some() {
            let limit = if group_end > read { group_end } else { (read + 32).min(panes.len()) };
            for next in &panes[end..limit] {
                if next.mask.is_none() || next.clip != first.clip || next.blur != first.blur
                    || ((!aligned || group_end > read) && next.opacity != first.opacity)
                {
                    break;
                }
                let r = join(&bounds, &next.r);
                let w = ((r.right - r.left) * scale).ceil();
                let h = ((r.bottom - r.top) * scale).ceil();
                if w > 1024.0 || h > 1024.0 || w * h > budget.min(384 * 1024) as f32
                    || panes[read..end].iter().any(|g| overlap(&g.r, &next.r))
                {
                    break;
                }
                bounds = r;
                pixels = (w * h) as usize;
                end += 1;
            }
        }
        if aligned && end > read + 1 {
            if group_end <= read { group_end = end; }
            if let Some(i) = panes[read + 1..end].iter().position(|g| g.opacity != first.opacity) {
                end = read + 1 + i;
                bounds = panes[read + 1..end].iter().fold(first.r, |r, g| join(&r, &g.r));
                pixels = (((bounds.right - bounds.left) * scale).ceil() * ((bounds.bottom - bounds.top) * scale).ceil()) as usize;
            }
        }
        if end > read + 1 {
            let icons = &panes[read..end];
            // Splitting the middle of a group can shift subsequent cache slots.
            if let Some(offset) = cache[used..].iter().position(|b| b.matches(icons, scale)) {
                cache.swap(used, used + offset);
            } else {
                match IconBatch::draw(gpu, icons, scale, bounds) {
                    Ok(batch) => {
                        let last = cache.len();
                        cache.push(batch);
                        cache.swap(used, last);
                    }
                    Err(_) => {
                        // Keep the individual masks if the shared surface cannot be allocated.
                        for i in read..end {
                            panes.swap(write, i);
                            write += 1;
                        }
                        read = end;
                        continue;
                    }
                }
            }
            // The final texel can be partially transparent at fractional DPI.
            // Keep the mask at native size instead of stretching it to fit.
            let size = unsafe { cache[used].mask.GetPixelSize() };
            bounds.right = bounds.left + size.width as f32 / scale;
            bounds.bottom = bounds.top + size.height as f32 / scale;
            panes[read].mask = Some(cache[used].mask.clone());
            panes[read].r = bounds;
            used += 1;
            budget -= pixels;
        }
        panes.swap(write, read);
        write += 1;
        read = end;
    }
    cache.truncate(used);
    panes.truncate(write);
}

/// The texts waiting at once, at most (each is looked at for every entry after it).
const WAITING: usize = 200;

/// A list being drawn.
struct Onto<'a> {
    dc: &'a ID2D1DeviceContext,
    base: &'a Matrix3x2,
    st: TextMode,
    xf: Option<Matrix3x2>,
    first: R<()>,
    /// How many layers it is in, and what of the list is drawn.
    layers: usize,
    part: Option<RectF>,
}

impl Onto<'_> {
    /// Whether it could be drawn (not being able to because the device is gone ends it all).
    fn draw(&mut self, op: &Op) -> R<bool> {
        if self.xf != Some(op.xf) {
            unsafe { self.dc.SetTransform(&(op.xf * *self.base)) };
            self.xf = Some(op.xf);
        }
        match op.what {
            What::Layer(_) => self.layers += 1,
            What::EndLayer => self.layers = self.layers.saturating_sub(1),
            _ => {}
        }
        let drawn = match &op.what {
            What::Lens { l, r, rad, look } if self.layers == 0 && op.xf.M12 == 0.0 && op.xf.M11 > 0.0 => {
                let own = through(&op.xf, r);
                l.bend_drawn(self.dc, self.base, self.part.as_ref().unwrap_or(&op.bounds), own, rad * op.xf.M11, look)
            }
            what => what.draw(self.dc, &mut self.st),
        };
        match drawn {
            Ok(()) => Ok(true),
            Err(e) if device_lost(&e) => Err(e),
            Err(e) => {
                if self.first.is_ok() {
                    self.first = Err(e);
                }
                Ok(false)
            }
        }
    }
}

impl List {
    /// What `f` draws on a surface of `w` × `h` DIPs (`d2d`: a context to make things with).
    pub fn new(d2d: &ID2D1DeviceContext, w: f32, h: f32, f: impl FnOnce(&Dc) -> R<()>) -> R<List> {
        let at = At { xf: Matrix3x2::identity(), clip: rect(0.0, 0.0, w, h), within: 0 };
        let dc = Dc::recorder(d2d, at);
        f(&dc)?;
        let rec = dc.rec.unwrap().into_inner();
        let mut l = List { ops: rec.ops, parts: rec.parts };
        l.finish();
        Ok(l)
    }

    /// Each clip's and layer's end, and all that is in it.
    fn finish(&mut self) {
        let mut open: Vec<(usize, bool)> = vec![];
        for i in 0..self.ops.len() {
            match self.ops[i].what {
                What::Clip(_) | What::Layer(_) => {
                    self.ops[i].bounds = NOWHERE;
                    open.push((i, matches!(self.ops[i].what, What::Layer(_))));
                }
                What::EndClip | What::EndLayer => {
                    if let Some((s, _)) = open.pop() {
                        self.ops[s].end = i as u32;
                        let b = self.ops[s].bounds;
                        if let Some(&(p, _)) = open.last() {
                            self.ops[p].bounds = join(&self.ops[p].bounds, &b);
                        }
                    }
                }
                _ => {
                    if let Some(&(p, _)) = open.last() {
                        self.ops[p].bounds = join(&self.ops[p].bounds, &self.ops[i].bounds);
                    }
                }
            }
        }
        // (Close any unclosed clip or layer so `end` is always past `i` and D2D stays balanced.)
        while let Some((s, is_layer)) = open.pop() {
            let close = if is_layer { What::EndLayer } else { What::EndClip };
            let xf = self.ops[s].xf;
            let end = self.ops.len();
            self.ops.push(Op { what: close, xf, hash: 0, bounds: NOWHERE, end: 0 });
            self.ops[s].end = end as u32;
            let b = self.ops[s].bounds;
            if let Some(&(p, _)) = open.last() {
                self.ops[p].bounds = join(&self.ops[p].bounds, &b);
            }
        }
    }

    /// Draw what of it reaches into `part` (DIPs; None: all) on `dc`, whose transform now is `base`.
    ///
    /// Texts wait for what comes after them, where that is not over them: Direct2D draws a run of
    /// pictures, or of texts, at once, and each change from one to the other by itself (an icon
    /// and its label, 300 times over, is 600 such changes).
    fn draw(&self, dc: &ID2D1DeviceContext, base: &Matrix3x2, part: Option<&RectF>) -> R<()> {
        struct Restore<'a>(&'a ID2D1DeviceContext, &'a Matrix3x2);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                unsafe {
                    self.0.SetTransform(self.1);
                    self.0.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                }
            }
        }
        let _restore = Restore(dc, base);
        unsafe { dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        let mut to = Onto { dc, base, st: TextMode::ClearType(false), xf: None, first: Ok(()), layers: 0, part: part.copied() };
        let mut waiting: Vec<&Op> = vec![];
        let mut i = 0;
        while i < self.ops.len() {
            let op = &self.ops[i];
            let out = part.is_some_and(|p| !overlap(p, &op.bounds));
            match op.what {
                What::Clip(_) | What::Layer(_) if out => {
                    let end = op.end as usize;
                    i = if end >= i { end + 1 } else { i + 1 };
                    continue;
                }
                What::EndClip | What::EndLayer => {}
                _ if out => {
                    i += 1;
                    continue;
                }
                _ => {}
            }
            let holds = match op.what {
                What::Text { .. } if waiting.len() < WAITING => {
                    waiting.push(op);
                    i += 1;
                    continue;
                }
                What::Fill(..) | What::Stroke(..) | What::Bitmap { .. } | What::Masked { .. } | What::Glass { .. } => {
                    let over = grown(&op.bounds, 1.0);
                    waiting.iter().all(|t| !overlap(&over, &t.bounds))
                }
                _ => false,
            };
            if !holds {
                for t in waiting.drain(..) {
                    to.draw(t)?;
                }
            }
            // (A clip or layer that could not be made: what is in it goes too.)
            if !to.draw(op)? && matches!(op.what, What::Clip(_) | What::Layer(_)) {
                let end = op.end as usize;
                if end >= i {
                    i = end;
                }
            }
            i += 1;
        }
        for t in waiting {
            to.draw(t)?;
        }
        // (What could be drawn is drawn; it is tried again with the next frame that has it.)
        if let Err(e) = &to.first {
            say_once(e);
        }
        Ok(())
    }

    /// Where its entries from number `from` on draw (DIPs).
    pub fn reach(&self, from: usize) -> Vec<RectF> {
        let drawn = |o: &&Op| !matches!(o.what, What::Clip(_) | What::Layer(_) | What::EndClip | What::EndLayer) && !empty(&o.bounds);
        self.ops.iter().skip(from).filter(drawn).map(|o| o.bounds).collect()
    }

    /// How many entries it has.
    pub fn count(&self) -> usize {
        self.ops.len()
    }

    /// Where what is behind shows blurred, lowest first.
    pub fn glasses(&self) -> Vec<Glass> {
        let mut out = vec![];
        // (What is in no layer or clip any more, and what is in one that is wholly elsewhere.)
        let mut around: Vec<(RectF, f32)> = vec![];
        const ALL: RectF = RectF { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 };
        for op in &self.ops {
            let (clip, alpha) = around.last().copied().unwrap_or((ALL, 1.0));
            match &op.what {
                What::Clip(r) => around.push((meet(&clip, &through(&op.xf, r)), alpha)),
                What::Layer(l) => around.push((meet(&clip, &through(&op.xf, &l.bounds)), alpha * unit(l.opacity))),
                What::EndClip | What::EndLayer => {
                    around.pop();
                }
                What::Glass { r, rad, blur, material, mask } if *blur > 0.0 => {
                    let opacity = alpha * mask.as_ref().map_or(1.0, |(_, a)| *a);
                    let g = Glass { r: through(&op.xf, r), clip, rad: rad * op.xf.M11.abs(), blur: *blur, material: *material, opacity, mask: mask.as_ref().map(|(b, _)| b.clone()) };
                    // A fully revealed icon still owns its slot. Dropping it
                    // would shift and rebind all later icons on every hover.
                    if !empty(&meet(&g.r, &clip)) && alpha > 0.0 {
                        out.push(g);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The same number for the same picture (in this process: pictures it has are known by where
    /// they are).
    pub fn sign(&self) -> u64 {
        self.ops.iter().fold(Hash::new(99), |h, o| h.u(o.hash)).done()
    }

    /// All of it as `w` × `h` pixels: premultiplied BGRA, top-down rows.
    pub fn pixels(&self, gpu: &Gpu, scale: f32, w: u32, h: u32) -> R<Vec<u8>> {
        let base = Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: 0.0, M32: 0.0 };
        gpu.render_pixels(w, h, scale, (0.0, 0.0), |dc| self.draw(dc.d2d(), &base, None))
    }

    /// A sub-rectangle (`x`, `y`, `w`, `h` px) as premultiplied BGRA, top-down rows.
    pub fn pixels_rect(&self, gpu: &Gpu, scale: f32, x: i32, y: i32, w: u32, h: u32) -> R<Vec<u8>> {
        let base = Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: -x as f32, M32: -y as f32 };
        let clip = RectF {
            left: x as f32 / scale,
            top: y as f32 / scale,
            right: (x + w as i32) as f32 / scale,
            bottom: (y + h as i32) as f32 / scale,
        };
        gpu.render_pixels(w, h, scale, (x as f32 / scale, y as f32 / scale), |dc| self.draw(dc.d2d(), &base, Some(&clip)))
    }

    /// Where something is another picture (`at`) under a lens, all of the lens is.
    fn with_lenses(&self, at: &mut Vec<RectF>) {
        for o in self.ops.iter().filter(|o| matches!(o.what, What::Lens { .. })) {
            if at.iter().any(|a| overlap(a, &o.bounds)) {
                at.push(o.bounds);
            }
        }
    }

    /// Where `new` draws otherwise than this one (DIPs), each changed entry's reach.
    fn changes(&self, new: &List, out: &mut Vec<RectF>) {
        changes(&self.ops, &new.ops, out);
    }
}

fn say_once(e: &windows::core::Error) {
    thread_local! {
        static SAID: Cell<bool> = const { Cell::new(false) };
    }
    if !SAID.with(|s| s.replace(true)) {
        log::warn!("something could not be drawn: {e}");
    }
}

/// Where the lists `old` and `new` differ: the reach of every entry of either that the other has
/// not, or has elsewhere in the order.
fn changes(old: &[Op], new: &[Op], out: &mut Vec<RectF>) {
    let same = |a: &Op, b: &Op| a.hash == b.hash && std::mem::discriminant(&a.what) == std::mem::discriminant(&b.what);
    let head = old.iter().zip(new).take_while(|(a, b)| same(a, b)).count();
    let (old, new) = (&old[head..], &new[head..]);
    let tail = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| same(a, b)).count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    let mut add = |o: &Op| {
        if !empty(&o.bounds) {
            out.push(o.bounds);
        }
    };
    let draws = |o: &&Op| !matches!(o.what, What::EndClip | What::EndLayer);
    if old.is_empty() || new.is_empty() {
        old.iter().chain(new).filter(draws).for_each(add);
        return;
    }
    // Each new entry's place in the old list (the same one drawn twice: in turn).
    let mut places: Hashed<std::collections::VecDeque<u32>> = Hashed::default();
    for (i, o) in old.iter().enumerate().filter(|(_, o)| draws(o)) {
        places.entry(o.hash).or_default().push_back(i as u32);
    }
    let mut matched: Vec<(u32, u32)> = Vec::with_capacity(new.len());
    for (j, n) in new.iter().enumerate().filter(|(_, n)| draws(n)) {
        match places.get_mut(&n.hash).and_then(|p| p.pop_front()) {
            Some(i) => matched.push((i, j as u32)),
            None => add(n),
        }
    }
    for left in places.values().flatten() {
        add(&old[*left as usize]);
    }
    // Of those in both, the longest run in the same order stayed; the others were moved.
    let stay = in_order(&matched.iter().map(|m| m.0).collect::<Vec<_>>());
    for (k, (i, j)) in matched.iter().enumerate() {
        if !stay[k] {
            add(&old[*i as usize]);
            add(&new[*j as usize]);
        }
    }
}

/// Which of `v` are in its longest increasing run (not needing to be next to each other).
fn in_order(v: &[u32]) -> Vec<bool> {
    let mut keep = vec![false; v.len()];
    if v.windows(2).all(|w| w[0] < w[1]) {
        keep.fill(true);
        return keep;
    }
    // (`tails[n]`: where the run of n + 1 that ends lowest ends; `before`: what comes before each.)
    let mut tails: Vec<usize> = vec![];
    let mut before: Vec<usize> = vec![usize::MAX; v.len()];
    for (i, x) in v.iter().enumerate() {
        let n = tails.partition_point(|&t| v[t] < *x);
        if n > 0 {
            before[i] = tails[n - 1];
        }
        if n == tails.len() {
            tails.push(i);
        } else {
            tails[n] = i;
        }
    }
    let mut at = tails.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        keep[at] = true;
        at = before[at];
    }
    keep
}

// ------------------------------------------------------------------ what to draw again

/// What drawing a part costs besides its pixels, as pixels: parts nearer than that are one.
const PART_COST: i64 = 60_000;
/// At most this many parts.
const MAX_PARTS: usize = 6;
/// Past this many, changes are gathered on a grid first.
const MANY: usize = 48;
const TILE: i32 = 32;

fn area(r: &RECT) -> i64 {
    (r.right - r.left) as i64 * (r.bottom - r.top) as i64
}

fn around(a: &RECT, b: &RECT) -> RECT {
    RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}

/// The parts (px) of a `w` × `h` px surface to draw again for changes at `at` (DIPs): apart from
/// each other, few. None: nearly all of it, better drawn whole.
pub(crate) fn parts_of(at: &[RectF], scale: f32, w: u32, h: u32) -> Option<Vec<RECT>> {
    let (w, h) = (w as i32, h as i32);
    let px = |r: &RectF| RECT {
        left: ((r.left * scale).floor() as i32).clamp(0, w),
        top: ((r.top * scale).floor() as i32).clamp(0, h),
        right: ((r.right * scale).ceil() as i32).clamp(0, w),
        bottom: ((r.bottom * scale).ceil() as i32).clamp(0, h),
    };
    let mut v: Vec<RECT> = at.iter().map(px).filter(|r| r.right > r.left && r.bottom > r.top).collect();
    let all = w as i64 * h as i64;
    if v.iter().any(|r| area(r) * 4 > all * 3) {
        return None;
    }
    if v.len() > MANY {
        v = on_grid(&v, w, h);
    }
    // What two of them cost more as one.
    let more = |a: &RECT, b: &RECT| {
        let meets = a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
        // (Overlapping ones must be one: each part's pixels are drawn once.)
        if meets { i64::MIN } else { area(&around(a, b)) - area(a) - area(b) - PART_COST }
    };
    // (Kept between rounds, for `i` < `j`: only the one just made is new.)
    let w = v.len();
    let mut cost = vec![0i64; w * w];
    for i in 0..w {
        for j in i + 1..w {
            cost[i * w + j] = more(&v[i], &v[j]);
        }
    }
    loop {
        // The two that cost least as one.
        let mut best: Option<(i64, usize, usize)> = None;
        for i in 0..v.len() {
            for (j, &c) in cost[i * w..i * w + v.len()].iter().enumerate().skip(i + 1) {
                if best.is_none_or(|(b, ..)| c < b) {
                    best = Some((c, i, j));
                }
            }
        }
        match best {
            Some((c, i, j)) if c < 0 || v.len() > MAX_PARTS => {
                let u = around(&v[i], &v[j]);
                v.swap_remove(j);
                v[i] = u;
                // (The last one is at `j` now, and `i` is another.)
                for k in [i, j] {
                    for o in 0..v.len() {
                        let (a, b) = (k.min(o), k.max(o));
                        if a < b && b < v.len() {
                            cost[a * w + b] = more(&v[a], &v[b]);
                        }
                    }
                }
            }
            _ => break,
        }
    }
    (v.iter().map(area).sum::<i64>() * 4 <= all * 3).then_some(v)
}

/// Many changes as rows of tiles they are on.
fn on_grid(v: &[RECT], w: i32, h: i32) -> Vec<RECT> {
    let (cols, rows) = (((w + TILE - 1) / TILE) as usize, ((h + TILE - 1) / TILE) as usize);
    let mut on = vec![false; cols * rows];
    for r in v {
        for y in r.top / TILE..=(r.bottom - 1) / TILE {
            for x in r.left / TILE..=(r.right - 1) / TILE {
                on[y as usize * cols + x as usize] = true;
            }
        }
    }
    // Runs in a row of tiles, those the same as the row above's grown down.
    let mut out: Vec<RECT> = vec![];
    for y in 0..rows {
        let mut x = 0;
        while x < cols {
            if !on[y * cols + x] {
                x += 1;
                continue;
            }
            let from = x;
            while x < cols && on[y * cols + x] {
                x += 1;
            }
            let (l, t) = (from as i32 * TILE, y as i32 * TILE);
            let (r, b) = ((x as i32 * TILE).min(w), (t + TILE).min(h));
            match out.iter_mut().find(|o| o.left == l && o.right == r && o.bottom == t) {
                Some(o) => o.bottom = b,
                None => out.push(RECT { left: l, top: t, right: r, bottom: b }),
            }
        }
    }
    // (A scattered many: the grid is coarser until they are few.)
    if out.len() > MANY {
        let mut by: HashMap<(i32, i32), RECT> = HashMap::new();
        for r in out {
            by.entry((r.left / (w / 4 + 1), r.top / (h / 4 + 1))).and_modify(|o| *o = around(o, &r)).or_insert(r);
        }
        out = by.into_values().collect();
    }
    out
}

/// Coarse 64px-aligned pixel rects covering everything drawn in `list` (for virtual surface
/// allocation & trimming; transparent space outside these rects needs zero GPU backing tiles).
fn occupied_tiles(list: &List, scale: f32, w: u32, h: u32) -> Vec<RECT> {
    const VTILE: i32 = 64;
    let (w, h) = (w as i32, h as i32);
    if w <= 0 || h <= 0 {
        return vec![];
    }
    let (cols, rows) = (((w + VTILE - 1) / VTILE) as usize, ((h + VTILE - 1) / VTILE) as usize);
    let mut on = vec![false; cols * rows];
    let mut any = false;
    for r in list.reach(0) {
        let l = ((r.left * scale).floor() as i32 - 2).clamp(0, w);
        let t = ((r.top * scale).floor() as i32 - 2).clamp(0, h);
        let ri = ((r.right * scale).ceil() as i32 + 2).clamp(0, w);
        let b = ((r.bottom * scale).ceil() as i32 + 2).clamp(0, h);
        if ri <= l || b <= t {
            continue;
        }
        any = true;
        let (x0, x1) = ((l / VTILE) as usize, ((ri - 1) / VTILE) as usize);
        let (y0, y1) = ((t / VTILE) as usize, ((b - 1) / VTILE) as usize);
        for y in y0..=y1 {
            on[y * cols + x0..=y * cols + x1].fill(true);
        }
    }
    if !any {
        return vec![];
    }
    let mut out: Vec<RECT> = vec![];
    for y in 0..rows {
        let mut x = 0;
        while x < cols {
            if !on[y * cols + x] {
                x += 1;
                continue;
            }
            let from = x;
            while x < cols && on[y * cols + x] {
                x += 1;
            }
            let (l, t) = (from as i32 * VTILE, y as i32 * VTILE);
            let (ri, b) = ((x as i32 * VTILE).min(w), (t + VTILE).min(h));
            match out.iter_mut().find(|o| o.left == l && o.right == ri && o.bottom == t && (b - o.top) <= 4096) {
                Some(o) => o.bottom = b,
                None => out.push(RECT { left: l, top: t, right: ri, bottom: b }),
            }
        }
    }
    // Split any run wider than 4096 px so each BeginDraw rect stays well within GPU texture limits.
    let mut split = Vec::with_capacity(out.len());
    for r in out {
        let mut l = r.left;
        while l < r.right {
            let ri = (l + 4096).min(r.right);
            split.push(RECT { left: l, top: r.top, right: ri, bottom: r.bottom });
            l = ri;
        }
    }
    split
}

// ------------------------------------------------------------------ a surface showing a list

/// What a frame drew.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Drawn {
    /// What it showed is what it shows.
    Nothing,
    Parts(usize),
    Whole,
}

/// A surface drawn in parts is drawn whole again after this long.
const AFRESH: std::time::Duration = std::time::Duration::from_secs(600);

impl Surface {
    /// Show `list`: what differs from what is shown is drawn (all of it when that is not known).
    /// `scale` = DIP → pixel. (Shown with the next commit, when something was drawn.)
    pub fn show(&self, gpu: &Gpu, scale: f32, list: List) -> R<Drawn> {
        let old = self.shown.borrow_mut().take().filter(|o| self.whole.get().is_some() && o.0 == scale);
        let parts = old.as_ref().and_then(|(_, o)| {
            let mut at = vec![];
            o.changes(&list, &mut at);
            list.with_lenses(&mut at);
            parts_of(&at, scale, self.w, self.h)
        });
        drop(old);
        let r = self.draw_list(gpu, scale, &list, parts);
        if r.is_ok() {
            *self.shown.borrow_mut() = Some((scale, list));
        }
        r
    }

    /// Where it shows anything (DIPs), but for what covers most of it.
    pub fn drawn(&self) -> Vec<RectF> {
        let shown = self.shown.borrow();
        let Some((scale, list)) = shown.as_ref() else { return vec![] };
        let all = (self.w as f32 / scale) * (self.h as f32 / scale);
        let drawn = list.ops.iter().filter(|o| !matches!(o.what, What::Clip(_) | What::Layer(_) | What::EndClip | What::EndLayer));
        drawn.map(|o| o.bounds).filter(|b| !empty(b) && (b.right - b.left) * (b.bottom - b.top) < 0.5 * all).collect()
    }

    /// A picture of what it shows, for a window it leaves.
    fn copied(&self, gpu: &Gpu) -> R<(IDCompositionVisual2, IDCompositionSurface)> {
        let (v, s) = unsafe { (gpu.dcomp.CreateVisual()?, gpu.dcomp.CreateSurface(self.w, self.h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?) };
        if let Some((scale, list)) = self.shown.borrow().as_ref() {
            Self::draw_in(&s, None, *scale, |dc, base| list.draw(dc, base, None))?;
        }
        unsafe { v.SetContent(&s)? };
        Ok((v, s))
    }

    /// To another window, just over its own, which is empty when this returns. (It keeps a copy until the other one is on
    /// screen: Windows does not always show the one and hide the other in the same frame.)
    pub fn move_to(&mut self, gpu: &Gpu, hwnd: HWND) -> R<()> {
        let copy = match self.shown.borrow().is_some() {
            true => Some(self.copied(gpu)?),
            false => None,
        };
        self.retarget(gpu, Some(hwnd), (0, 0), None)?;
        if let Some((v, _)) = &copy {
            unsafe {
                self._target.SetRoot(v)?;
                gpu.commit_and_wait()?;
                (0..2).for_each(|_| drop(windows::Win32::Graphics::Dwm::DwmFlush()));
                self._target.SetRoot(None::<&IDCompositionVisual>)?;
            }
        }
        gpu.commit_and_wait()
    }

    /// Back to its own window. The other one keeps a copy for as long as what is returned is there.
    pub fn come_back(&mut self, gpu: &Gpu) -> R<Option<Copied>> {
        let copy = self.elsewhere.take().map(|t| -> R<Copied> {
            unsafe { t.SetRoot(&self.copied(gpu)?.0)? };
            Ok(Copied(t))
        });
        self.retarget(gpu, None, (0, 0), None)?;
        copy.transpose()
    }

    /// Some of the pictures it shows are others now (`changed`): draw what it shows of them again. (Where on them is
    /// not asked: a live wallpaper is another one everywhere.)
    pub fn again(&self, gpu: &Gpu, changed: &[Bitmap]) -> R<Drawn> {
        let shown = self.shown.borrow_mut().take();
        let Some((scale, list)) = shown.filter(|_| self.whole.get().is_some()) else { return Ok(Drawn::Nothing) };
        let of = |b: &Bitmap| changed.iter().any(|c| c.as_raw() == b.as_raw());
        let mut at: Vec<RectF> = list.ops.iter().filter(|o| !empty(&o.bounds) && o.what.pictures().into_iter().flatten().any(of)).map(|o| o.bounds).collect();
        list.with_lenses(&mut at);
        let r = self.draw_list(gpu, scale, &list, parts_of(&at, scale, self.w, self.h));
        if r.is_ok() {
            *self.shown.borrow_mut() = Some((scale, list));
        }
        r
    }

    /// Make the parts `keys` of what is shown again (`f` draws each as it did when the list was
    /// made), and show what differs. None: not possible, the whole list is to be made.
    pub fn redo(&self, gpu: &Gpu, scale: f32, keys: &[u64], mut f: impl FnMut(&Dc, u64) -> R<()>) -> R<Option<Drawn>> {
        if self.whole.get().is_none() {
            return Ok(None);
        }
        let shown = self.shown.borrow_mut().take();
        let Some((_, mut list)) = shown.filter(|s| s.0 == scale) else {
            self.forget();
            return Ok(None);
        };
        // (Any requested part missing from the list: fall back to a full rebuild.)
        if !keys.iter().all(|k| list.parts.iter().any(|p| p.key == *k)) {
            *self.shown.borrow_mut() = Some((scale, list));
            return Ok(None);
        }
        let mut at = vec![];
        for k in keys {
            let Some(p) = list.parts.iter().position(|p| p.key == *k) else { continue };
            let Part { start, end, at: state, .. } = list.parts[p];
            // Replaying an enclosing or enclosed part changes ranges and recorded state that
            // belong to another part. Rebuild the whole list in that case.
            let overlaps = list.parts.iter().enumerate().any(|(i, q)| {
                i != p && ((q.start < end && start < q.end) || (start == q.start && end == q.end))
            });
            if end > list.ops.len() || start > end || overlaps {
                self.forget();
                return Ok(None);
            }
            let dc = Dc::recorder(&gpu.rdc, state);
            if let Err(e) = f(&dc, *k) {
                self.forget();
                return Err(e);
            }
            let rec = dc.rec.unwrap().into_inner();
            if !rec.parts.is_empty() {
                self.forget();
                return Ok(None);
            }
            let mut made = List { ops: rec.ops, parts: vec![] };
            made.finish();
            changes(&list.ops[start..end], &made.ops, &mut at);
            let n = made.ops.len();
            list.ops.splice(start..end, made.ops);
            list.parts[p].end = start + n;
            for (idx, q) in list.parts.iter_mut().enumerate() {
                if idx != p && (q.start > end || (q.start == end && idx > p)) {
                    q.start = q.start + n - (end - start);
                    q.end = q.end + n - (end - start);
                }
            }
        }
        list.finish();
        list.with_lenses(&mut at);
        let parts = parts_of(&at, scale, self.w, self.h);
        let r = self.draw_list(gpu, scale, &list, parts);
        if r.is_ok() {
            *self.shown.borrow_mut() = Some((scale, list));
        } else {
            self.forget();
        }
        r.map(Some)
    }

    fn draw_list(&self, gpu: &Gpu, scale: f32, list: &List, parts: Option<Vec<RECT>>) -> R<Drawn> {
        let Some(s) = &self.surface else { return Ok(Drawn::Nothing) };
        if !scale.is_finite() || scale <= 0.0 {
            return Ok(Drawn::Nothing);
        }
        // (Now and then all of it, whatever may have become of the parts drawn since.)
        let parts = parts.filter(|_| self.whole.get().is_some_and(|t| t.elapsed() < AFRESH));
        let drawn = match &parts {
            Some(p) if p.is_empty() => Drawn::Nothing,
            Some(p) => {
                for part in p {
                    let dip = RectF { left: part.left as f32 / scale, top: part.top as f32 / scale, right: part.right as f32 / scale, bottom: part.bottom as f32 / scale };
                    if let Err(e) = Self::draw_in(s, Some(part), scale, |dc, base| list.draw(dc, base, Some(&dip))) {
                        // (Some parts may be drawn and some not: all of it next time.)
                        self.forget();
                        return Err(e);
                    }
                }
                if let Some(vs) = &self.vsurf {
                    let occ = occupied_tiles(list, scale, self.w, self.h);
                    if self.trimmed.borrow().as_ref() != Some(&occ) {
                        let trim_arg = (!occ.is_empty()).then_some(occ.as_slice());
                        if unsafe { vs.Trim(trim_arg) }.is_ok() {
                            *self.trimmed.borrow_mut() = Some(occ);
                        }
                    }
                }
                Drawn::Parts(p.len())
            }
            None => {
                let r = if let Some(vs) = &self.vsurf {
                    let occ = occupied_tiles(list, scale, self.w, self.h);
                    let full = RECT { left: 0, top: 0, right: self.w as i32, bottom: self.h as i32 };
                    let all = self.w as i64 * self.h as i64;
                    let occ_area: i64 = occ.iter().map(area).sum();
                    let whole = occ_area * 5 >= all * 4 && self.w <= 4096 && self.h <= 4096;
                    let res = if whole {
                        Self::draw_in(s, Some(&full), scale, |dc, base| list.draw(dc, base, None))
                    } else {
                        // Keep the tiles we will paint again. Clearing them in draw_in erases old
                        // pixels without freeing and reallocating their backing textures.
                        let keep = (!occ.is_empty()).then_some(occ.as_slice());
                        unsafe { vs.Trim(keep) }.and_then(|_| {
                            for part in &occ {
                                let dip = RectF { left: part.left as f32 / scale, top: part.top as f32 / scale, right: part.right as f32 / scale, bottom: part.bottom as f32 / scale };
                                Self::draw_in(s, Some(part), scale, |dc, base| list.draw(dc, base, Some(&dip)))?;
                            }
                            Ok(())
                        })
                    };
                    if res.is_ok() {
                        *self.trimmed.borrow_mut() = Some(if whole { vec![full] } else { occ });
                    } else {
                        *self.trimmed.borrow_mut() = None;
                    }
                    res
                } else {
                    Self::draw_in(s, None, scale, |dc, base| list.draw(dc, base, None))
                };
                self.whole.set(r.is_ok().then(std::time::Instant::now));
                r?;
                Drawn::Whole
            }
        };
        if let Some(c) = &self.check {
            c.look(gpu, scale, list, parts.as_deref())?;
        }
        Ok(drawn)
    }

    /// Put the blurred glass of what it shows behind it, or (`on` false) take it away. (Cheap when it
    /// is as it was.) An error: there is none, and what asked for it shows as it is.
    pub fn glass(&self, gpu: &Gpu, on: bool) -> R<()> {
        let mut live = self.live.borrow_mut();
        if !on {
            if let Some(g) = live.take() {
                if let Err(e) = g.set(&[], 1.0, RectF::default()) {
                    return Err(e);
                }
            }
            return Ok(());
        }
        let shown = self.shown.borrow();
        let Some((scale, list)) = shown.as_ref() else { return Ok(()) };
        if !scale.is_finite() || *scale <= 0.0 {
            return Ok(());
        }
        let mut want = list.glasses();
        if live.is_none() {
            if want.is_empty() {
                return Ok(());
            }
            *live = Some(LiveGlass::new(gpu, self.hwnd)?);
        }
        // (Its window, in DIPs: no pane reaches past it.)
        let within = RectF { left: 0.0, top: 0.0, right: self.w as f32 / *scale, bottom: self.h as f32 / *scale };
        if let Some(g) = live.as_ref() {
            batch_icons(gpu, &mut want, *scale, &mut g.icon_batches.borrow_mut());
            if let Err(e) = g.set(&want, *scale, within) {
                *live = None;
                return Err(e);
            }
        }
        Ok(())
    }

    /// Whether the compositor puts glass behind what it shows.
    pub fn has_glass(&self) -> bool {
        self.live.borrow().is_some()
    }

    /// What the surface shows is not known any more: the next frame draws all of it.
    pub fn forget(&self) {
        self.whole.set(None);
        *self.shown.borrow_mut() = None;
        *self.trimmed.borrow_mut() = None;
    }

    /// Compare every frame's parts with all of it drawn anew (tests: slow), counting those that
    /// differ.
    pub fn check(&mut self, gpu: &Gpu) -> R<()> {
        self.check = Some(Check::new(gpu, self.w, self.h)?);
        self.forget();
        Ok(())
    }

    /// (Tests.) What it shows against `list`, all of the frame made anew: counted if it differs.
    pub fn check_list(&self, list: &List) {
        let at = self.differs(list);
        if let (Some(first), Some(c)) = (at.first(), &self.check) {
            c.wrong.set(c.wrong.get() + 1);
            log::error!("CHECK what was made again alone differs from the whole: {} of {} at {first:?}", at.len(), list.ops.len());
        }
    }

    /// (Tests.) Where what it shows differs from `list` (DIPs).
    pub fn differs(&self, list: &List) -> Vec<RectF> {
        let mut at = vec![];
        if let Some((_, now)) = self.shown.borrow().as_ref() {
            now.changes(list, &mut at);
        }
        at
    }

    /// (Frames compared, those that differed, the worst difference of a channel) since `check`.
    pub fn checked(&self) -> Option<(u32, u32, u32)> {
        self.check.as_ref().map(|c| (c.frames.get(), c.wrong.get(), c.worst.get()))
    }
}

/// A picture drawn as the surface is, part by part, next to one drawn whole each time.
pub(crate) struct Check {
    kept: Bitmap,
    w: u32,
    h: u32,
    frames: Cell<u32>,
    wrong: Cell<u32>,
    worst: Cell<u32>,
}

impl Check {
    fn new(gpu: &Gpu, w: u32, h: u32) -> R<Check> {
        Ok(Check { kept: gpu.offscreen(w, h, |_| Ok(()))?, w, h, frames: Cell::new(0), wrong: Cell::new(0), worst: Cell::new(0) })
    }

    fn onto(&self, gpu: &Gpu, target: &Bitmap, scale: f32, list: &List, part: Option<&RECT>) -> R<()> {
        unsafe {
            let dc = &gpu.rdc;
            dc.SetTarget(target);
            dc.BeginDraw();
            dc.SetTransform(&Matrix3x2::identity());
            if let Some(p) = part {
                dc.PushAxisAlignedClip(&rect(p.left as f32, p.top as f32, (p.right - p.left) as f32, (p.bottom - p.top) as f32), D2D1_ANTIALIAS_MODE_ALIASED);
            }
            let base = Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: 0.0, M32: 0.0 };
            dc.SetTransform(&base);
            dc.Clear(Some(&Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            let dip = part.map(|p| RectF { left: p.left as f32 / scale, top: p.top as f32 / scale, right: p.right as f32 / scale, bottom: p.bottom as f32 / scale });
            let r = list.draw(dc, &base, dip.as_ref());
            if part.is_some() {
                dc.PopAxisAlignedClip();
            }
            let e = dc.EndDraw(None, None);
            dc.SetTransform(&Matrix3x2::identity());
            dc.SetTarget(None);
            r?;
            e
        }
    }

    fn look(&self, gpu: &Gpu, scale: f32, list: &List, parts: Option<&[RECT]>) -> R<()> {
        match parts {
            None => self.onto(gpu, &self.kept, scale, list, None)?,
            Some(p) => {
                for r in p {
                    self.onto(gpu, &self.kept, scale, list, Some(r))?;
                }
            }
        }
        let whole = gpu.offscreen(self.w, self.h, |_| Ok(()))?;
        self.onto(gpu, &whole, scale, list, None)?;
        let (_, _, a) = gpu.pixels_of(&self.kept)?;
        let (_, _, b) = gpu.pixels_of(&whole)?;
        self.frames.set(self.frames.get() + 1);
        // (Drawn in another place of the target, the same arithmetic may round a last bit
        // otherwise: what can be seen is a real difference.)
        let (mut worst, mut n, mut l, mut t, mut r, mut bt) = (0u32, 0u32, u32::MAX, u32::MAX, 0u32, 0u32);
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            let d = x.abs_diff(*y) as u32;
            if d > 8 {
                let p = i as u32 / 4;
                let (px, py) = (p % self.w, p / self.w);
                worst = worst.max(d);
                n += 1;
                (l, t, r, bt) = (l.min(px), t.min(py), r.max(px), bt.max(py));
            }
        }
        if n > 0 {
            self.wrong.set(self.wrong.get() + 1);
            self.worst.set(self.worst.get().max(worst));
            if self.wrong.get() <= 20 {
                log::error!("CHECK frame {} differs: {n} values in ({l},{t})-({r},{bt}), worst {worst}; drew {:?}", self.frames.get(), parts.map(|p| p.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect::<Vec<_>>()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_is_a_hole_in_what_was_drawn() {
        let gpu = warp();
        let l = List::new(&gpu.rdc, 64.0, 48.0, |dc| {
            dc.fill(Shape::Rect(rect(0.0, 0.0, 64.0, 48.0)), c(200, 0, 0, 1.0))?;
            dc.glass(rect(8.0, 8.0, 32.0, 24.0), 6.0, 20.0)?;
            // (What comes after it is over it.)
            dc.fill(Shape::Rect(rect(16.0, 16.0, 4.0, 4.0)), c(0, 255, 0, 0.5))
        })
        .unwrap();
        for scale in [1.0f32, 1.5, 2.0] {
            let (w, h) = ((64.0 * scale) as u32, (48.0 * scale) as u32);
            let px = l.pixels(&gpu, scale, w, h).unwrap();
            let at = |x: f32, y: f32| {
                let i = (((y * scale) as u32 * w + (x * scale) as u32) * 4) as usize;
                [px[i], px[i + 1], px[i + 2], px[i + 3]]
            };
            assert_eq!(at(4.0, 4.0), [0, 0, 200, 255]);
            assert_eq!(at(30.0, 20.0), [0, 0, 0, 0]);
            assert_eq!(at(18.0, 18.0), [0, 128, 0, 128]);
            // Its corners are round.
            assert_eq!(at(8.5, 8.5), [0, 0, 200, 255]);
            assert_eq!(at(39.0, 31.0), [0, 0, 200, 255]);
        }
        // Drawn in parts as drawn whole: a part through its middle.
        let base = Matrix3x2::identity();
        let part = rect(20.0, 0.0, 20.0, 48.0);
        let some = gpu
            .render_pixels(64, 48, 1.0, (0.0, 0.0), |dc| {
                unsafe { dc.d2d().PushAxisAlignedClip(&part, D2D1_ANTIALIAS_MODE_ALIASED) };
                let r = l.draw(dc.d2d(), &base, Some(&part));
                unsafe { dc.d2d().PopAxisAlignedClip() };
                r
            })
            .unwrap();
        let all = l.pixels(&gpu, 1.0, 64, 48).unwrap();
        for y in 0..48 {
            for x in 20..40 {
                let i = y * 64 * 4 + x * 4;
                assert_eq!(some[i..i + 4], all[i..i + 4], "{x},{y}");
            }
        }
    }

    #[test]
    fn icon_glass_keeps_its_mask_and_does_not_clear_the_desktop() {
        let gpu = warp();
        let mask = gpu.offscreen(8, 8, |_| Ok(())).unwrap();
        let list = List::new(&gpu.rdc, 80.0, 60.0, |dc| {
            dc.fill(Shape::Rect(rect(0.0, 0.0, 80.0, 60.0)), c(200, 0, 0, 1.0))?;
            dc.push_layer(Layer { bounds: rect(0.0, 0.0, 60.0, 60.0), opacity: 0.5, mask: None, fade: None })?;
            dc.moved(&Matrix3x2::translation(5.0, 6.0), || {
                dc.icon_glass(&mask, rect(10.0, 8.0, 32.0, 32.0), 5.0, 0.6)
            })?;
            dc.icon_glass(&mask, rect(1.0, 2.0, 8.0, 8.0), 5.0, 0.0)?;
            dc.pop_layer();
            Ok(())
        }).unwrap();
        let panes = list.glasses();
        assert_eq!(panes.len(), 2);
        assert_eq!(panes[1].opacity, 0.0);
        assert_eq!(panes[0].r, rect(15.0, 14.0, 32.0, 32.0));
        assert_eq!(panes[0].opacity, 0.3);
        let px = list.pixels(&gpu, 1.0, 80, 60).unwrap();
        assert!(px.chunks_exact(4).all(|p| p == [0, 0, 200, 255]));
        assert_eq!(panes[0].mask.as_ref(), Some(&mask));
    }

    #[test]
    fn shared_blur_keeps_icon_alpha_and_clear_gaps() {
        let gpu = warp();
        let mask = gpu.offscreen(8, 8, |dc| dc.fill(Shape::Rect(rect(2.0, 0.0, 4.0, 8.0)), c(120, 0, 0, 0.5))).unwrap();
        let pane = |x| Glass { mask: Some(mask.clone()), r: rect(x, 0.0, 8.0, 8.0), clip: rect(1.0, 0.0, 40.0, 10.0), rad: 0.0, blur: 5.0, material: None, opacity: 0.8 };
        let mut cache = vec![];
        let mut icons = vec![pane(0.0), pane(12.0), pane(24.0)];
        batch_icons(&gpu, &mut icons, 1.0, &mut cache);
        assert_eq!(icons.len(), 1);
        let shared = icons[0].mask.as_ref().unwrap();
        let (w, h, px) = gpu.pixels_of(shared).unwrap();
        assert_eq!((w, h), (32, 8));
        for (i, p) in px.chunks_exact(4).enumerate() {
            assert_eq!(p[3], if (2..6).contains(&(i % 32 % 12)) { 128 } else { 0 });
        }
        let mut moved = vec![pane(1.0), pane(13.0), pane(25.0)];
        moved.iter_mut().for_each(|g| g.opacity = 0.4);
        batch_icons(&gpu, &mut moved, 1.0, &mut cache);
        assert_eq!(moved[0].mask.as_ref(), Some(shared));
        assert_eq!(moved[0].opacity, 0.4);
        assert_eq!(moved[0].clip, pane(0.0).clip);
        let mut scaled = vec![pane(0.0), pane(12.0)];
        batch_icons(&gpu, &mut scaled, 1.25, &mut cache);
        assert_eq!(gpu.pixels_of(scaled[0].mask.as_ref().unwrap()).unwrap().0, 25);
        for other in [pane(4.0), pane(1200.0), Glass { opacity: 0.0, ..pane(12.0) },
            Glass { clip: rect(4.0, 0.0, 16.0, 8.0), ..pane(12.0) }, Glass { mask: None, ..pane(12.0) }] {
            let mut split = vec![pane(0.0), other];
            batch_icons(&gpu, &mut split, 1.0, &mut cache);
            assert_eq!(split.len(), 2);
            assert!(cache.is_empty());
        }
    }

    #[test]
    fn local_icon_fades_reuse_other_groups() {
        let gpu = warp();
        let original: Vec<_> = (0..126).map(|i| Glass {
            mask: Some(gpu.offscreen(8, 8, |_| Ok(())).unwrap()),
            r: rect((i % 14) as f32 * 36.0, (i / 14) as f32 * 36.0, 32.0, 32.0),
            clip: rect(0.0, 0.0, 600.0, 600.0), rad: 0.0, blur: 5.0, material: None, opacity: 0.8,
        }).collect();
        let mut cache = vec![];
        batch_icons(&gpu, &mut original.clone(), 1.0, &mut cache);
        assert_eq!(cache.len(), 4);
        let tail: Vec<_> = cache[1..].iter().map(|b| b.mask.clone()).collect();
        for index in [0, 16, 31] {
            let mut panes = original.clone();
            panes[index].opacity = 0.35;
            batch_icons(&gpu, &mut panes, 1.0, &mut cache);
            assert!(tail.iter().all(|m| cache.iter().any(|b| &b.mask == m)));
            assert_eq!(panes.iter().filter(|g| g.opacity == 0.35).count(), 1);
        }
    }

    #[test]
    fn glass_knows_where_it_is() {
        let gpu = warp();
        let l = List::new(&gpu.rdc, 400.0, 300.0, |dc| {
            // (No blur: only a hole.)
            dc.glass(rect(0.0, 0.0, 10.0, 10.0), 0.0, 0.0)?;
            dc.glass(rect(10.0, 20.0, 100.0, 50.0), 8.0, 24.0)?;
            dc.moved(&(Matrix3x2::scale(2.0, 2.0) * Matrix3x2::translation(5.0, 6.0)), || {
                dc.push_clip(rect(0.0, 0.0, 30.0, 30.0));
                dc.push_layer(Layer { bounds: rect(-1000.0, -1000.0, 2000.0, 2000.0), opacity: 0.5, mask: None, fade: None })?;
                dc.glass(rect(10.0, 10.0, 40.0, 40.0), 3.0, 24.0)?;
                dc.pop_layer();
                // (Clipped away.)
                dc.glass(rect(40.0, 40.0, 10.0, 10.0), 3.0, 24.0)?;
                dc.pop_clip();
                Ok(())
            })?;
            dc.glass(rect(1.0, 2.0, 3.0, 4.0), 0.0, 5.0)
        })
        .unwrap();
        let g = l.glasses();
        assert_eq!(g.len(), 3);
        assert_eq!((g[0].r, g[0].rad, g[0].blur, g[0].opacity), (rect(10.0, 20.0, 100.0, 50.0), 8.0, 24.0, 1.0));
        assert_eq!((g[1].r, g[1].rad, g[1].opacity), (rect(25.0, 26.0, 80.0, 80.0), 6.0, 0.5));
        assert_eq!(g[1].clip, rect(5.0, 6.0, 60.0, 60.0));
        assert_eq!((g[2].r, g[2].opacity), (rect(1.0, 2.0, 3.0, 4.0), 1.0));
        // Another blur: not drawn otherwise.
        let of = |blur: f32| List::new(&gpu.rdc, 400.0, 300.0, |dc| dc.glass(rect(0.0, 0.0, 10.0, 10.0), 2.0, blur)).unwrap();
        assert_eq!(diff(&of(5.0), &of(9.0)), vec![]);
        assert_eq!(of(5.0).glasses().len(), 1);
    }

    /// `parts_of` as it was first written, every cost worked out again in each round.
    fn parts_the_long_way(v: &[RECT]) -> Vec<RECT> {
        let mut v = v.to_vec();
        loop {
            let mut best: Option<(i64, usize, usize)> = None;
            for i in 0..v.len() {
                for j in i + 1..v.len() {
                    let meets = v[i].left < v[j].right && v[j].left < v[i].right && v[i].top < v[j].bottom && v[j].top < v[i].bottom;
                    let more = if meets { i64::MIN } else { area(&around(&v[i], &v[j])) - area(&v[i]) - area(&v[j]) - PART_COST };
                    if best.is_none_or(|(b, ..)| more < b) {
                        best = Some((more, i, j));
                    }
                }
            }
            match best {
                Some((more, i, j)) if more < 0 || v.len() > MAX_PARTS => {
                    v[i] = around(&v[i], &v[j]);
                    v.swap_remove(j);
                }
                _ => return v,
            }
        }
    }

    #[test]
    fn parts_are_joined_as_when_every_cost_is_worked_out_again() {
        let mut s = 7u64;
        let mut rnd = |n: u64| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) % n
        };
        for _ in 0..3000 {
            let n = rnd(MANY as u64 + 1) as usize;
            let big = [30, 200, 600][rnd(3) as usize];
            let at: Vec<RECT> = (0..n)
                .map(|_| {
                    let (l, t) = (rnd(4000) as i32, rnd(3000) as i32);
                    RECT { left: l, top: t, right: l + 1 + rnd(big) as i32, bottom: t + 1 + rnd(big) as i32 }
                })
                .collect();
            let f: Vec<RectF> = at.iter().map(|r| rect(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32)).collect();
            // (A surface so large that no part is most of it.)
            let long = parts_the_long_way(&at);
            if let Some(v) = parts_of(&f, 1.0, 10_000, 10_000) {
                assert_eq!(v.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect::<Vec<_>>(), long.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn a_shadow_kept_as_its_darkness_looks_as_a_picture_of_it() {
        let gpu = warp();
        let tf = gpu.text_format("Segoe UI", 12.0, false).unwrap();
        let l = gpu.label(&tf, "Budget plan for the next quarter", 71.0, 16.0, 2, true).unwrap();
        for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
            let s = gpu.shadowed_labels(&[(l.clone(), 71.0, 32.0)], scale).unwrap().remove(0);
            let sz = unsafe { s.bmp.GetPixelSize() };
            let picture = gpu
                .offscreen(sz.width, sz.height, |dc| unsafe {
                    let b = brush(dc.d2d(), c(0, 0, 0, 1.0))?;
                    dc.d2d().SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                    dc.d2d().FillOpacityMask(&s.bmp, &b, None, None);
                    dc.d2d().SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    Ok(())
                })
                .unwrap();
            for (x, y) in [(20.0f32, 20.0f32), (20.3, 20.6), (21.5, 20.25)] {
                let m = crate::LABEL_MARGIN;
                let dst = rect(x - m, y - m, (s.src.right - s.src.left) / scale, (s.src.bottom - s.src.top) / scale);
                let made = |as_picture: bool| {
                    let l = List::new(&gpu.rdc, 120.0, 80.0, |dc| {
                        dc.fill(Shape::Rect(rect(0.0, 0.0, 120.0, 80.0)), c(255, 255, 255, 1.0))?;
                        if as_picture {
                            dc.bitmap(&picture, dst, Some(s.src), 0.9);
                            Ok(())
                        } else {
                            crate::draw_shadow_color(dc, &s, x, y, scale, c(0, 0, 0, 0.9))
                        }
                    });
                    l.unwrap().pixels(&gpu, scale, (120.0 * scale) as u32, (80.0 * scale) as u32).unwrap()
                };
                let (a, b) = (made(true), made(false));
                let worst = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                println!("scale {scale} at {x},{y}: worst {worst}, darkest {}", b.iter().min().unwrap());
                assert!(*b.iter().min().unwrap() < 100, "it is there");
                assert!(worst <= 4, "scale {scale} at {x},{y}: {worst}");
            }
        }
    }

    /// Windows' software device: the same pixels on any PC.
    fn warp() -> Gpu {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut dev: Option<ID3D11Device> = None;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None).unwrap();
            Gpu::with_device(dev.unwrap(), crate::Factories::new().unwrap()).unwrap()
        }
    }

    fn c(r: u8, g: u8, b: u8, a: f32) -> Color {
        rgba(r, g, b, a)
    }

    /// The changes between two lists, as whole numbers, sorted.
    fn diff(a: &List, b: &List) -> Vec<(i32, i32, i32, i32)> {
        let mut v = vec![];
        a.changes(b, &mut v);
        let mut v: Vec<_> = v.iter().map(|r| (r.left.round() as i32, r.top.round() as i32, r.right.round() as i32, r.bottom.round() as i32)).collect();
        v.sort();
        v.dedup();
        v
    }

    #[test]
    fn only_what_changed_is_found() {
        let gpu = warp();
        let scene = |color: Color, extra: bool| {
            List::new(&gpu.rdc, 400.0, 400.0, |dc| {
                dc.fill(Shape::Rect(rect(0.0, 0.0, 400.0, 400.0)), c(10, 20, 30, 1.0))?;
                dc.fill(Shape::Rect(rect(50.0, 50.0, 20.0, 20.0)), color)?;
                if extra {
                    dc.fill(Shape::Round(rect(200.0, 200.0, 30.0, 30.0), 4.0), c(1, 2, 3, 0.5))?;
                }
                dc.fill(Shape::Rect(rect(100.0, 100.0, 20.0, 20.0)), c(9, 9, 9, 1.0))
            })
            .unwrap()
        };
        let a = scene(c(255, 0, 0, 1.0), false);
        assert!(diff(&a, &scene(c(255, 0, 0, 1.0), false)).is_empty());
        assert_eq!(diff(&a, &scene(c(0, 255, 0, 1.0), false)), vec![(49, 49, 72, 72)]);
        assert_eq!(diff(&a, &scene(c(255, 0, 0, 1.0), true)), vec![(199, 199, 232, 232)]);
        assert_eq!(diff(&scene(c(255, 0, 0, 1.0), true), &a), vec![(199, 199, 232, 232)]);
    }

    #[test]
    fn a_new_order_is_a_change() {
        let gpu = warp();
        let scene = |flip: bool| {
            List::new(&gpu.rdc, 400.0, 400.0, |dc| {
                let a = |dc: &Dc| dc.fill(Shape::Rect(rect(10.0, 10.0, 50.0, 50.0)), c(255, 0, 0, 1.0));
                let b = |dc: &Dc| dc.fill(Shape::Rect(rect(30.0, 30.0, 50.0, 50.0)), c(0, 255, 0, 1.0));
                if flip {
                    b(dc)?;
                    a(dc)
                } else {
                    a(dc)?;
                    b(dc)
                }
            })
            .unwrap()
        };
        assert!(diff(&scene(false), &scene(false)).is_empty());
        // (One of the two is enough: both are drawn again where it is.)
        assert_eq!(diff(&scene(false), &scene(true)).len(), 1);
    }

    #[test]
    fn a_clip_or_layer_around_it_is_a_change() {
        let gpu = warp();
        let scene = |opacity: f32, clip: f32, both_inside: bool| {
            List::new(&gpu.rdc, 400.0, 400.0, |dc| {
                push_layer(dc, rect(0.0, 0.0, 400.0, 400.0), opacity)?;
                dc.fill(Shape::Rect(rect(10.0, 10.0, 20.0, 20.0)), c(255, 0, 0, 1.0))?;
                if !both_inside {
                    pop_layer(dc);
                }
                dc.fill(Shape::Rect(rect(60.0, 10.0, 20.0, 20.0)), c(255, 0, 0, 1.0))?;
                if both_inside {
                    pop_layer(dc);
                }
                push_clip(dc, rect(100.0, 100.0, clip, clip));
                dc.fill(Shape::Rect(rect(100.0, 100.0, 80.0, 80.0)), c(0, 0, 255, 1.0))?;
                pop_clip(dc);
                Ok(())
            })
            .unwrap()
        };
        let a = scene(0.5, 50.0, false);
        // A layer's opacity: what is in it, not all the layer could hold.
        assert_eq!(diff(&a, &scene(0.6, 50.0, false)), vec![(9, 9, 32, 32)]);
        // A clip: what shows through either.
        let d = diff(&a, &scene(0.5, 60.0, false));
        assert!(d.contains(&(99, 99, 152, 152)) && d.contains(&(99, 99, 162, 162)), "{d:?}");
        // Moved into the layer: itself.
        let d = diff(&a, &scene(0.5, 50.0, true));
        assert!(d.contains(&(59, 9, 82, 32)), "{d:?}");
    }

    #[test]
    fn what_is_out_of_sight_is_not_kept() {
        let gpu = warp();
        let l = List::new(&gpu.rdc, 400.0, 400.0, |dc| {
                push_clip(dc, rect(0.0, 0.0, 100.0, 100.0));
                dc.fill(Shape::Rect(rect(200.0, 200.0, 10.0, 10.0)), c(1, 1, 1, 1.0))?;
                pop_clip(dc);
                dc.fill(Shape::Rect(rect(500.0, 0.0, 10.0, 10.0)), c(1, 1, 1, 1.0))?;
                dc.fill(Shape::Rect(rect(0.0, 0.0, 10.0, 10.0)), c(1, 1, 1, 0.0))
            })
            .unwrap();
        assert_eq!(l.ops.len(), 0);
    }

    #[test]
    fn the_longest_run_in_order() {
        assert_eq!(in_order(&[0, 1, 2]), vec![true, true, true]);
        assert_eq!(in_order(&[5, 0, 1, 2]), vec![false, true, true, true]);
        assert_eq!(in_order(&[1, 2, 3, 0]), vec![true, true, true, false]);
        assert_eq!(in_order(&[3, 2, 1]).iter().filter(|k| **k).count(), 1);
        assert!(in_order(&[]).is_empty());
    }

    fn px(v: Vec<RECT>) -> Vec<(i32, i32, i32, i32)> {
        let mut v: Vec<_> = v.into_iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect();
        v.sort();
        v
    }

    #[test]
    fn parts_are_whole_pixels_on_the_surface() {
        assert_eq!(px(parts_of(&[rect(10.3, 20.7, 5.0, 5.0)], 1.5, 1000, 1000).unwrap()), vec![(15, 31, 23, 39)]);
        // Off the surface: cut to it, or none.
        assert_eq!(px(parts_of(&[rect(-50.0, -50.0, 60.0, 60.0)], 1.0, 1000, 1000).unwrap()), vec![(0, 0, 10, 10)]);
        assert!(parts_of(&[rect(2000.0, 0.0, 10.0, 10.0)], 1.0, 1000, 1000).unwrap().is_empty());
        // Nearly all of it: whole.
        assert!(parts_of(&[rect(0.0, 0.0, 990.0, 990.0)], 1.0, 1000, 1000).is_none());
    }

    #[test]
    fn parts_never_overlap_and_are_few() {
        // The third overlaps only what the first two make together.
        let r = [rect(0.0, 0.0, 20.0, 20.0), rect(1800.0, 1800.0, 10.0, 10.0), rect(10.0, 10.0, 1795.0, 1795.0)];
        assert_eq!(px(parts_of(&r, 1.0, 4000, 4000).unwrap()), vec![(0, 0, 1810, 1810)]);
        // Far apart: each its own.
        let r = [rect(0.0, 0.0, 20.0, 20.0), rect(1500.0, 1500.0, 20.0, 20.0)];
        assert_eq!(parts_of(&r, 1.0, 2000, 2000).unwrap().len(), 2);
        for n in [3usize, 40, 60, 900] {
            let v: Vec<RectF> = (0..n).map(|i| rect(((i * 7919) % 2500) as f32, ((i * 104_729) % 1400) as f32, 12.0, 12.0)).collect();
            let Some(p) = parts_of(&v, 1.0, 2560, 1440) else { continue };
            assert!(p.len() <= MAX_PARTS, "{n}: {}", p.len());
            for (i, a) in p.iter().enumerate() {
                for b in &p[i + 1..] {
                    assert!(!(a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom), "{n}: {a:?} {b:?}");
                }
            }
            for r in &v {
                assert!(p.iter().any(|p| p.left as f32 <= r.left && p.top as f32 <= r.top && p.right as f32 >= r.right.min(2560.0) && p.bottom as f32 >= r.bottom.min(1440.0)), "{n}: {r:?} in none");
            }
        }
    }

    /// Random scenes, each a few changes from the last: drawn part by part, they are what they are
    /// drawn whole.
    #[test]
    fn parts_drawn_again_are_as_drawn_whole() {
        let gpu = warp();
        let (w, h) = (420u32, 300u32);
        let tf = gpu.text_format("Segoe UI", 12.0, false).unwrap();
        let check = Check::new(&gpu, w, h).unwrap();
        let pic = gpu.offscreen(32, 32, |dc| unsafe {
            dc.d2d().Clear(Some(&c(200, 80, 20, 0.7)));
            Ok(())
        }).unwrap();
        #[derive(Clone, Copy)]
        struct Thing {
            kind: u32,
            x: f32,
            y: f32,
            s: f32,
            a: f32,
            hue: u8,
        }
        let mut seed = 0x1234_5678u32;
        let mut rnd = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        let thing = |rnd: &mut dyn FnMut(u32) -> u32| Thing { kind: rnd(10), x: rnd(400) as f32 - 10.0 + rnd(4) as f32 * 0.25, y: rnd(280) as f32 - 10.0, s: 8.0 + rnd(60) as f32, a: 0.2 + rnd(8) as f32 * 0.1, hue: rnd(255) as u8 };
        let mut things: Vec<Thing> = (0..40).map(|_| thing(&mut rnd)).collect();
        for scale in [1.0f32, 1.5] {
            let mut shown: Option<List> = None;
            for frame in 0..60 {
                for _ in 0..rnd(4) {
                    let i = rnd(things.len() as u32) as usize;
                    match rnd(4) {
                        0 => things[i] = thing(&mut rnd),
                        1 => {
                            let t = things.remove(i);
                            things.push(t);
                        }
                        2 => things[i].a = 0.2 + rnd(8) as f32 * 0.1,
                        _ => things[i].x += 3.0,
                    }
                }
                let list = List::new(&gpu.rdc, w as f32 / scale, h as f32 / scale, |dc| {
                        dc.fill(Shape::Rect(rect(0.0, 0.0, 420.0, 300.0)), c(20, 30, 40, 1.0))?;
                        for (n, t) in things.iter().enumerate() {
                            let r0 = rect(t.x, t.y, t.s, t.s * 0.7);
                            let col = c(t.hue, 255 - t.hue, 90, t.a);
                            match t.kind {
                                0 => fill_round(dc, r0, 5.0, col)?,
                                1 => stroke_round(dc, r0, 4.0, col, 1.5)?,
                                2 => draw_bitmap(dc, &pic, r0, t.a),
                                3 => {
                                    let l = gpu.label(&tf, &format!("Label {n} {}", t.hue), 60.0, 16.0, 2, true)?;
                                    draw_text_cleartype(dc, &l, t.x, t.y, col)?;
                                }
                                4 => {
                                    push_layer(dc, r0, t.a)?;
                                    fill_round(dc, r0, 3.0, c(255, 255, 255, 1.0))?;
                                    fill_round(dc, rect(t.x + 6.0, t.y + 6.0, t.s, t.s), 3.0, c(0, 0, 0, 1.0))?;
                                    pop_layer(dc);
                                }
                                5 => {
                                    push_clip(dc, r0);
                                    fill_round(dc, rect(t.x - 5.0, t.y - 5.0, t.s, t.s), 9.0, col)?;
                                    pop_clip(dc);
                                }
                                6 => dc.fill(Shape::Circle(t.x, t.y, t.s * 0.5), Paint::radial(t.x, t.y, t.s * 0.5, 0.0, 0.0, &[(0.0, col), (1.0, c(0, 0, 0, 0.0))]))?,
                                7 => dc.fill(Shape::Round(r0, 6.0), Paint::Bitmap { b: pic.clone(), m: Matrix3x2 { M11: 2.0, M12: 0.0, M21: 0.0, M22: 2.0, M31: 7.0, M32: 3.0 }, alpha: t.a, cubic: false })?,
                                8 => {
                                    push_layer(dc, rect(0.0, 0.0, 420.0, 300.0), t.a)?;
                                    push_clip(dc, r0);
                                    fill_round(dc, rect(t.x - 5.0, t.y - 5.0, t.s, t.s), 9.0, col)?;
                                    pop_clip(dc);
                                    pop_layer(dc);
                                }
                                _ => scaled(dc, t.x, t.y, 1.2, || dc.stroke(Shape::Line(t.x, t.y, t.x + t.s, t.y + 9.0), col, 2.5, None))?,
                            }
                        }
                        Ok(())
                    })
                    .unwrap();
                let parts = shown.as_ref().and_then(|o| {
                    let mut at = vec![];
                    o.changes(&list, &mut at);
                    parts_of(&at, scale, w, h)
                });
                check.look(&gpu, scale, &list, parts.as_deref()).unwrap();
                assert_eq!(check.wrong.get(), 0, "scale {scale}, frame {frame}: {parts:?}");
                shown = Some(list);
            }
        }
    }

    #[test]
    fn a_lens_bends_what_is_drawn_under_it() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let (w, h) = (240u32, 100u32);
        // Stripes, and nothing below them.
        let scene = |lift: f32, thumb: bool| {
            List::new(&gpu.rdc, w as f32, h as f32, |dc| {
                fill_rect(dc, rect(0.0, 0.0, 240.0, 60.0), rgba(30, 60, 90, 1.0))?;
                (0..24).try_for_each(|i| fill_rect(dc, rect(i as f32 * 10.0, 0.0, 4.0, 60.0), rgba(200, 180, 60, 1.0)))?;
                dc.lens(&gpu, rect(40.0, 20.0, 120.0, 60.0), 30.0, LensLook { lift, thumb, light: false })
            })
            .unwrap()
        };
        let px = |l: &List| l.pixels(&gpu, 1.0, w, h).unwrap();
        let at = |p: &[u8], x: usize, y: usize| -> [i32; 4] { std::array::from_fn(|c| p[(y * w as usize + x) * 4 + c] as i32) };
        let (plain, gone) = (px(&scene(0.0, false)), px(&scene(0.002, false)));
        assert_eq!(plain, gone);
        for thumb in [false, true] {
            let bent = px(&scene(1.0, thumb));
            let far = |a: [i32; 4], b: [i32; 4]| (0..4).map(|c| (a[c] - b[c]).abs()).max().unwrap();
            // Beside it, farther than its shadow.
            assert!((0..h as usize).all(|y| (0..26).chain(176..240).all(|x| at(&bent, x, y) == at(&plain, x, y))));
            // In the middle it is as it was (a thumb is a little white), at the ends it is another picture.
            assert!((90..110).all(|x| far(at(&bent, x, 40), at(&plain, x, 40)) < if thumb { 30 } else { 6 }), "{thumb}: {:?}", (84..116).map(|x| (at(&bent, x, 40), at(&plain, x, 40))).collect::<Vec<_>>());
            assert!((42..56).filter(|x| far(at(&bent, *x, 45), at(&plain, *x, 45)) > 30).count() >= 3, "{thumb}: {:?}", (40..58).map(|x| (at(&bent, x, 45), at(&plain, x, 45))).collect::<Vec<_>>());
            // Below the stripes there is nothing: only its light and its shadow.
            assert!((90..110).all(|x| at(&bent, x, 70)[3] < 30), "{:?}", at(&bent, 100, 70));
            // Half as strong, it is between.
            assert_ne!(px(&scene(0.5, thumb)), bent);
        }
        // A part of it that is drawn again: the same as all of it.
        let l = scene(1.0, false);
        let mut at = vec![rect(100.0, 30.0, 4.0, 4.0)];
        l.with_lenses(&mut at);
        assert_eq!(at.len(), 2);
        assert!(at[1].left <= 28.0 && at[1].right >= 172.0);
        let part = l.pixels_rect(&gpu, 1.0, 26, 6, 150, 88).unwrap();
        let whole = px(&l);
        assert!((0..88usize).all(|y| (0..150usize).all(|x| (0..4).all(|c| part[(y * 150 + x) * 4 + c].abs_diff(whole[((y + 6) * 240 + x + 26) * 4 + c]) <= 2))));
    }

    #[test]
    fn unclosed_clip_does_not_loop_and_empty_clipped_part_stays_in_bounds() {
        let gpu = warp();
        let l = List::new(&gpu.rdc, 64.0, 64.0, |dc| {
            push_clip(dc, rect(0.0, 0.0, 32.0, 32.0));
            fill_rect(dc, rect(4.0, 4.0, 8.0, 8.0), c(255, 0, 0, 1.0))?;
            // Intentionally omit pop_clip.
            Ok(())
        })
        .unwrap();
        let check = Check::new(&gpu, 64, 64).unwrap();
        // Whole frame, then partial draw outside the clip bounds (which used to jump backwards to i = 1 forever).
        check.look(&gpu, 1.0, &l, None).unwrap();
        check.look(&gpu, 1.0, &l, Some(&[RECT { left: 40, top: 40, right: 60, bottom: 60 }])).unwrap();
        assert_eq!(check.wrong.get(), 0);

        // An empty part inside a clip must not have its Clip popped out from under it.
        let l2 = List::new(&gpu.rdc, 64.0, 64.0, |dc| {
            push_clip(dc, rect(0.0, 0.0, 32.0, 32.0));
            dc.part(1, || -> R<()> {
                fill_rect(dc, rect(40.0, 40.0, 8.0, 8.0), c(0, 255, 0, 1.0))
            })?;
            pop_clip(dc);
            Ok(())
        })
        .unwrap();
        assert_eq!(l2.parts.len(), 1);
        assert!(l2.parts[0].end <= l2.ops.len());
    }
}
