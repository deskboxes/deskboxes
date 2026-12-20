//! Glass over a moving wallpaper: what is behind a window, blurred by the compositor (each frame the
//! wallpaper has, without this program drawing any). A pane lies under the window's own surface for
//! each `Glass` its list has, where the surface has a hole.
//!
//! Windows.UI.Composition's backdrop brush takes what the window's top-level window shows below the
//! pane: for a layered child of Explorer's desktop, the wallpaper and what is put over it. Made only
//! where a wallpaper moves.

use super::*;
use std::cell::RefCell;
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

/// A Gaussian blur, as the compositor takes one.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Blur {
    src: IGraphicsEffectSource,
    sigma: f32,
}

impl IGraphicsEffect_Impl for Blur_Impl {
    fn Name(&self) -> R<HSTRING> {
        Ok("blur".into())
    }
    fn SetName(&self, _: &HSTRING) -> R<()> {
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Blur_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Blur_Impl {
    fn GetEffectId(&self) -> R<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> R<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> R<u32> {
        Ok(3)
    }
    fn GetProperty(&self, i: u32) -> R<IPropertyValue> {
        match i {
            0 => PropertyValue::CreateSingle(self.sigma)?.cast(),
            1 => PropertyValue::CreateUInt32(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32)?.cast(),
            _ => PropertyValue::CreateUInt32(D2D1_BORDER_MODE_HARD.0 as u32)?.cast(),
        }
    }
    fn GetSource(&self, _: u32) -> R<IGraphicsEffectSource> {
        Ok(self.src.clone())
    }
    fn GetSourceCount(&self) -> R<u32> {
        Ok(1)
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

/// The blurred panes behind a window's surface.
pub struct LiveGlass {
    comp: Compositor,
    // (What shows them, as long as it is there.)
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    /// A surface for each distinct visible icon. Only the alpha is used.
    graphics: Option<CompositionGraphicsDevice>,
    masks: RefCell<std::collections::HashMap<usize, (Bitmap, CompositionSurfaceBrush)>>,
    pub(crate) icon_batches: RefCell<Vec<list::IconBatch>>,
    /// A blur for each strength in use (px).
    brushes: RefCell<Vec<(f32, CompositionEffectBrush)>>,
    /// (The scale and the window, in DIPs, they were placed for.)
    panes: RefCell<(f32, RectF, Vec<Pane>)>,
}

impl LiveGlass {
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
        Ok(LiveGlass { comp, graphics, masks: Default::default(), icon_batches: Default::default(), _target: target, root, brushes: Default::default(), panes: RefCell::new((1.0, RectF::default(), vec![])) })
    }

    fn brush(&self, sigma: f32) -> R<CompositionEffectBrush> {
        if let Some((_, b)) = self.brushes.borrow().iter().find(|b| b.0 == sigma) {
            return Ok(b.clone());
        }
        let name = HSTRING::from("behind");
        let fx: IGraphicsEffect = Blur { src: CompositionEffectSourceParameter::Create(&name)?.cast()?, sigma }.into();
        let b = self.comp.CreateEffectFactory(&fx)?.CreateBrush()?;
        b.SetSourceParameter(&name, &self.comp.CreateBackdropBrush()?)?;
        self.brushes.borrow_mut().push((sigma, b.clone()));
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
                draw.EndDraw()?;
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
            let blur = self.brush(g.blur * scale)?;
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

    /// Show `want` (DIPs at `scale`, in a window `within`), lowest first, and no others.
    pub(crate) fn set(&self, want: &[Glass], scale: f32, within: RectF) -> R<()> {
        let mut p = self.panes.borrow_mut();
        let (cur_scale, cur_within, panes) = &mut *p;
        let scale_changed = *cur_scale != scale;
        let rescaled = scale_changed || *cur_within != within;
        let mut prune_masks = panes.len() > want.len();
        if panes.len() > want.len() {
            let children = self.root.Children()?;
            while panes.len() > want.len() {
                let x = panes.last().unwrap();
                children.Remove(&x.sprite)?;
                panes.pop();
            }
        }
        for (i, g) in want.iter().enumerate() {
            if let Some(x) = panes.get_mut(i) {
                // Hover and desktop focus often change only opacity. Leave
                // the surface, placement and clip alone throughout the fade.
                if !rescaled && x.at.r == g.r && x.at.clip == g.clip && x.at.rad == g.rad
                    && x.at.blur == g.blur && x.at.mask == g.mask
                {
                    if x.at.opacity != g.opacity {
                        x.sprite.SetOpacity(g.opacity)?;
                        x.at.opacity = g.opacity;
                    }
                    continue;
                }
                let mask_changed = x.at.mask != g.mask;
                prune_masks |= mask_changed;
                let rebrush = x.at.blur != g.blur || scale_changed || mask_changed;
                self.apply(&x.sprite, &x.clip, g, scale, within, rebrush)?;
                x.at = g.clone();
            } else {
                let (sprite, clip) = self.pane()?;
                self.apply(&sprite, &clip, g, scale, within, true)?;
                self.root.Children()?.InsertAtTop(&sprite)?;
                panes.push(Pane { at: g.clone(), sprite, clip });
            }
        }
        if prune_masks && !self.masks.borrow().is_empty() {
            let visible: std::collections::HashSet<_> = want.iter().filter_map(|g| g.mask.as_ref().map(|b| b.as_raw() as usize)).collect();
            self.masks.borrow_mut().retain(|id, _| visible.contains(id));
        }
        *cur_scale = scale;
        *cur_within = within;
        // (Blurs no pane has any more.)
        let mut b = self.brushes.borrow_mut();
        if !b.is_empty() {
            b.retain(|(s, _)| panes.iter().any(|x| x.at.blur * scale == *s));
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
    fn corners_are_round_but_where_cut_off() {
        let g = |clip: RectF| Glass { mask: None, r: rect(10.0, 20.0, 100.0, 60.0), clip, rad: 8.0, blur: 10.0, opacity: 1.0 };
        let all = rect(0.0, 0.0, 500.0, 500.0);
        assert_eq!(cut(&g(all), &all, 2.0), (rect(10.0, 20.0, 100.0, 60.0), [16.0; 4]));
        // Cut off at the left and the bottom.
        assert_eq!(cut(&g(rect(30.0, 0.0, 400.0, 70.0)), &all, 1.0), (rect(30.0, 20.0, 80.0, 50.0), [0.0, 8.0, 0.0, 0.0]));
        // No rounder than half its height.
        let low = Glass { r: rect(0.0, 0.0, 50.0, 10.0), ..g(all) };
        assert_eq!(cut(&low, &all, 1.0).1, [5.0; 4]);
    }

    #[test]
    fn panes_stay_in_their_window() {
        // A box docked at the top of the screen: drawn from 10 above it.
        let g = Glass { mask: None, r: rect(11.0, -10.0, 552.0, 48.0), clip: rect(-1e6, -1e6, 2e6, 2e6), rad: 8.0, blur: 15.0, opacity: 1.0 };
        let (m, rad) = cut(&g, &rect(0.0, 0.0, 2560.0, 1440.0), 1.0);
        assert_eq!(m, rect(11.0, 0.0, 552.0, 38.0));
        assert_eq!(rad, [0.0, 0.0, 8.0, 8.0]);
        // Wholly outside: nothing.
        let (m, _) = cut(&Glass { r: rect(-200.0, 10.0, 100.0, 50.0), ..g }, &rect(0.0, 0.0, 2560.0, 1440.0), 1.0);
        assert!(list::empty(&m));
    }
}
