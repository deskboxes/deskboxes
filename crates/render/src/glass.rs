//! Glass over a moving wallpaper: what is behind a window, blurred by the compositor (each frame the
//! wallpaper has, without this program drawing any). A pane lies under the window's own surface for
//! each `Glass` its list has, where the surface has a hole.
//!
//! Windows.UI.Composition's backdrop brush takes what the window's top-level window shows below the
//! pane: for a layered child of Explorer's desktop, the wallpaper and what is put over it. Made only
//! where a wallpaper moves.

use super::*;
use liquid::{Shade, Was};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::core::{implement, GUID, HRESULT};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::Effects::*;
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::FreeLibrary;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::WinRT::Composition::{ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::Graphics::Direct2D::*;
use windows::Win32::System::WinRT::{DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;

enum Prop {
    Float(f32),
    Number(u32),
    Flag(bool),
    Floats(Vec<f32>),
    Color([f32; 4]),
}

/// One of Direct2D's effects, as the compositor takes one.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    /// (No two in a graph may have the same.)
    name: HSTRING,
    id: GUID,
    props: Vec<Prop>,
    from: Vec<IGraphicsEffectSource>,
}

/// The effects of one brush, one made from the others.
#[derive(Default)]
struct Graph(std::cell::Cell<u32>);

impl Graph {
    fn effect(&self, id: GUID, props: Vec<Prop>, from: Vec<IGraphicsEffectSource>) -> IGraphicsEffectSource {
        self.0.set(self.0.get() + 1);
        Effect { name: format!("e{}", self.0.get()).into(), id, props, from }.into()
    }

    fn blur(&self, of: IGraphicsEffectSource, sigma: f32) -> IGraphicsEffectSource {
        self.effect(CLSID_D2D1GaussianBlur, vec![Prop::Float(sigma), Prop::Number(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32), Prop::Number(D2D1_BORDER_MODE_HARD.0 as u32)], vec![of])
    }

    /// `m` over `behind`, blurred already (`material.rs` says how).
    fn material(&self, m: &Material, behind: IGraphicsEffectSource) -> IGraphicsEffectSource {
        let c = m.color();
        let tint = |a: f32| {
            let flood = self.effect(CLSID_D2D1Flood, vec![Prop::Color([c.r, c.g, c.b, 1.0])], vec![]);
            self.effect(CLSID_D2D1Opacity, vec![Prop::Float(a)], vec![flood])
        };
        let on = |mode: u32, under, over| self.effect(CLSID_D2D1Blend, vec![Prop::Number(mode)], vec![under, over]);
        let (color, brightness) = m.strengths();
        on(material::COMP_BLEND_COLOR, on(material::COMP_BLEND_BRIGHTNESS, behind, tint(brightness)), tint(color))
    }

    fn matrix(&self, rows: [[f32; 4]; 3], of: IGraphicsEffectSource) -> IGraphicsEffectSource {
        // (Direct2D has a row for each channel that goes in, a column for each that comes out.)
        let mut m = vec![0.0; 20];
        for (out, r) in rows.iter().enumerate() {
            for (from, v) in [r[0], r[1], r[2]].into_iter().enumerate() {
                m[from * 4 + out] = v;
            }
            m[16 + out] = r[3];
        }
        m[15] = 1.0;
        self.effect(CLSID_D2D1ColorMatrix, vec![Prop::Floats(m), Prop::Number(D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED.0 as u32), Prop::Flag(false)], vec![of])
    }

    /// `noise`, side by side without end, faintly over `under`.
    fn noisy(&self, under: IGraphicsEffectSource, noise: IGraphicsEffectSource) -> IGraphicsEffectSource {
        let wrap = || Prop::Number(D2D1_BORDER_EDGE_MODE_WRAP.0 as u32);
        let all = self.effect(CLSID_D2D1Border, vec![wrap(), wrap()], vec![noise]);
        let faint = self.effect(CLSID_D2D1Opacity, vec![Prop::Float(material::NOISE)], vec![all]);
        self.effect(CLSID_D2D1Composite, vec![Prop::Number(D2D1_COMPOSITE_MODE_SOURCE_OVER.0 as u32)], vec![under, faint])
    }
}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> R<HSTRING> {
        Ok(self.name.clone())
    }
    fn SetName(&self, _: &HSTRING) -> R<()> {
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> R<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> R<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> R<u32> {
        Ok(self.props.len() as u32)
    }
    fn GetProperty(&self, i: u32) -> R<IPropertyValue> {
        match self.props.get(i as usize).ok_or(E_BOUNDS)? {
            Prop::Float(v) => PropertyValue::CreateSingle(*v)?.cast(),
            Prop::Number(v) => PropertyValue::CreateUInt32(*v)?.cast(),
            Prop::Flag(v) => PropertyValue::CreateBoolean(*v)?.cast(),
            Prop::Floats(v) => PropertyValue::CreateSingleArray(v)?.cast(),
            Prop::Color(v) => PropertyValue::CreateSingleArray(v)?.cast(),
        }
    }
    fn GetSource(&self, i: u32) -> R<IGraphicsEffectSource> {
        Ok(self.from.get(i as usize).ok_or(E_BOUNDS)?.clone())
    }
    fn GetSourceCount(&self) -> R<u32> {
        Ok(self.from.len() as u32)
    }
}

thread_local! {
    static QUEUE: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
    static COMP: RefCell<Option<Compositor>> = const { RefCell::new(None) };
}

/// Drop the cached WinRT `Compositor` when the D2D device is lost/replaced so live glass recreates cleanly.
pub(crate) fn forget_compositor() {
    let _ = COMP.try_with(|c| *c.borrow_mut() = None);
}

/// The thread's compositor, with the dispatcher queue it needs (the queue stays for the thread's life).
fn compositor() -> R<Compositor> {
    if let Some(c) = COMP.with(|m| m.borrow().clone()) {
        return Ok(c);
    }
    // (Asked for by name: coremessaging.dll need not be loaded where no wallpaper moves.)
    let have_q = QUEUE.with(|q| q.borrow().is_some());
    if !have_q {
        type Make = unsafe extern "system" fn(DispatcherQueueOptions, *mut *mut core::ffi::c_void) -> HRESULT;
        let queue = unsafe {
            let m = LoadLibraryExW(w!("coremessaging.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            let Some(f) = GetProcAddress(m, windows::core::s!("CreateDispatcherQueueController")) else {
                let e = windows::core::Error::from_thread();
                let _ = FreeLibrary(m);
                return Err(e);
            };
            let f: Make = std::mem::transmute(f);
            let mut p = std::ptr::null_mut();
            let o = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
            // (The thread has one already: that one does.)
            (f(o, &mut p).is_ok() && !p.is_null()).then(|| DispatcherQueueController::from_raw(p))
        };
        if queue.is_some() {
            QUEUE.with(|q| *q.borrow_mut() = queue);
        }
    }
    let c = Compositor::new()?;
    COMP.with(|m| *m.borrow_mut() = Some(c.clone()));
    Ok(c)
}

/// Run `f` (on a thread of the system's) once the compositor has put on screen what was set on
/// this thread so far. It does that when the thread's messages are handled: a busy start puts it
/// off, and the glass is only holes until then.
pub fn after_commit(f: impl Fn() + Send + 'static) -> R<()> {
    let done = compositor()?.RequestCommitAsync()?;
    done.SetCompleted(&windows_future::AsyncActionCompletedHandler::new(move |_, _| {
        f();
        Ok(())
    }))
}

struct Pane {
    at: Glass,
    sprite: SpriteVisual,
    clip: Round,
    /// Its edge, bent (`bend`).
    edge: Option<Edge>,
    /// Where it was and how round, and until when.
    was: Vec<(Instant, RectF, f32)>,
    /// Since when it is there.
    born: Instant,
}

/// How long what was is remembered: longer than any picture of the desktop is late.
const REMEMBERED: Duration = Duration::from_millis(500);

// A capture can show a neighboring compositor frame. Use the same time
// window for the pane, its overlays and the text and icons covering them.
const FRAME: Duration = Duration::from_millis(12);

/// Pane bounds that could be in this capture, oldest first. Include the
/// last position even if the capture came after the last change.
fn positions(was: &[(Instant, RectF, f32)], born: Instant, now: (RectF, f32), taken: Option<Instant>) -> impl Iterator<Item = (RectF, f32)> + '_ {
    let end = taken.map(|t| t + FRAME);
    let start = taken.and_then(|t| t.checked_sub(FRAME));
    let first = start.map_or(was.len(), |t| was.partition_point(|w| w.0 <= t));
    let last = end.map_or(was.len(), |t| was.partition_point(|w| w.0 <= t));
    (first..=last).filter(move |_| end.is_none_or(|t| t >= born)).map(move |i| was.get(i).map_or(now, |w| (w.1, w.2)))
}

impl Pane {
    fn positions(&self, taken: Option<Instant>) -> impl Iterator<Item = (RectF, f32)> + '_ {
        positions(&self.was, self.born, (self.at.r, self.at.rad), taken)
    }

    /// The size of its edge, in pixels.
    fn px(&self, within: &RectF, scale: f32) -> Option<(RectF, (u32, u32))> {
        let (m, _) = cut(&self.at, within, scale);
        let size = (((m.right - m.left) * scale).round(), ((m.bottom - m.top) * scale).round());
        (size.0 >= 1.0 && size.1 >= 1.0 && self.at.opacity >= 0.01).then_some((m, (size.0 as u32, size.1 as u32)))
    }
}

/// What is drawn over glass: where each thing is, and the colors one sees through, lowest first.
#[derive(Clone, Default)]
pub struct Over {
    pub on_it: Vec<RectF>,
    pub shades: Vec<Shade>,
    /// Filling a pane clears everything inside it, including its drop shadow.
    /// Only shades drawn after that point can be in the captured glass.
    pub first_shade: Vec<(RectF, usize)>,
}

impl Over {
    pub fn shades_on(&self, r: RectF) -> Option<&[Shade]> {
        self.first_shade.iter().rev().find(|(at, _)| *at == r).map(|(_, i)| &self.shades[*i..])
    }
}

/// The bent edge of a piece of Glass: a picture over it.
struct Edge {
    sprite: SpriteVisual,
    surface: CompositionDrawingSurface,
    size: (u32, u32),
    // A move or a change of radius may leave the surface the same size.
    dirty: bool,
}

/// A rounded rectangle to keep a pane in.
enum Round {
    /// (Windows 11.)
    Each(RectangleClip),
    One(CompositionRoundedRectangleGeometry),
}

/// What of a pane shows (DIPs): the part in its clip and in the window (`within`), and its corners'
/// radii in pixels (top left, top right, bottom right, bottom left): square where it is cut off.
///
/// Clip visible glass to the window. A docked box can extend beyond the monitor,
/// while an icon mask must keep its full size even at the edge.
fn cut(g: &Glass, within: &RectF, scale: f32) -> (RectF, [f32; 4]) {
    let m = list::meet(&list::meet(&g.r, &g.clip), within);
    let rad = g.rad.min((m.right - m.left) * 0.5).min((m.bottom - m.top) * 0.5).max(0.0) * scale;
    let (l, t, r, b) = (m.left > g.r.left, m.top > g.r.top, m.right < g.r.right, m.bottom < g.r.bottom);
    let at = |a: bool, b: bool| if a || b { 0.0 } else { rad };
    (m, [at(l, t), at(r, t), at(r, b), at(l, b)])
}

/// Which of the panes showing `have` to use for each of `want`, in its order: one already showing
/// that very glass, else one nothing else wants, else (None) a new one. None: each as it is.
fn same_first(have: &[&Glass], want: &[Glass]) -> Option<Vec<Option<usize>>> {
    let same = |a: &Glass, b: &Glass| a.r == b.r && a.clip == b.clip && a.rad == b.rad && a.blur == b.blur && a.material == b.material && a.mask == b.mask;
    let mut free = vec![true; have.len()];
    let take = |at: Option<usize>, free: &mut Vec<bool>| {
        if let Some(at) = at {
            free[at] = false;
        }
        at
    };
    // (Its own place first: most do not move.)
    let mut pick: Vec<Option<usize>> = want
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let at = have.get(i).filter(|h| free[i] && same(h, w)).map(|_| i).or_else(|| (0..have.len()).find(|&j| free[j] && same(have[j], w)));
            take(at, &mut free)
        })
        .collect();
    for (i, p) in pick.iter_mut().enumerate().filter(|(_, p)| p.is_none()) {
        // (One moved: the pane that was at its place, else any.)
        let at = free.get(i).copied().unwrap_or(false).then_some(i).or_else(|| free.iter().position(|f| *f));
        *p = take(at, &mut free);
    }
    (have.len() != want.len() || pick.iter().enumerate().any(|(a, b)| Some(a) != *b)).then_some(pick)
}

/// What a pane's brush shows: a blur (px), or a material at a scale. (How large a piece of Glass is
/// counts too, up to where it is a large one; else 0.)
type Made = (f32, Option<Material>, u32);

fn made(g: &Glass, scale: f32) -> Made {
    let short = g.material.filter(|m| m.box_size > 0).map_or((g.r.right - g.r.left).min(g.r.bottom - g.r.top).clamp(0.0, 160.0), |m| f32::from(m.box_size));
    let liquid = g.material.is_some_and(|m| m.kind == Kind::Liquid);
    (g.blur * scale, g.material, if liquid { ((short / 4.0).round() * 4.0) as u32 } else { 0 })
}

/// Only the common interior is certainly glass. The coverage mask excludes
/// the union of the same positions from the bare wallpaper. In between, the
/// compositor supplies the color instead of us sampling a previous rim.
fn was_of(p: &Pane, taken: Option<Instant>, frames: &[(u32, Instant, Over)], look: Recipe) -> Was {
    let mut positions = p.positions(taken);
    let (mut r, mut rad) = positions.next().unwrap_or_default();
    let short = |r: RectF| (r.right - r.left).min(r.bottom - r.top);
    let mut largest = short(r);
    for (at, radius) in positions {
        r = list::meet(&r, &at);
        rad = rad.max(radius);
        largest = largest.max(short(at));
    }
    if taken.is_some_and(|t| t < p.born + FRAME) || list::empty(&r) {
        return Was { r: list::NOWHERE, rad: 0.0, look, shades: vec![] };
    }
    // A shadow drawn before the field is cleared by it. Match the shades to
    // the geometry from their own frame, even when the field is changing size.
    let (_, _, over) = frames.iter().rev().find(|f| taken.is_none_or(|t| f.1 <= t)).unwrap_or(&frames[0]);
    let shades = if over.first_shade.is_empty() {
        &over.shades[..] // The workbench supplies just the overlays.
    } else {
        p.positions(taken).find_map(|(at, _)| over.shades_on(at)).unwrap_or_default()
    };
    const REACH: f32 = 48.0;
    let shades = shades.iter().filter(|s| s.r.left < r.right && s.r.right > r.left && s.r.top < r.bottom && s.r.bottom > r.top)
        .filter(|s| s.r.left < r.left + REACH || s.r.right > r.right - REACH || s.r.top < r.top + REACH || s.r.bottom > r.bottom - REACH).copied().collect();
    Was { r, rad, look: p.at.material.and_then(|m| m.liquid(largest)).unwrap_or(look), shades }
}

/// The look of a pane whose edge bends what is behind it.
fn bending(g: &Glass) -> Option<Recipe> {
    let short = (g.r.right - g.r.left).min(g.r.bottom - g.r.top);
    g.material.and_then(|m| m.liquid(short)).filter(|l| l.bends())
}

/// The blurred panes behind a window's surface.
pub struct LiveGlass {
    comp: Compositor,
    /// What is behind is what lies under the whole window (`over_all`), not under its panes.
    over_all: bool,
    // (What shows them, as long as it is there.)
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    /// A surface for each distinct visible icon. Only the alpha is used.
    graphics: Option<CompositionGraphicsDevice>,
    masks: RefCell<std::collections::HashMap<usize, (Bitmap, CompositionSurfaceBrush)>>,
    pub(crate) icon_batches: RefCell<Vec<list::IconBatch>>,
    /// A brush for each strength of blur (px) and each material in use.
    brushes: RefCell<Vec<(Made, CompositionEffectBrush)>>,
    /// Acrylic's noise.
    noise: RefCell<Option<CompositionSurfaceBrush>>,
    /// For the edges of Glass: what makes their pictures, what is drawn over the glass (and for which frame
    /// that was), where the last ones were drawn (px).
    edges: RefCell<Option<CompositionGraphicsDevice>>,
    covered: RefCell<Option<(u64, Covered)>>,
    /// What was drawn over the glass in each of the last frames: which one, since when.
    over: RefCell<Vec<(u32, Instant, Over)>>,
    pub(crate) bent: RefCell<Vec<RECT>>,
    /// (The scale and the window, in DIPs, they were placed for.)
    panes: RefCell<(f32, RectF, Vec<Pane>)>,
}

impl LiveGlass {
    /// For a window over the others (a popup), which has to allow it (`DWMWA_USE_HOSTBACKDROPBRUSH`). Unlike the
    /// Acrylic Windows gives a window by itself, it stays when the window is not the active one: that turns into
    /// one flat gray.
    pub fn over_all(gpu: &Gpu, hwnd: HWND) -> R<LiveGlass> {
        let mut glass = LiveGlass::new(gpu, hwnd)?;
        glass.over_all = true;
        Ok(glass)
    }

    pub fn new(gpu: &Gpu, hwnd: HWND) -> R<LiveGlass> {
        // (Blurring every frame is the GPU's work.)
        if gpu.software {
            return Err(windows::core::Error::from(E_NOTIMPL));
        }
        let comp = compositor()?;
        let target = unsafe { comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
        let root = comp.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let graphics = comp.cast::<ICompositorInterop>().and_then(|i| unsafe { i.CreateGraphicsDevice(&gpu.d2d) }).ok();
        Ok(LiveGlass { comp, over_all: false, graphics, masks: Default::default(), icon_batches: Default::default(), _target: target, root, brushes: Default::default(), noise: Default::default(), edges: Default::default(), covered: Default::default(), over: Default::default(), bent: Default::default(), panes: RefCell::new((1.0, RectF::default(), vec![])) })
    }

    fn brush(&self, of: Made) -> R<CompositionEffectBrush> {
        if let Some((_, b)) = self.brushes.borrow().iter().find(|b| b.0 == of) {
            return Ok(b.clone());
        }
        let (sigma, material, short) = of;
        let (behind, noise) = (HSTRING::from("behind"), HSTRING::from("noise"));
        let source = |name: &HSTRING| -> R<IGraphicsEffectSource> { CompositionEffectSourceParameter::Create(name)?.cast() };
        let mica = material.is_some_and(|m| m.kind == Kind::Mica);
        let g = Graph::default();
        if let Some(l) = material.and_then(|m| m.liquid(short as f32)) {
            let scale = sigma / material.map_or(1.0, |m| m.blur());
            let (blur, rows) = l.in_one(material.map_or(0.35, |m| m.behind()));
            let soft = if blur * scale < 0.3 { source(&behind)? } else { g.blur(source(&behind)?, blur * scale) };
            let fx = g.matrix(rows, soft);
            let fx = match l.tinted() {
                Some(own) => g.matrix(own, fx),
                None => fx,
            };
            let b = self.effect(&fx, &behind)?;
            self.brushes.borrow_mut().push((of, b.clone()));
            return Ok(b);
        }
        let mut fx = g.blur(source(&behind)?, sigma);
        if let Some(m) = &material {
            fx = g.material(m, fx);
            if !mica {
                fx = g.noisy(fx, source(&noise)?);
            }
        }
        let b = self.comp.CreateEffectFactory(&fx.cast::<IGraphicsEffect>()?)?.CreateBrush()?;
        let under = if self.over_all { self.comp.CreateHostBackdropBrush()? } else { self.comp.CreateBackdropBrush()? };
        b.SetSourceParameter(&behind, &under)?;
        if material.is_some() && !mica {
            b.SetSourceParameter(&noise, &self.noise()?)?;
        }
        self.brushes.borrow_mut().push((of, b.clone()));
        Ok(b)
    }

    /// `fx` of what is behind.
    fn effect(&self, fx: &IGraphicsEffectSource, behind: &HSTRING) -> R<CompositionEffectBrush> {
        // (Nothing to do to it: the least there is.)
        let fx = fx.cast::<IGraphicsEffect>().or_else(|_| Graph::default().effect(CLSID_D2D1Opacity, vec![Prop::Float(1.0)], vec![fx.clone()]).cast())?;
        let b = self.comp.CreateEffectFactory(&fx)?.CreateBrush()?;
        let under = if self.over_all { self.comp.CreateHostBackdropBrush()? } else { self.comp.CreateBackdropBrush()? };
        b.SetSourceParameter(behind, &under)?;
        Ok(b)
    }

    /// A pane that is no Glass any more has no bent edge.
    fn unbent(&self, p: &mut Pane) -> R<()> {
        if p.at.material.is_none_or(|m| m.kind != Kind::Liquid) {
            if let Some(e) = p.edge.take() {
                p.sprite.Children()?.Remove(&e.sprite)?;
            }
        }
        Ok(())
    }

    /// Whether a pane has an edge to bend.
    pub(crate) fn bends(&self) -> bool {
        self.panes.borrow().2.iter().any(|p| bending(&p.at).is_some())
    }

    /// Whether a pane needs a new edge before the next capture arrives.
    pub(crate) fn reshaped(&self) -> bool {
        let p = self.panes.borrow();
        p.2.iter().any(|x| bending(&x.at).is_some() && x.px(&p.1, p.0).is_some_and(|(_, size)| x.edge.as_ref().is_none_or(|e| e.dirty || e.size != size)))
    }

    /// (The workbench: from pixels as they were at `taken`, each piece with `shades` over it then.)
    #[doc(hidden)]
    pub fn bend_from(&self, gpu: &Gpu, bgra: &[u8], size: (u32, u32), all: (f32, f32), (frame, taken): (u32, Option<Instant>), shades: &[Shade]) -> R<()> {
        let mut desk = Desk::of_pixels(gpu, bgra, size)?;
        desk.taken = taken;
        self.bend(gpu, &desk, frame, all, false, |_| Over { shades: shades.to_vec(), ..Default::default() }).map(|_| ())
    }

    /// Draw the edges of Glass from `desk` (`Surface::bend`). `over`: what is drawn over the panes; asked for
    /// when `frame` is another one. `only`: just panes that moved or changed.
    pub(crate) fn bend(&self, gpu: &Gpu, desk: &Desk, frame: u32, all: (f32, f32), only: bool, over: impl FnOnce(&[Glass]) -> Over) -> R<Vec<RECT>> {
        let mut p = self.panes.borrow_mut();
        let (scale, within, panes) = &mut *p;
        let (scale, within) = (*scale, *within);
        let mut covered = self.covered.borrow_mut();
        let mut last = self.over.borrow_mut();
        let flat = |panes: &[Pane], t: Option<Instant>| -> Vec<Glass> {
            panes.iter().filter(|p| p.at.mask.is_none()).flat_map(|p| p.positions(t).map(move |(r, rad)| Glass { r, rad, ..p.at.clone() })).collect()
        };
        if last.last().is_none_or(|l| l.0 != frame) {
            let now = Instant::now();
            last.push((frame, now, over(&flat(panes, None))));
            let gone = last.windows(2).take_while(|w| now.duration_since(w[1].1) > REMEMBERED).count();
            last.drain(..gone);
        }
        // The picture is a moment old. What covers it is what was drawn then (a frame sooner or later), and the glass
        // is where it was then.
        let of = desk.taken;
        let from = of.map_or(last.len() - 1, |t| last.windows(2).take_while(|w| w[1].1 + FRAME < t).count());
        let to = of.map_or(last.len(), |t| last.iter().take_while(|l| l.1 < t + FRAME).count().max(from + 1));
        let frames = &last[from..to];
        let glass = flat(panes, of);
        let key = glass.iter().fold(Hash::new(7).u(last[from].0 as u64).u(last[to - 1].0 as u64), |h, g| h.rect(g.r).f(g.rad)).done();
        if covered.as_ref().is_none_or(|c| c.0 != key) {
            let mut on_it: Vec<RectF> = frames.iter().flat_map(|l| l.2.on_it.iter().copied()).collect();
            let px = |r: &RectF| [r.left, r.top, r.right, r.bottom].map(|v| (v * 2.0).round() as i32);
            on_it.sort_unstable_by_key(px);
            on_it.dedup_by_key(|r| px(r));
            *covered = Some((key, gpu.covered(all, scale, &on_it, &glass)?));
        }
        let Some((_, covered)) = covered.as_ref() else { return Ok(vec![]) };
        let mut device = self.edges.borrow_mut();
        if device.is_none() {
            *device = Some(unsafe { self.comp.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&gpu.dev)? });
        }
        let Some(device) = device.as_ref() else { return Ok(vec![]) };
        let mut drawn = vec![];
        for p in panes.iter_mut() {
            let (Some(look), Some((m, size))) = (bending(&p.at), p.px(&within, scale)) else { continue };
            if only && p.edge.as_ref().is_some_and(|e| !e.dirty && e.size == size) {
                continue;
            }
            if p.edge.as_ref().is_none_or(|e| e.size != size) {
                let all = windows::Foundation::Size { Width: size.0 as f32, Height: size.1 as f32 };
                let surface = device.CreateDrawingSurface(all, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
                let brush = self.comp.CreateSurfaceBrushWithSurface(&surface)?;
                brush.SetStretch(CompositionStretch::None)?;
                brush.SetHorizontalAlignmentRatio(0.0)?;
                brush.SetVerticalAlignmentRatio(0.0)?;
                let sprite = match p.edge.take() {
                    Some(e) => e.sprite,
                    None => {
                        let s = self.comp.CreateSpriteVisual()?;
                        p.sprite.Children()?.InsertAtTop(&s)?;
                        s
                    }
                };
                sprite.SetSize(Vector2 { X: size.0 as f32, Y: size.1 as f32 })?;
                sprite.SetBrush(&brush)?;
                p.edge = Some(Edge { sprite, surface, size, dirty: true });
            }
            let was = was_of(p, desk.taken, frames, look);
            let Some(e) = p.edge.as_mut() else { continue };
            let draw = e.surface.cast::<ICompositionDrawingSurfaceInterop>()?;
            unsafe {
                let mut off = POINT::default();
                let to: ID3D11Texture2D = draw.BeginDraw(None, &mut off)?;
                let made = gpu.liquid_edge(desk, covered, &p.at, &was, &look, scale, &to, (off.x, off.y), size, (m.left, m.top));
                draw.EndDraw()?;
                made?;
                e.dirty = false;
            }
            let (x, y) = ((m.left * scale).floor() as i32, (m.top * scale).floor() as i32);
            drawn.push(RECT { left: x, top: y, right: x + size.0 as i32 + 1, bottom: y + size.1 as i32 + 1 });
        }
        let mut bent = self.bent.borrow_mut();
        // After a move the next capture includes new wallpaper inside the
        // pane's bounds. Only ignore our own redraws once it has arrived.
        bent.clear();
        if !only {
            bent.extend(drawn.iter().copied());
        }
        Ok(drawn)
    }

    fn noise(&self) -> R<CompositionSurfaceBrush> {
        if let Some(b) = &*self.noise.borrow() {
            return Ok(b.clone());
        }
        const SIDE: u32 = 256;
        let device = self.graphics.as_ref().ok_or_else(|| windows::core::Error::from(E_NOTIMPL))?;
        let surface = device.CreateDrawingSurface(
            windows::Foundation::Size { Width: SIDE as f32, Height: SIDE as f32 },
            DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied,
        )?;
        let draw = surface.cast::<ICompositionDrawingSurfaceInterop>()?;
        unsafe {
            let mut off = POINT::default();
            let dc: ID2D1DeviceContext = draw.BeginDraw(None, &mut off)?;
            let px = material::noise(SIDE as usize);
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let made = <&ID2D1RenderTarget>::from(&dc).CreateBitmap(D2D_SIZE_U { width: SIDE, height: SIDE }, Some(px.as_ptr().cast()), SIDE * 4, &props);
            if let Ok(b) = &made {
                let to = rect(off.x as f32, off.y as f32, SIDE as f32, SIDE as f32);
                dc.DrawBitmap(b, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            }
            let drawn = dc.Flush(None, None);
            draw.EndDraw()?;
            drawn?;
            made?;
        }
        let b = self.comp.CreateSurfaceBrushWithSurface(&surface)?;
        b.SetStretch(CompositionStretch::None)?;
        *self.noise.borrow_mut() = Some(b.clone());
        Ok(b)
    }

    // Use the same D2D device as the icon cache. Copy the bitmap to a
    // composition surface once, without reading it back from the GPU.
    fn icon_brush(&self, icon: &Bitmap, source: &CompositionEffectBrush) -> R<CompositionMaskBrush> {
        let mut masks = self.masks.borrow_mut();
        let key = icon.as_raw() as usize;
        if let std::collections::hash_map::Entry::Vacant(slot) = masks.entry(key) {
            let device = self.graphics.as_ref().ok_or_else(|| windows::core::Error::from(E_NOTIMPL))?;
            let size = unsafe { icon.GetPixelSize() };
            let surface = device.CreateDrawingSurface(
                windows::Foundation::Size { Width: size.width as f32, Height: size.height as f32 },
                DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied,
            )?;
            let draw = surface.cast::<ICompositionDrawingSurfaceInterop>()?;
            unsafe {
                let mut off = POINT::default();
                let dc: ID2D1DeviceContext = draw.BeginDraw(None, &mut off)?;
                let dest = rect(off.x as f32, off.y as f32, size.width as f32, size.height as f32);
                dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
                dc.DrawBitmap(icon, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
                let drawn = dc.Flush(None, None);
                draw.EndDraw()?;
                drawn?;
            }
            let mask = self.comp.CreateSurfaceBrushWithSurface(&surface)?;
            mask.SetStretch(CompositionStretch::Fill)?;
            slot.insert((icon.clone(), mask));
        }
        let brush = self.comp.CreateMaskBrush()?;
        brush.SetSource(source)?;
        brush.SetMask(&masks[&key].1)?;
        Ok(brush)
    }

    fn pane(&self) -> R<(SpriteVisual, Round)> {
        let s = self.comp.CreateSpriteVisual()?;
        let round = match self.comp.CreateRectangleClip() {
            Ok(c) => {
                s.SetClip(&c)?;
                Round::Each(c)
            }
            Err(_) => {
                let g = self.comp.CreateRoundedRectangleGeometry()?;
                s.SetClip(&self.comp.CreateGeometricClipWithGeometry(&g)?)?;
                Round::One(g)
            }
        };
        Ok((s, round))
    }

    fn apply(&self, sprite: &SpriteVisual, clip: &Round, g: &Glass, scale: f32, within: RectF, rebrush: bool) -> R<()> {
        let v2 = |x: f32, y: f32| Vector2 { X: x, Y: y };
        if rebrush {
            let blur = self.brush(made(g, scale))?;
            if let Some(icon) = &g.mask {
                // A failed mask must never expose a rectangular patch, or
                // disable the normal glass behind every box on this monitor.
                match self.icon_brush(icon, &blur).and_then(|b| sprite.SetBrush(&b)) {
                    Ok(()) => {}
                    Err(e) => {
                        log::warn!("icon glass unavailable: {e}");
                        sprite.SetBrush(None::<&CompositionBrush>)?;
                    }
                }
            } else {
                sprite.SetBrush(&blur)?;
            }
        }
        let (m, rad) = cut(g, &within, scale);
        // Keep the mask registered to the entire icon while it crosses a
        // clipping edge. Cropping the sprite itself would stretch the mask.
        let bounds = if g.mask.is_some() { g.r } else { m };
        let left = (m.left - bounds.left) * scale;
        let top = (m.top - bounds.top) * scale;
        let (w, h) = (((m.right - m.left) * scale).max(0.0), ((m.bottom - m.top) * scale).max(0.0));
        sprite.SetOffset(windows_numerics::Vector3 { X: bounds.left * scale, Y: bounds.top * scale, Z: 0.0 })?;
        sprite.SetSize(v2((bounds.right - bounds.left).max(0.0) * scale, (bounds.bottom - bounds.top).max(0.0) * scale))?;
        sprite.SetOpacity(if g.opacity.is_finite() { g.opacity.clamp(0.0, 1.0) } else { 0.0 })?;
        match clip {
            Round::Each(k) => {
                k.SetLeft(left)?;
                k.SetTop(top)?;
                k.SetRight(left + w)?;
                k.SetBottom(top + h)?;
                k.SetTopLeftRadius(v2(rad[0], rad[0]))?;
                k.SetTopRightRadius(v2(rad[1], rad[1]))?;
                k.SetBottomRightRadius(v2(rad[2], rad[2]))?;
                k.SetBottomLeftRadius(v2(rad[3], rad[3]))?;
            }
            Round::One(k) => {
                k.SetOffset(v2(left, top))?;
                k.SetSize(v2(w, h))?;
                let r = rad.iter().copied().fold(f32::MAX, f32::min);
                k.SetCornerRadius(v2(r, r))?;
            }
        }
        Ok(())
    }

    /// As many panes as `want`, in its order, each with the glass it already shows: a widget let go
    /// of goes from on top of all the others to its place among them, and each of those would else
    /// be given its neighbour's place, a frame before or after the surface over it is drawn so.
    fn sort(&self, panes: &mut Vec<Pane>, want: &[Glass], scale: f32, within: RectF) -> R<()> {
        let Some(order) = same_first(&panes.iter().map(|p| &p.at).collect::<Vec<_>>(), want) else { return Ok(()) };
        let children = self.root.Children()?;
        let mut old: Vec<Option<Pane>> = std::mem::take(panes).into_iter().map(Some).collect();
        let mut top = None;
        for (at, g) in order.into_iter().zip(want) {
            let (p, there) = match at.and_then(|i| Some((i, old[i].take()?))) {
                // (One that is still above those before it stays where it is.)
                Some((i, p)) if top.is_none_or(|t| i > t) => {
                    top = Some(i);
                    (p, true)
                }
                Some((_, p)) => {
                    children.Remove(&p.sprite)?;
                    (p, false)
                }
                None => {
                    let (sprite, clip) = self.pane()?;
                    self.apply(&sprite, &clip, g, scale, within, true)?;
                    let p = Pane { at: g.clone(), sprite, clip, edge: None, was: vec![], born: Instant::now() };
                    (p, false)
                }
            };
            match panes.last() {
                _ if there => {}
                Some(under) => children.InsertAbove(&p.sprite, &under.sprite)?,
                None => children.InsertAtBottom(&p.sprite)?,
            }
            panes.push(p);
        }
        for p in old.into_iter().flatten() {
            children.Remove(&p.sprite)?;
        }
        Ok(())
    }

    /// Show `want` (DIPs at `scale`, in a window `within`), lowest first, and no others.
    pub fn set(&self, want: &[Glass], scale: f32, within: RectF) -> R<()> {
        let mut p = self.panes.borrow_mut();
        let (cur_scale, cur_within, panes) = &mut *p;
        let scale_changed = *cur_scale != scale;
        let rescaled = scale_changed || *cur_within != within;
        let mut prune_masks = panes.len() > want.len();
        self.sort(panes, want, scale, within)?;
        for (x, g) in panes.iter_mut().zip(want) {
            // Hover and desktop focus often change only opacity. Leave
            // the surface, placement and clip alone throughout the fade.
            if !rescaled && x.at.r == g.r && x.at.clip == g.clip && x.at.rad == g.rad
                && x.at.blur == g.blur && x.at.material == g.material && x.at.mask == g.mask
            {
                if x.at.opacity != g.opacity {
                    x.sprite.SetOpacity(g.opacity)?;
                    x.at.opacity = g.opacity;
                }
                continue;
            }
            let mask_changed = x.at.mask != g.mask;
            prune_masks |= mask_changed;
            let rebrush = made(&x.at, 1.0) != made(g, 1.0) || scale_changed || mask_changed;
            self.apply(&x.sprite, &x.clip, g, scale, within, rebrush)?;
            if x.at.r != g.r || x.at.rad != g.rad {
                let now = Instant::now();
                x.was.retain(|w| now.duration_since(w.0) < REMEMBERED);
                x.was.push((now, x.at.r, x.at.rad));
            }
            if let Some(edge) = x.edge.as_mut() {
                edge.dirty = true;
            }
            x.at = g.clone();
            self.unbent(x)?;
        }
        if prune_masks && !self.masks.borrow().is_empty() {
            let visible: std::collections::HashSet<_> = want.iter().filter_map(|g| g.mask.as_ref().map(|b| b.as_raw() as usize)).collect();
            self.masks.borrow_mut().retain(|id, _| visible.contains(id));
        }
        *cur_scale = scale;
        *cur_within = within;
        // (What no pane has any more.)
        let mut b = self.brushes.borrow_mut();
        if !b.is_empty() {
            b.retain(|(of, _)| panes.iter().any(|x| made(&x.at, scale) == *of));
        }
        Ok(())
    }
}

impl Drop for LiveGlass {
    fn drop(&mut self) {
        let _ = self._target.SetRoot(None::<&Visual>);
        let _ = self._target.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capture_during_a_reversal_can_include_either_rim() {
        let born = Instant::now();
        let at = |ms| born + Duration::from_millis(ms);
        let small = rect(170.0, 64.0, 220.0, 32.0);
        let big = rect(0.0, 48.0, 560.0, 48.0);
        let was = [(at(80), small, 16.0), (at(95), big, 24.0)];
        let seen = |ms| positions(&was, born, (small, 16.0), Some(at(ms))).map(|(r, _)| r).collect::<Vec<_>>();
        assert_eq!(seen(50), [small]);
        assert_eq!(seen(77), [small, big]);
        assert_eq!(seen(88), [small, big, small]);
        assert_eq!(seen(103), [big, small]);
        assert_eq!(seen(111), [small]);
        assert_eq!(positions(&was, at(60), (small, 16.0), Some(at(20))).count(), 0);
    }

    #[test]
    fn corners_are_round_but_where_cut_off() {
        let g = |clip: RectF| Glass { mask: None, material: None, r: rect(10.0, 20.0, 100.0, 60.0), clip, rad: 8.0, blur: 10.0, opacity: 1.0 };
        let all = rect(0.0, 0.0, 500.0, 500.0);
        assert_eq!(cut(&g(all), &all, 2.0), (rect(10.0, 20.0, 100.0, 60.0), [16.0; 4]));
        // Cut off at the left and the bottom.
        assert_eq!(cut(&g(rect(30.0, 0.0, 400.0, 70.0)), &all, 1.0), (rect(30.0, 20.0, 80.0, 50.0), [0.0, 8.0, 0.0, 0.0]));
        // No rounder than half its height.
        let low = Glass { r: rect(0.0, 0.0, 50.0, 10.0), ..g(all) };
        assert_eq!(cut(&low, &all, 1.0).1, [5.0; 4]);
    }

    /// Each other brush is an effect the compositor builds anew: one for every few pixels of a box rolling up made
    /// that lag.
    #[test]
    fn a_box_rolling_up_keeps_its_brushes() {
        let all = rect(0.0, 0.0, 500.0, 500.0);
        let m = Material::new(Kind::Liquid, false, None);
        let brushes = |m: Material| (24..=300).map(|h| made(&Glass { mask: None, material: Some(m), r: rect(0.0, 0.0, 400.0, h as f32), clip: all, rad: 22.0, blur: 10.0, opacity: 1.0 }, 1.0).2).collect::<std::collections::HashSet<_>>().len();
        assert_eq!(brushes(m.for_box(300.0)), 1);
        // (One without a size of its own goes by the piece.)
        assert!(brushes(m) > 20);
    }

    #[test]
    fn panes_keep_the_glass_they_show() {
        let all = rect(0.0, 0.0, 2000.0, 2000.0);
        let g = |x: f32| Glass { mask: None, material: None, r: rect(x, 0.0, 100.0, 60.0), clip: all, rad: 8.0, blur: 10.0, opacity: 1.0 };
        let order = |have: &[f32], want: &[f32]| {
            let (have, want): (Vec<_>, Vec<_>) = (have.iter().map(|x| g(*x)).collect(), want.iter().map(|x| g(*x)).collect());
            same_first(&have.iter().collect::<Vec<_>>(), &want)
        };
        // Nothing changed, or one of them moved: each stays.
        assert_eq!(order(&[1.0, 2.0, 3.0], &[1.0, 2.0, 3.0]), None);
        assert_eq!(order(&[1.0, 2.0, 3.0], &[1.0, 9.0, 3.0]), None);
        // One let go: from on top of all the others to under two of them, those as they were.
        assert_eq!(order(&[1.0, 2.0, 3.0, 9.0], &[1.0, 9.0, 2.0, 3.0]), Some(vec![Some(0), Some(3), Some(1), Some(2)]));
        // One picked up, and moved a little at once.
        assert_eq!(order(&[1.0, 9.0, 2.0, 3.0], &[1.0, 2.0, 3.0, 9.5]), Some(vec![Some(0), Some(2), Some(3), Some(1)]));
        // Two alike: both are used, once each.
        assert_eq!(order(&[1.0, 1.0, 2.0], &[2.0, 1.0, 1.0]), Some(vec![Some(2), Some(1), Some(0)]));
        // One gone, one more: the others keep theirs.
        assert_eq!(order(&[1.0, 2.0, 3.0], &[2.0, 3.0]), Some(vec![Some(1), Some(2)]));
        assert_eq!(order(&[2.0, 3.0], &[1.0, 2.0, 3.0]), Some(vec![None, Some(0), Some(1)]));
        assert_eq!(order(&[], &[1.0]), Some(vec![None]));
        assert_eq!(order(&[1.0], &[]), Some(vec![]));
    }

    #[test]
    fn panes_stay_in_their_window() {
        // A box docked at the top of the screen: drawn from 10 above it.
        let g = Glass { mask: None, material: None, r: rect(11.0, -10.0, 552.0, 48.0), clip: rect(-1e6, -1e6, 2e6, 2e6), rad: 8.0, blur: 15.0, opacity: 1.0 };
        let (m, rad) = cut(&g, &rect(0.0, 0.0, 2560.0, 1440.0), 1.0);
        assert_eq!(m, rect(11.0, 0.0, 552.0, 38.0));
        assert_eq!(rad, [0.0, 0.0, 8.0, 8.0]);
        // Wholly outside: nothing.
        let (m, _) = cut(&Glass { r: rect(-200.0, 10.0, 100.0, 50.0), ..g }, &rect(0.0, 0.0, 2560.0, 1440.0), 1.0);
        assert!(list::empty(&m));
    }
}
