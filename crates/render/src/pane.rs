//! A small window's picture (quick paste, the Space preview): one surface, drawn whole each time
//! something in it changes, and nothing at all in between.

use crate::{list::Glass, rect, Color, Dc, Gpu, LiveGlass, Material, RectF, R};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_numerics::Matrix3x2;

pub struct Pane {
    _target: IDCompositionTarget,
    visual: IDCompositionVisual2,
    surface: Option<IDCompositionSurface>,
    size: (u32, u32),
    /// What it is made of, under all it draws.
    under: Option<(LiveGlass, Material)>,
}

impl Pane {
    /// For window `hwnd` (made without a surface of its own: `WS_EX_NOREDIRECTIONBITMAP`).
    pub fn new(gpu: &Gpu, hwnd: HWND) -> R<Pane> {
        unsafe {
            let target = gpu.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = gpu.dcomp.CreateVisual()?;
            target.SetRoot(&visual)?;
            Ok(Pane { _target: target, visual, surface: None, size: (0, 0), under: None })
        }
    }

    /// All of the window is made of `m` from now on: what it leaves clear shows that.
    pub fn made_of(&mut self, gpu: &Gpu, hwnd: HWND, m: Material) -> R<()> {
        self.under = Some((LiveGlass::over_all(gpu, hwnd)?, m));
        Ok(())
    }

    /// Draw all of it, `w` x `h` pixels at `scale`, over `back`.
    pub fn draw(&mut self, gpu: &Gpu, (w, h): (u32, u32), scale: f32, back: Color, f: impl FnOnce(&Dc) -> R<()>) -> R<()> {
        // (Windows cuts the window's corners itself.)
        self.draw_on(gpu, (w, h), scale, back, (rect(0.0, 0.0, w as f32 / scale, h as f32 / scale), 0.0, 1.0), f)
    }

    /// The same where only `card` of it, with these corners, is made of anything, and `opacity` of that is there.
    pub fn draw_on(&mut self, gpu: &Gpu, (w, h): (u32, u32), scale: f32, back: Color, (card, rad, opacity): (RectF, f32, f32), f: impl FnOnce(&Dc) -> R<()>) -> R<()> {
        let size = (w.max(1), h.max(1));
        unsafe {
            if self.surface.is_none() || self.size != size {
                let s = gpu.dcomp.CreateSurface(size.0, size.1, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
                self.visual.SetContent(&s)?;
                self.surface = Some(s);
                self.size = size;
            }
            let Some(s) = self.surface.as_ref() else { return Ok(()) };
            let mut off = POINT::default();
            let dc: ID2D1DeviceContext = s.BeginDraw(None, &mut off)?;
            dc.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: off.x as f32, M32: off.y as f32 });
            dc.Clear(Some(&back));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let r = f(&Dc::now(&dc));
            crate::end_draw(dc, s)?;
            r?;
            if let Some((glass, m)) = &self.under {
                let all = rect(0.0, 0.0, w as f32 / scale, h as f32 / scale);
                glass.set(&[Glass { mask: None, r: card, clip: all, rad, blur: m.blur(), material: Some(*m), opacity }], scale, all)?;
            }
            gpu.commit()
        }
    }
}
