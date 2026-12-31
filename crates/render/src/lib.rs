//! Rendering (docs/ARCHITECTURE.md §4): one D3D11 device, a Direct2D device, a DirectComposition
//! desktop device; one composition surface per window, see-through where nothing is drawn. Glass over
//! a still wallpaper is a blurred copy of it (drawn once, then next to nothing); over a moving one
//! the compositor blurs what is behind the window (`glass.rs`). Mica and Acrylic (`material.rs`) are
//! the compositor's over both.

use deskboxes_core::snapshot::IconImage;
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows_numerics::{Matrix3x2, Vector2};

pub use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F as Color, D2D_RECT_F as RectF};
pub use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1 as Bitmap;
pub use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout as TextLayout;

mod glass;
mod liquid;
mod list;
mod material;
mod pane;
mod watch;
pub use pane::Pane;
pub use glass::{after_commit, LiveGlass};
pub use liquid::{COLORS, Behind, Desk, LensLook, Recipe};
pub use watch::Watch;
pub use list::{Dc, Drawn, Glass, Hash, Layer, List, Paint, Path, Recolored, Shape};
pub use material::{Kind, Material};

pub type R<T> = windows::core::Result<T>;

/// Margin (DIPs) around a label in its `shadowed_label` bitmap, room for the shadow.
pub const LABEL_MARGIN: f32 = 4.0;

pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// Whether `e` means the graphics device is gone (the driver was updated or reset, the card
/// removed): everything made with it has to be made again (`Gpu::lost`).
pub fn device_lost(e: &windows::core::Error) -> bool {
    [D2DERR_RECREATE_TARGET, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DRIVER_INTERNAL_ERROR].contains(&e.code())
}

pub struct Gpu {
    pub dev: ID3D11Device,
    /// Windows' software device (no usable GPU).
    pub software: bool,
    pub factory: ID2D1Factory1,
    pub d2d: ID2D1Device,
    /// Resource context: bitmaps and effects created here are usable by every surface's context.
    pub rdc: ID2D1DeviceContext,
    /// Reusable scratch context for offscreen glyph mask rendering (avoids per-glyph DC creation).
    scratch_dc: std::cell::RefCell<Option<ID2D1DeviceContext>>,
    pub dcomp: IDCompositionDesktopDevice,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
    /// Short round dashes (outlines drawn in privacy mode).
    pub dash: ID2D1StrokeStyle,
    /// Text layouts made by `label`, reused: titles, tabs and letters are drawn every frame and
    /// making a layout costs far more than drawing it.
    labels: std::cell::RefCell<std::collections::HashMap<(usize, String, u32, u32, u32, bool), (TextLayout, IDWriteTextFormat)>>,
    /// What draws Glass, once there is some.
    liquid: std::cell::RefCell<Option<std::rc::Rc<liquid::Liquid>>>,
}

pub struct DeviceRemovedRegistration {
    device: ID3D11Device4,
    cookie: u32,
}

impl Drop for DeviceRemovedRegistration {
    fn drop(&mut self) {
        unsafe { self.device.UnregisterDeviceRemoved(self.cookie) };
    }
}

/// Decode an image file into premultiplied BGRA pixels in memory, scaled by what `scale_for`
/// returns for its pixel size (<= 1; WIC's Fant scaler). No graphics device needed, so it can run
/// on another thread (COM initialized there) while the devices are made. Returns the pixels and
/// the image's ORIGINAL pixel size.
pub fn decode_image_cpu(path: &str, scale_for: impl FnOnce(u32, u32) -> f32) -> R<(IconImage, (u32, u32))> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let p = HSTRING::from(path);
        let dec = wic.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let scale = scale_for(w, h).min(1.0);
        let conv = wic.CreateFormatConverter()?;
        let (sw, sh) = if scale < 0.999 {
            let (sw, sh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
            let sc = wic.CreateBitmapScaler()?;
            sc.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant)?;
            conv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
            (sw, sh)
        } else {
            conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
            (w, h)
        };
        let mut bgra = vec![0u8; (sw as usize) * (sh as usize) * 4];
        conv.CopyPixels(std::ptr::null(), sw * 4, &mut bgra)?;
        Ok((IconImage { w: sw, h: sh, bgra }, (w, h)))
    }
}

/// The D3D11 device being made on a thread of its own (`start_device`).
pub struct PendingDevice(std::thread::JoinHandle<R<SendDevice>>);
struct SendDevice(ID3D11Device, bool);
// A D3D11 device is free-threaded; it is only handed over to the thread that uses it.
unsafe impl Send for SendDevice {}

/// Start making the D3D11 device now, for `Gpu::from_pending` later. It is the slow part of
/// starting: ~40 ms (the graphics driver loading), and 135-770 ms at sign-in on the dev PC,
/// while the rest of the start (the window, the snapshot, the wallpaper) is a few ms of other
/// work that can go on meanwhile.
pub fn start_device() -> PendingDevice {
    PendingDevice(std::thread::spawn(|| create_device(Backend::HardwareOrSoftware).map(|(d, s)| SendDevice(d, s))))
}

impl PendingDevice {
    /// Let it be made, and let it go.
    pub fn wait(self) {
        let _ = self.0.join();
    }
}

/// What drawing needs besides the device (made while that one is).
struct Factories {
    d2d: ID2D1Factory1,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
}

impl Factories {
    fn new() -> R<Factories> {
        unsafe {
            Ok(Factories {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
            })
        }
    }
}

/// The GPU's device, or (`or_software`, none usable) Windows' software one: (device, software).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend { Hardware, HardwareOrSoftware, Software }

fn retry_backend(software: bool) -> Backend {
    if software { Backend::Software } else { Backend::Hardware }
}

/// The only place that chooses a D3D driver. The injected opener lets tests prove which driver
/// is actually requested without loading either driver.
fn select_device<D>(policy: Backend, forced: bool, mut open: impl FnMut(bool) -> R<D>) -> R<(D, bool)> {
    if forced && policy == Backend::Hardware {
        return Err(windows::Win32::Foundation::E_FAIL.into()); // no hardware-upgrade probe in a software fixture
    }
    if forced || policy == Backend::Software { return open(true).map(|d| (d, true)); }
    match open(false) {
        Ok(d) => Ok((d, false)),
        Err(e) if policy == Backend::Hardware => Err(e),
        Err(_) => open(true).map(|d| (d, true)),
    }
}

fn create_device(policy: Backend) -> R<(ID3D11Device, bool)> {
    let forced = cfg!(debug_assertions) && std::env::var_os("DESKBOXES_WARP").is_some();
    select_device(policy, forced, |software| unsafe {
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
        let mut dev = None;
        let driver = if software { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE };
        D3D11CreateDevice(None, driver, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)?;
        dev.ok_or_else(|| windows::Win32::Foundation::E_FAIL.into())
    })
}

impl Gpu {
    pub fn new() -> R<Gpu> { Self::on(Backend::HardwareOrSoftware) }

    /// Early recovery and hardware-upgrade probes use hardware only.
    pub fn again(software: bool) -> R<Gpu> { Self::on(retry_backend(software)) }

    fn on(policy: Backend) -> R<Gpu> {
        let (dev, software) = create_device(policy)?;
        let mut g = Self::with_device(dev, Factories::new()?)?;
        g.software = software;
        Ok(g)
    }

    /// The device `start_device` made (waited for if it is still being made).
    pub fn from_pending(p: PendingDevice) -> R<Gpu> {
        let factories = Factories::new();
        let dev = p.0.join().map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))??;
        let mut g = Self::with_device(dev.0, factories?)?;
        g.software = dev.1;
        Ok(g)
    }

    fn with_device(dev: ID3D11Device, Factories { d2d: factory, dwrite, wic }: Factories) -> R<Gpu> {
        unsafe {
            let dxgi: IDXGIDevice = dev.cast()?;
            // At most one frame queued ahead of the GPU: when a slower GPU falls behind, the
            // picture (a selection rectangle, a dragged box) trails the pointer by one frame, not
            // three.
            if let Ok(d1) = dxgi.cast::<IDXGIDevice1>() {
                let _ = d1.SetMaximumFrameLatency(1);
            }
            let d2d = factory.CreateDevice(&dxgi)?;
            // (No cap on its texture memory: a 16 MB one was tried, below one full-screen blur
            // at 4K, so its intermediates were made again every frame. `Gpu::trim` lets them go
            // after the big one-off drawings instead.)
            let rdc = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice2(&d2d)?;
            let base: ID2D1Factory = factory.cast()?;
            let dash = base.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_CUSTOM,
                    dashOffset: 0.0,
                },
                Some(&[2.2, 2.6]),
            )?;
            Ok(Gpu {
                dev,
                software: false,
                factory,
                d2d,
                rdc,
                scratch_dc: Default::default(),
                dcomp,
                dwrite,
                wic,
                dash,
                labels: Default::default(),
                liquid: Default::default(),
            })
        }
    }

    /// Release cached Direct2D intermediate textures and DXGI/D3D11 staging pools back to Windows.
    pub fn trim(&self) {
        unsafe {
            self.d2d.ClearResources(0);
            if let Ok(dxgi) = self.dev.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }

    /// Why the graphics device is gone, if it is.
    pub fn lost(&self) -> Option<windows::core::Error> {
        unsafe { self.dev.GetDeviceRemovedReason() }.err()
    }

    /// Signal `event` when the graphics device goes (Windows 10 1809 and later have this for
    /// Direct3D 11.4 devices).
    pub fn signal_when_lost(&self, event: HANDLE) -> R<DeviceRemovedRegistration> {
        let device = self.dev.cast::<ID3D11Device4>()?;
        let cookie = unsafe { device.RegisterDeviceRemovedEvent(event)? };
        Ok(DeviceRemovedRegistration { device, cookie })
    }

    pub fn commit(&self) -> R<()> {
        unsafe { self.dcomp.Commit() }
    }

    /// Commit, and wait until the compositor has it (a frame at most).
    pub fn commit_and_wait(&self) -> R<()> {
        self.commit()?;
        unsafe { self.dcomp.WaitForCommitCompletion() }
    }

    fn props(target: bool) -> D2D1_BITMAP_PROPERTIES1 {
        D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: if target { D2D1_BITMAP_OPTIONS_TARGET } else { D2D1_BITMAP_OPTIONS_NONE },
            colorContext: std::mem::ManuallyDrop::new(None),
        }
    }

    /// Upload premultiplied BGRA pixels.
    pub fn bitmap(&self, img: &IconImage) -> R<Bitmap> {
        unsafe {
            self.rdc
                .CreateBitmap(D2D_SIZE_U { width: img.w, height: img.h }, Some(img.bgra.as_ptr() as _), img.w * 4, &Self::props(false))
        }
    }

    /// Pixel size of an image file without decoding its pixels.
    pub fn image_size(&self, path: &str) -> R<(u32, u32)> {
        unsafe {
            let p = HSTRING::from(path);
            let dec = self.wic.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let (mut w, mut h) = (0u32, 0u32);
            dec.GetFrame(0)?.GetSize(&mut w, &mut h)?;
            Ok((w, h))
        }
    }

    /// Decode an image scaled by `scale` (<= 1; WIC Fant scaler, so the full-size pixels are never
    /// held in memory). Returns the bitmap and the image's ORIGINAL pixel size (for layout).
    pub fn load_image_scaled(&self, path: &str, scale: f32) -> R<(Bitmap, (u32, u32))> {
        unsafe {
            let p = HSTRING::from(path);
            let dec = self.wic.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame = dec.GetFrame(0)?;
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h)?;
            let conv = self.wic.CreateFormatConverter()?;
            if scale < 0.999 {
                let (sw, sh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
                let sc = self.wic.CreateBitmapScaler()?;
                sc.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant)?;
                conv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
            } else {
                conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
            }
            Ok((self.rdc.CreateBitmapFromWicBitmap(&conv, None)?, (w, h)))
        }
    }

    /// Render `f` into a new offscreen bitmap of `w`×`h` pixels.
    pub fn offscreen(&self, w: u32, h: u32, f: impl FnOnce(&Dc) -> R<()>) -> R<Bitmap> {
        Self::offscreen_on(&self.rdc, w, h, f)
    }

    fn offscreen_on(dc: &ID2D1DeviceContext, w: u32, h: u32, f: impl FnOnce(&Dc) -> R<()>) -> R<Bitmap> {
        Self::offscreen_in(dc, w, h, &Self::props(true), f)
    }
    fn offscreen_in(dc: &ID2D1DeviceContext, w: u32, h: u32, props: &D2D1_BITMAP_PROPERTIES1, f: impl FnOnce(&Dc) -> R<()>) -> R<Bitmap> {
        unsafe {
            let bmp = dc.CreateBitmap(D2D_SIZE_U { width: w.max(1), height: h.max(1) }, None, 0, props)?;
            dc.SetTarget(&bmp);
            dc.BeginDraw();
            dc.Clear(Some(&Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            let r = f(&Dc::now(dc));
            let e = dc.EndDraw(None, None);
            dc.SetTarget(None);
            r?;
            e?;
            Ok(bmp)
        }
    }

    /// Draw `f` (in DIPs, `origin` at the top-left, `scale` DIP → pixel) into `w`×`h` pixels and
    /// read them back: premultiplied BGRA, top-down rows of `w * 4` bytes.
    pub fn render_pixels(&self, w: u32, h: u32, scale: f32, origin: (f32, f32), f: impl FnOnce(&Dc) -> R<()>) -> R<Vec<u8>> {
        Self::render_pixels_on(&self.rdc, w, h, scale, origin, f)
    }

    /// A grayscale glyph mask on its own context, including while the caller records text.
    pub fn render_text_mask(&self, layout: &TextLayout, w: u32, h: u32, scale: f32, origin: (f32, f32)) -> R<Vec<u8>> {
        let dc = {
            let mut slot = self.scratch_dc.borrow_mut();
            if slot.is_none() {
                *slot = Some(unsafe { self.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? });
            }
            slot.as_ref().unwrap().clone()
        };
        Self::render_pixels_on(&dc, w, h, scale, origin, |dc| draw_text(dc, layout, 0.0, 0.0, rgba(255, 255, 255, 1.0)))
    }

    fn render_pixels_on(dc: &ID2D1DeviceContext, w: u32, h: u32, scale: f32, origin: (f32, f32), f: impl FnOnce(&Dc) -> R<()>) -> R<Vec<u8>> {
        let (w, h) = (w.max(1), h.max(1));
        let row = (w as usize).checked_mul(4).ok_or(E_INVALIDARG)?;
        let bytes = row.checked_mul(h as usize).ok_or(E_INVALIDARG)?;
        let target = Self::offscreen_on(dc, w, h, |dc| unsafe {
            let d2d = dc.d2d();
            let mut transform = Matrix3x2::identity();
            d2d.GetTransform(&mut transform);
            let aa = d2d.GetTextAntialiasMode();
            dc.d2d().SetTransform(&Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: -origin.0 * scale,
                M32: -origin.1 * scale,
            });
            dc.d2d().SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let r = f(dc);
            d2d.SetTransform(&transform);
            d2d.SetTextAntialiasMode(aa);
            r
        })?;
        unsafe {
            let mut p = Self::props(false);
            p.bitmapOptions = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let read = dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &p)?;
            read.CopyFromBitmap(None, &target, None)?;
            let m = read.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut out = Vec::with_capacity(bytes);
            for y in 0..h {
                out.extend_from_slice(std::slice::from_raw_parts(m.bits.add(y as usize * m.pitch as usize), row));
            }
            read.Unmap()?;
            Ok(out)
        }
    }

    /// An icon recolored like iOS tinted icons: its lightness mapped onto a ramp of one color
    /// (`ramp` = colors for lightness 0, 0.25, 0.5, 0.75, 1), shape and shading kept, alpha
    /// kept. Rendered once at the icon's own pixel size (callers cache it).
    pub fn recolor(&self, icon: &Bitmap, ramp: [Color; 5]) -> R<Bitmap> {
        unsafe {
            let sz = icon.GetPixelSize();
            let gray = self.rdc.CreateEffect(&CLSID_D2D1ColorMatrix)?;
            gray.SetInput(0, icon, true);
            // Perceived lightness into all three channels; alpha as it is.
            let l = [0.2126f32, 0.7152, 0.0722];
            let mut m = [0f32; 20];
            for i in 0..3 {
                for j in 0..3 {
                    m[i * 4 + j] = l[i];
                }
            }
            m[15] = 1.0;
            let mut mb = [0u8; 80];
            for (i, f) in m.iter().enumerate() {
                mb[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
            }
            gray.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &mb)?;
            gray.SetValue(D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            let tt = self.rdc.CreateEffect(&CLSID_D2D1TableTransfer)?;
            tt.SetInput(0, &gray.GetOutput()?, true);
            let table = |f: fn(&Color) -> f32| -> [u8; 20] {
                let mut b = [0u8; 20];
                for (i, c) in ramp.iter().enumerate() {
                    b[i * 4..i * 4 + 4].copy_from_slice(&f(c).clamp(0.0, 1.0).to_le_bytes());
                }
                b
            };
            tt.SetValue(D2D1_TABLETRANSFER_PROP_RED_TABLE.0 as u32, D2D1_PROPERTY_TYPE_BLOB, &table(|c| c.r))?;
            tt.SetValue(D2D1_TABLETRANSFER_PROP_GREEN_TABLE.0 as u32, D2D1_PROPERTY_TYPE_BLOB, &table(|c| c.g))?;
            tt.SetValue(D2D1_TABLETRANSFER_PROP_BLUE_TABLE.0 as u32, D2D1_PROPERTY_TYPE_BLOB, &table(|c| c.b))?;
            tt.SetValue(D2D1_TABLETRANSFER_PROP_ALPHA_DISABLE.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            tt.SetValue(D2D1_TABLETRANSFER_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            let out = tt.GetOutput()?;
            self.offscreen(sz.width, sz.height, |dc| {
                dc.d2d().DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                Ok(())
            })
        }
    }

    /// Read a bitmap's pixels back (premultiplied BGRA rows), drawn at its own size.
    pub fn pixels_of(&self, b: &Bitmap) -> R<(u32, u32, Vec<u8>)> {
        let sz = unsafe { b.GetPixelSize() };
        let px = self.render_pixels(sz.width, sz.height, 1.0, (0.0, 0.0), |dc| unsafe {
            dc.d2d().DrawBitmap(b, None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            Ok(())
        })?;
        Ok((sz.width, sz.height, px))
    }

    /// The wallpaper as Windows lays it out on a monitor of `mw`×`mh` px, downscaled by `down`, then
    /// Gaussian-blurred with `sigma` (in full-size px). `position` = DWPOS_*; `wall` None = solid.
    /// `wall` may be a scaled-down decode: `orig` is the image's original pixel size (layout).
    pub fn blurred_wallpaper(&self, wall: Option<(&Bitmap, (u32, u32))>, bg: Color, position: i32, mw: u32, mh: u32, down: u32, sigma: f32) -> R<Bitmap> {
        let base = self.wallpaper_base(wall, bg, position, mw, mh, down)?;
        self.blurred_bitmap(&base, sigma / down as f32)
    }

    /// All blur radii for the same monitor share this exact downsample within a batch.
    pub fn wallpaper_base(&self, wall: Option<(&Bitmap, (u32, u32))>, bg: Color, position: i32, mw: u32, mh: u32, down: u32) -> R<Bitmap> {
        let (w, h) = (mw.div_ceil(down), mh.div_ceil(down));
        self.offscreen(w, h, |dc| unsafe {
            dc.d2d().Clear(Some(&bg));
            if let Some((b, (ow, oh))) = wall {
                let dst = wallpaper_rect(position, ow as f32, oh as f32, mw as f32, mh as f32);
                let s = 1.0 / down as f32;
                let dst = RectF {
                    left: dst.left * s,
                    top: dst.top * s,
                    right: dst.right * s,
                    bottom: dst.bottom * s,
                };
                dc.d2d().DrawBitmap(b, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            Ok(())
        })
    }

    /// Render a Gaussian-blurred copy at the bitmap's pixel size, extending the edge pixels.
    pub fn blurred_bitmap(&self, base: &Bitmap, sigma: f32) -> R<Bitmap> {
        let size = unsafe { base.GetPixelSize() };
        let effect = unsafe { self.rdc.CreateEffect(&CLSID_D2D1GaussianBlur)? };
        unsafe {
            effect.SetInput(0, base, true);
            effect.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes())?;
            effect.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &(D2D1_BORDER_MODE_HARD.0 as u32).to_le_bytes())?;
            effect.SetValue(
                D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &(D2D1_GAUSSIANBLUR_OPTIMIZATION_QUALITY.0 as u32).to_le_bytes(),
            )?;
        }
        let out = unsafe { effect.GetOutput()? };
        self.offscreen(size.width, size.height, |dc| unsafe {
            dc.d2d().DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            Ok(())
        })
    }

    /// The shadow of a desktop label as Explorer draws it (measured against Explorer's own labels):
    /// a soft glow around the glyphs and a dark drop shadow down and to the right. Only the shadow:
    /// the text itself is drawn live over it with ClearType (`draw_text_cleartype`), as Explorer
    /// does. Rendered once into a bitmap with `LABEL_MARGIN` DIPs around the layout box (`w` × `h`
    /// DIPs); `scale` = DIP → pixel.
    pub fn shadowed_label(&self, l: &TextLayout, w: f32, h: f32, scale: f32, _text: Color) -> R<Bitmap> {
        let m = LABEL_MARGIN;
        let (pw, ph) = (((w + 2.0 * m) * scale).ceil() as u32, ((h + 2.0 * m) * scale).ceil() as u32);
        let cl = self.texts_list(&[(l, 0.0, 0.0)], scale)?;
        self.shadow_picture(&cl, pw, ph, scale)
    }

    /// The shadows of many labels at once (`shadowed_label`'s, each the same): drawn side by side
    /// into shared pictures, a few effects and one render for all of them instead of for each
    /// (the first frame of a desktop with 779 labels spent 112 of 126 ms on its labels' shadows,
    /// 610 of 620 on a slow CPU). In the order given; (layout, `w`, `h` DIPs).
    pub fn shadowed_labels(&self, items: &[(TextLayout, f32, f32)], scale: f32) -> R<Vec<Shadow>> {
        // Pages of at most 2048 x 512 px, the labels in rows with room between them so no blur
        // reaches the next (the glow's blur: about 7.5 DIPs). Low ones: what the blurs are made
        // in is as big as the page, and a page goes only when no label on it is used.
        const PAGE: u32 = 2048;
        const PAGE_H: u32 = 512;
        let m = LABEL_MARGIN;
        let gap = (8.0 * scale).ceil() as u32;
        let mut out = Vec::with_capacity(items.len());
        let mut i = 0;
        while i < items.len() {
            let (mut x, mut y, mut row_h, mut page_w) = (0u32, 0u32, 0u32, 0u32);
            let mut placed: Vec<(usize, u32, u32, u32, u32)> = vec![];
            while i < items.len() {
                let (_, w, h) = &items[i];
                let (pw, ph) = (((w + 2.0 * m) * scale).ceil() as u32, ((h + 2.0 * m) * scale).ceil() as u32);
                if pw > PAGE || ph > PAGE_H {
                    break;
                }
                if x > 0 && x + pw > PAGE {
                    x = 0;
                    y += row_h + gap;
                    row_h = 0;
                }
                if y + ph > PAGE_H {
                    break;
                }
                placed.push((i, x, y, pw, ph));
                x += pw + gap;
                row_h = row_h.max(ph);
                page_w = page_w.max(x - gap);
                i += 1;
            }
            if placed.is_empty() {
                // Larger than a page: a picture of its own.
                let (l, w, h) = &items[i];
                let b = self.shadowed_label(l, *w, *h, scale, Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })?;
                let sz = unsafe { b.GetPixelSize() };
                out.push(Shadow { bmp: b, src: rect(0.0, 0.0, sz.width as f32, sz.height as f32) });
                i += 1;
                continue;
            }
            let texts: Vec<(&TextLayout, f32, f32)> = placed.iter().map(|&(j, x, y, ..)| (&items[j].0, x as f32, y as f32)).collect();
            let cl = self.texts_list(&texts, scale)?;
            let page = self.shadow_picture(&cl, page_w, y + row_h, scale)?;
            for &(_, x, y, pw, ph) in &placed {
                out.push(Shadow { bmp: page.clone(), src: rect(x as f32, y as f32, pw as f32, ph as f32) });
            }
        }
        Ok(out)
    }

    /// Labels' glyphs in black as a command list: each at `LABEL_MARGIN` DIPs inside its place,
    /// whose top-left is (x, y) px.
    fn texts_list(&self, texts: &[(&TextLayout, f32, f32)], scale: f32) -> R<ID2D1CommandList> {
        let m = LABEL_MARGIN;
        unsafe {
            let cl = self.rdc.CreateCommandList()?;
            self.rdc.SetTarget(&cl);
            self.rdc.BeginDraw();
            let dc = Dc::now(&self.rdc);
            let mut r = Ok(());
            for (l, x, y) in texts {
                self.rdc.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: *x, M32: *y });
                r = draw_text(&dc, l, m, m, Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
                if r.is_err() {
                    break;
                }
            }
            let e = self.rdc.EndDraw(None, None);
            self.rdc.SetTarget(None);
            self.rdc.SetTransform(&Matrix3x2::identity());
            r?;
            e?;
            cl.Close()?;
            Ok(cl)
        }
    }

    /// The shadow of the glyphs in `cl`, as a `pw` x `ph` px picture.
    fn shadow_picture(&self, cl: &ID2D1CommandList, pw: u32, ph: u32, scale: f32) -> R<Bitmap> {
        let id = Matrix3x2::identity();
        // (The names as a picture first: blurred as they are recorded, Direct2D takes longer and
        // about 6 MB more.)
        let glyphs = self.offscreen(pw, ph, |dc| unsafe {
            dc.d2d().DrawImage(cl, None, None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            Ok(())
        })?;
        // Blurred copies of the glyphs in black; `gain` > 1 strengthens the blur's core (the
        // alpha is scaled and clamped), which gives Explorer's dark edge right at the strokes.
        let shadow = |sigma: f32, gain: f32| -> R<ID2D1Image> {
            unsafe {
                let fx = self.rdc.CreateEffect(&CLSID_D2D1Shadow)?;
                fx.SetInput(0, &glyphs, true);
                fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(sigma * scale).to_le_bytes())?;
                let mut c = [0u8; 16];
                c[12..16].copy_from_slice(&1.0f32.to_le_bytes());
                fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &c)?;
                let cm = self.rdc.CreateEffect(&CLSID_D2D1ColorMatrix)?;
                cm.SetInput(0, &fx.GetOutput()?, true);
                #[rustfmt::skip]
                let m: [f32; 20] = [
                    1.0, 0.0, 0.0, 0.0,
                    0.0, 1.0, 0.0, 0.0,
                    0.0, 0.0, 1.0, 0.0,
                    0.0, 0.0, 0.0, gain,
                    0.0, 0.0, 0.0, 0.0,
                ];
                let mut mb = [0u8; 80];
                for (i, f) in m.iter().enumerate() {
                    mb[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
                }
                cm.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &mb)?;
                cm.SetValue(D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
                cm.GetOutput()
            }
        };
        let (glow, drop) = (shadow(2.5, 0.7)?, shadow(1.2, 2.0)?);
        // (Black all over: only how dark it is where is kept, a quarter of a colored picture.)
        let mut alpha = Self::props(true);
        alpha.pixelFormat.format = DXGI_FORMAT_A8_UNORM;
        Self::offscreen_in(&self.rdc, pw, ph, &alpha, |dc| unsafe {
            let dc = dc.d2d();
            dc.SetTransform(&id);
            dc.DrawImage(&glow, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            let off = Vector2 {
                X: scale.max(1.0).round(),
                Y: scale.max(1.0).round(),
            };
            dc.DrawImage(&drop, Some(&off), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            Ok(())
        })
    }

    pub fn text_format(&self, family: &str, size: f32, bold: bool) -> R<IDWriteTextFormat> {
        unsafe {
            let f = HSTRING::from(family);
            let tf = self.dwrite.CreateTextFormat(
                PCWSTR(f.as_ptr()),
                None,
                if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            Ok(tf)
        }
    }

    /// A text format of a given weight (DWRITE_FONT_WEIGHT: 300 light … 700 bold).
    pub fn text_format_weight(&self, family: &str, size: f32, weight: i32) -> R<IDWriteTextFormat> {
        unsafe {
            let f = HSTRING::from(family);
            self.dwrite.CreateTextFormat(PCWSTR(f.as_ptr()), None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!(""))
        }
    }

    /// A centered, wrapped label: at most `max_lines` lines with an ellipsis (0 = unlimited).
    pub fn label(&self, tf: &IDWriteTextFormat, text: &str, width: f32, line_h: f32, max_lines: u32, center: bool) -> R<TextLayout> {
        let key = (tf.as_raw() as usize, text.to_string(), width.to_bits(), line_h.to_bits(), max_lines, center);
        if let Some((l, _)) = self.labels.borrow().get(&key) {
            return Ok(l.clone());
        }
        let l = self.make_label(tf, text, width, line_h, max_lines, center)?;
        let mut c = self.labels.borrow_mut();
        if c.len() >= 512 {
            c.clear();
            list::forget_ink();
        }
        c.insert(key, (l.clone(), tf.clone()));
        Ok(l)
    }

    /// One-off label layout that bypasses the `labels` cache (e.g. diagnostics overlay changing every frame).
    pub fn label_uncached(&self, tf: &IDWriteTextFormat, text: &str, width: f32, line_h: f32, max_lines: u32, center: bool) -> R<TextLayout> {
        self.make_label(tf, text, width, line_h, max_lines, center)
    }

    /// Text formats are replaced (title font or size changed): their layouts go too.
    pub fn forget_labels(&self) {
        self.labels.borrow_mut().clear();
        list::forget_ink();
    }

    fn make_label(&self, tf: &IDWriteTextFormat, text: &str, width: f32, line_h: f32, max_lines: u32, center: bool) -> R<TextLayout> {
        unsafe {
            let s: Vec<u16> = text.encode_utf16().collect();
            let max_h = if max_lines == 0 { 10_000.0 } else { line_h * max_lines as f32 + 0.5 };
            let l = self.dwrite.CreateTextLayout(&s, tf, width, max_h)?;
            l.SetTextAlignment(if center { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING })?;
            l.SetWordWrapping(if max_lines == 1 { DWRITE_WORD_WRAPPING_NO_WRAP } else { DWRITE_WORD_WRAPPING_EMERGENCY_BREAK })?;
            if max_lines != 0 {
                let sign = self.dwrite.CreateEllipsisTrimmingSign(&l)?;
                let t = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                l.SetTrimming(&t, &sign)?;
            }
            Ok(l)
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        list::forget_device(&self.d2d);
    }
}

/// Where Windows puts a wallpaper of `iw`×`ih` on a `mw`×`mh` monitor (DWPOS_*). Tile is drawn as
/// "center" in Phase 1 (UNVERIFIED for tiled wallpapers).
pub fn wallpaper_rect(position: i32, iw: f32, ih: f32, mw: f32, mh: f32) -> RectF {
    if iw <= 0.0 || ih <= 0.0 {
        return RectF { left: 0.0, top: 0.0, right: mw, bottom: mh };
    }
    let (sw, sh) = (mw / iw, mh / ih);
    let fitted = |s: f32| {
        let (w, h) = (iw * s, ih * s);
        rect((mw - w) / 2.0, (mh - h) / 2.0, w, h)
    };
    match position {
        2 => rect(0.0, 0.0, mw, mh), // stretch
        3 => fitted(sw.min(sh)),     // fit
        0 | 1 => fitted(1.0),        // center (tile)
        _ => fitted(sw.max(sh)),     // fill, span
    }
}

/// A window still shows what a surface did when that left it (`Surface::come_back`).
pub struct Copied(#[allow(dead_code)] IDCompositionTarget);

pub struct Surface {
    _target: IDCompositionTarget,
    /// Another window showing the surface for now (boxes above windows).
    elsewhere: Option<IDCompositionTarget>,
    /// What its own window shows meanwhile (reused across `redraw_still`).
    still: Option<(IDCompositionVisual2, IDCompositionSurface)>,
    visual: IDCompositionVisual2,
    surface: Option<IDCompositionSurface>,
    sparse: bool,
    /// When backed by a sparse virtual surface, allows trimming empty transparent tiles.
    vsurf: Option<IDCompositionVirtualSurface>,
    /// Last tile rects retained on `vsurf` (avoids redundant Trim calls).
    trimmed: std::cell::RefCell<Option<Vec<RECT>>>,
    /// All of it has been drawn since it was made, and the last frame did not fail: parts of it
    /// can be drawn on their own (`show`).
    whole: std::cell::Cell<Option<std::time::Instant>>,
    /// What it shows, and the scale it was drawn at.
    shown: std::cell::RefCell<Option<(f32, List)>>,
    /// Its window, and the blurred glass behind it there.
    hwnd: HWND,
    live: std::cell::RefCell<Option<LiveGlass>>,
    /// (Tests: each frame's parts compared with it drawn whole.)
    check: Option<list::Check>,
    pub w: u32,
    pub h: u32,
}

impl Surface {
    pub fn new(gpu: &Gpu, hwnd: HWND, w: u32, h: u32, sparse: bool) -> R<Surface> {
        unsafe {
            let target = gpu.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = gpu.dcomp.CreateVisual()?;
            target.SetRoot(&visual)?;
            let mut s = Surface {
                _target: target,
                elsewhere: None,
                still: None,
                visual,
                surface: None,
                sparse,
                vsurf: None,
                trimmed: Default::default(),
                whole: std::cell::Cell::new(None),
                shown: Default::default(),
                hwnd,
                live: Default::default(),
                check: None,
                w: 0,
                h: 0,
            };
            s.resize(gpu, w, h)?;
            Ok(s)
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, w: u32, h: u32) -> R<()> {
        let (w, h) = (w.max(1), h.max(1));
        if w == self.w && h == self.h && self.surface.is_some() {
            return Ok(());
        }
        unsafe {
            let virtual_surface = self.sparse.then(|| {
                gpu.dcomp.CreateVirtualSurface(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED).ok()
            }).flatten();
            let s: IDCompositionSurface = match &virtual_surface {
                Some(vs) => vs.cast()?,
                None => gpu.dcomp.CreateSurface(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?,
            };
            self.visual.SetContent(&s)?;
            self.surface = Some(s);
            self.vsurf = virtual_surface;
            self.check = None;
            self.forget();
        }
        self.w = w;
        self.h = h;
        Ok(())
    }

    /// Show the surface in another window (`Some`, whose top-left is `offset` px from the
    /// surface's) instead of its own, or back in its own (`None`). Meanwhile its own window shows
    /// `still` (drawn once, in DIPs at `scale`), so it is not left empty (black). All of this shows
    /// with the next commit, together with the frame drawn for it: not the last one, elsewhere.
    pub fn retarget(&mut self, gpu: &Gpu, hwnd: Option<HWND>, offset: (i32, i32), still: Option<(f32, &dyn Fn(&Dc) -> R<()>)>) -> R<()> {
        unsafe {
            match hwnd {
                Some(h) => {
                    let t = gpu.dcomp.CreateTargetForHwnd(h, true)?;
                    // Finish the replacement before detaching the desktop. A failed allocation
                    // or draw must leave the live surface where it was.
                    let picture = if let Some((scale, f)) = still {
                        let v = gpu.dcomp.CreateVisual()?;
                        let s = gpu.dcomp.CreateSurface(self.w.max(1), self.h.max(1), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
                        Self::draw_in(&s, None, scale, |dc, _| f(&Dc::now(dc)))?;
                        v.SetContent(&s)?;
                        Some((v, s))
                    } else {
                        None
                    };
                    match &picture {
                        Some((v, _)) => self._target.SetRoot(v)?,
                        None => self._target.SetRoot(None::<&IDCompositionVisual>)?,
                    }
                    let moved = self.visual.SetOffsetX2(-offset.0 as f32)
                        .and_then(|_| self.visual.SetOffsetY2(-offset.1 as f32))
                        .and_then(|_| t.SetRoot(&self.visual));
                    if let Err(e) = moved {
                        let _ = self.retarget(gpu, None, (0, 0), None);
                        return Err(e);
                    }
                    self.elsewhere = Some(t);
                    self.still = picture;
                }
                None => {
                    if let Some(t) = self.elsewhere.take() {
                        // The other window may already be gone. Still reattach to our own.
                        let _ = t.SetRoot(None::<&IDCompositionVisual>);
                    }
                    self.still = None;
                    self.visual.SetOffsetX2(0.0)?;
                    self.visual.SetOffsetY2(0.0)?;
                    self._target.SetRoot(&self.visual)?;
                }
            }
            Ok(())
        }
    }

    /// Draw what its own window shows while the surface is elsewhere (see `retarget`) again.
    pub fn redraw_still(&self, gpu: &Gpu, scale: f32, f: &dyn Fn(&Dc) -> R<()>) -> R<()> {
        let Some((_, s)) = self.still.as_ref() else { return Ok(()) };
        Self::draw_in(s, None, scale, |dc, _| f(&Dc::now(dc)))?;
        gpu.commit()
    }

    /// Draw all of the surface, or one `part` of it (px): `f` draws the scene as for all of it, what
    /// it draws elsewhere is clipped away. The rest of the surface stays as it is.
    fn draw_in(s: &IDCompositionSurface, part: Option<&RECT>, scale: f32, f: impl FnOnce(&ID2D1DeviceContext, &Matrix3x2) -> R<()>) -> R<()> {
        unsafe {
            let mut off = POINT::default();
            let dc: ID2D1DeviceContext = s.BeginDraw(part.map(|p| p as *const RECT), &mut off)?;
            // (`off` is where the part's own top-left is.)
            let at = part.map_or((0, 0), |p| (p.left, p.top));
            if let Some(p) = part {
                dc.SetTransform(&Matrix3x2::identity());
                let (x, y) = (off.x as f32, off.y as f32);
                dc.PushAxisAlignedClip(&RectF { left: x, top: y, right: x + (p.right - p.left) as f32, bottom: y + (p.bottom - p.top) as f32 }, D2D1_ANTIALIAS_MODE_ALIASED);
            }
            let base = Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: (off.x - at.0) as f32, M32: (off.y - at.1) as f32 };
            dc.SetTransform(&base);
            dc.Clear(Some(&Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            #[cfg(debug_assertions)]
            if FAIL_DRAWS.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                FAIL_DRAWS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                // (A layer of nobody's taken off: Direct2D draws nothing after an error.)
                dc.PopLayer();
            }
            let r = f(&dc, &base);
            if part.is_some() {
                dc.PopAxisAlignedClip();
            }
            let e = end_draw(dc, s);
            r?;
            e
        }
    }
}

/// (Tests.) How many of the next surfaces drawn run into an error.
#[cfg(debug_assertions)]
pub static FAIL_DRAWS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// `s` is drawn. After an error (video memory full, say) Direct2D draws nothing more, and only the
/// context tells: `EndDraw` of the surface succeeds, and what was missing (the text, drawn last)
/// stayed missing.
pub(crate) fn end_draw(dc: ID2D1DeviceContext, s: &IDCompositionSurface) -> R<()> {
    unsafe {
        let drawn = dc.Flush(None, None);
        drop(dc);
        let ended = s.EndDraw();
        drawn.and(ended)
    }
}

/// Fill a rounded rect with a region of `bmp` that maps the bitmap (scaled by `scale`) to (0,0) of
/// the surface: the Mica backdrop of a box.
pub fn fill_with_backdrop(dc: &Dc, bmp: &Bitmap, scale: f32, offset: (f32, f32), r: RectF, radius: f32) -> R<()> {
    dc.fill(Shape::Round(r, radius), backdrop_paint(bmp, scale, offset, 1.0))
}

pub fn backdrop_paint(bmp: &Bitmap, scale: f32, offset: (f32, f32), alpha: f32) -> Paint {
    let m = Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: offset.0, M32: offset.1 };
    Paint::Bitmap { b: bmp.clone(), m, alpha, cubic: false }
}

pub fn fill_round(dc: &Dc, r: RectF, radius: f32, c: Color) -> R<()> {
    dc.fill(Shape::Round(r, radius), c)
}

pub fn stroke_round(dc: &Dc, r: RectF, radius: f32, c: Color, width: f32) -> R<()> {
    dc.stroke(Shape::Round(r, radius), c, width, None)
}

pub fn fill_rect(dc: &Dc, r: RectF, c: Color) -> R<()> {
    dc.fill(Shape::Rect(r), c)
}

/// A bitmap stretched over `dst` with rounded corners (a game's cover).
pub fn draw_bitmap_round(dc: &Dc, b: &Bitmap, dst: RectF, radius: f32, opacity: f32) -> R<()> {
    let sz = unsafe { b.GetSize() };
    if sz.width <= 0.0 || sz.height <= 0.0 {
        return Ok(());
    }
    let m = Matrix3x2 { M11: (dst.right - dst.left) / sz.width, M12: 0.0, M21: 0.0, M22: (dst.bottom - dst.top) / sz.height, M31: dst.left, M32: dst.top };
    dc.fill(Shape::Round(dst, radius), Paint::Bitmap { b: b.clone(), m, alpha: opacity.clamp(0.0, 1.0), cubic: true })
}

pub fn draw_bitmap(dc: &Dc, b: &Bitmap, dst: RectF, opacity: f32) {
    dc.bitmap(b, dst, None, opacity);
}

/// A label's shadow (`Gpu::shadowed_labels`): its part, in px, of a picture it may share with
/// other labels' shadows.
#[derive(Clone)]
pub struct Shadow {
    pub bmp: Bitmap,
    pub src: RectF,
}

/// A label's shadow under the label at (`x`, `y`) DIPs (its picture has `LABEL_MARGIN` around it).
pub fn draw_shadow(dc: &Dc, s: &Shadow, x: f32, y: f32, scale: f32, opacity: f32) {
    let _ = draw_shadow_color(dc, s, x, y, scale, rgba(0, 0, 0, opacity));
}

/// Reuse the cached softness of this label's part of the atlas for any shadow color.
pub fn draw_shadow_color(dc: &Dc, s: &Shadow, x: f32, y: f32, scale: f32, color: Color) -> R<()> {
    if !scale.is_finite() || scale <= 0.0 || color.a <= 0.0 {
        return Ok(());
    }
    let m = LABEL_MARGIN;
    let dst = rect(x - m, y - m, (s.src.right - s.src.left) / scale, (s.src.bottom - s.src.top) / scale);
    // (It holds only how dark it is where: such a picture can fill, not be drawn.)
    dc.masked(&s.bmp, dst, Some(s.src), Paint::Solid(color))
}

/// The whole pixel nearest to `y` DIPs. For the line text stands on: Direct2D puts that on a whole pixel, and
/// one halfway between two went up or down with where in graphics memory it was drawn that time.
pub fn on_pixel(y: f32, scale: f32) -> f32 {
    // (A hair more, so that 225.4999 and 225.5 are the same.)
    (y * scale + 0.501).floor() / scale
}

pub fn draw_text(dc: &Dc, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
    dc.text(l, x, y, c, false, None)
}

/// A shadow under text that `draw_text` then draws: emoji have no colors of their own in it.
pub fn draw_text_shadow(dc: &Dc, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
    dc.text_shadow(l, x, y, c)
}

/// Text with ClearType (colored subpixel edges), as Explorer draws desktop labels. Only over
/// opaque pixels (the wallpaper or a box we drew): ClearType needs to know the background.
pub fn draw_text_cleartype(dc: &Dc, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
    dc.text(l, x, y, c, true, None)
}

/// Label with Explorer-like legibility on the bare wallpaper: a soft dark shadow, then the text.
pub fn draw_text_shadowed(dc: &Dc, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
    draw_text_with_shadow(dc, l, x, y, c, rgba(0, 0, 0, 1.0))
}

pub fn draw_text_with_shadow(dc: &Dc, l: &TextLayout, x: f32, y: f32, c: Color, shadow: Color) -> R<()> {
    draw_text_shadow(dc, l, x + 1.0, y + 1.0, Color { a: 0.75 * shadow.a, ..shadow })?;
    draw_text_shadow(dc, l, x, y + 0.5, Color { a: 0.35 * shadow.a, ..shadow })?;
    draw_text(dc, l, x, y, c)
}

/// Text with a soft shadow, drawn live (a few letters: many faint copies around it, as a blur).
pub fn draw_text_soft(dc: &Dc, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
    draw_text_soft_color(dc, l, x, y, c, rgba(0, 0, 0, 1.0))
}

pub fn draw_text_soft_color(dc: &Dc, l: &TextLayout, x: f32, y: f32, c: Color, shadow: Color) -> R<()> {
    for (rad, a) in [(2.6f32, 0.028f32), (1.7, 0.05), (0.8, 0.08)] {
        for k in 0..8 {
            let t = k as f32 * std::f32::consts::FRAC_PI_4;
            draw_text_shadow(dc, l, x + rad * t.cos(), y + 0.8 + rad * t.sin(), Color { a: a * c.a * shadow.a, ..shadow })?;
        }
    }
    draw_text(dc, l, x, y, c)
}

pub fn text_height(l: &TextLayout) -> f32 {
    unsafe {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.height
    }
}

/// Where a layout's ink is, from where it is drawn (its glyphs' black boxes: a glyph from an
/// icon font sits anywhere in its line box). None: nothing visible.
pub fn ink_rect(l: &TextLayout) -> Option<RectF> {
    unsafe {
        let o = l.GetOverhangMetrics().ok()?;
        let r = RectF { left: -o.left, top: -o.top, right: l.GetMaxWidth() + o.right, bottom: l.GetMaxHeight() + o.bottom };
        (r.right > r.left && r.bottom > r.top && r.left > -1e6 && r.right < 1e6).then_some(r)
    }
}

/// Width of the text including trailing spaces (for a one-line text field).
pub fn text_width(l: &TextLayout) -> f32 {
    unsafe {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.widthIncludingTrailingWhitespace
    }
}

/// X of the caret before UTF-16 position `pos`, relative to the layout's origin.
pub fn caret_x(l: &TextLayout, pos: u32) -> f32 {
    unsafe {
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        let _ = l.HitTestTextPosition(pos, false, &mut x, &mut y, &mut m);
        x
    }
}

/// The box around what a text draws, from where it is drawn.
pub fn text_ink(l: &TextLayout) -> RectF {
    list::ink(l)
}

/// UTF-16 caret position nearest to `x` (relative to the layout's origin).
pub fn caret_at(l: &TextLayout, x: f32) -> u32 {
    unsafe {
        let (mut trailing, mut inside) = (windows::core::BOOL(0), windows::core::BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        if l.HitTestPoint(x, 1.0, &mut trailing, &mut inside, &mut m).is_err() {
            return 0;
        }
        m.textPosition + if trailing.as_bool() { m.length } else { 0 }
    }
}

/// Draw `f` scaled by `s` around (`cx`, `cy`).
pub fn scaled<T>(dc: &Dc, cx: f32, cy: f32, s: f32, f: impl FnOnce() -> R<T>) -> R<T> {
    dc.moved(&Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: cx * (1.0 - s), M32: cy * (1.0 - s) }, f)
}

/// Draw `f` moved by (`dx`, `dy`).
pub fn translated<T>(dc: &Dc, dx: f32, dy: f32, f: impl FnOnce() -> R<T>) -> R<T> {
    if dx == 0.0 && dy == 0.0 {
        return f();
    }
    dc.moved(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: dx, M32: dy }, f)
}

/// Draw what follows at `opacity` (within `bounds`) until `pop_layer`.
pub fn push_layer(dc: &Dc, bounds: RectF, opacity: f32) -> R<()> {
    dc.push_layer(Layer { bounds, opacity, mask: None, fade: None })
}

pub fn pop_layer(dc: &Dc) {
    dc.pop_layer();
}

pub fn push_clip(dc: &Dc, r: RectF) {
    dc.push_clip(r);
}

pub fn pop_clip(dc: &Dc) {
    dc.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D11on12::D3D11On12CreateDevice;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    #[test]
    fn a_failed_desktop_picture_does_not_move_the_live_surface() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let gpu = Gpu::again(true).unwrap();
            let window = || CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_POPUP, 0, 0, 64, 64, None, None, None, None).unwrap();
            let (desktop, above) = (window(), window());
            let mut s = Surface::new(&gpu, desktop, 64, 64, false).unwrap();
            let fail = |_: &Dc| Err(windows::Win32::Foundation::E_FAIL.into());
            assert!(s.retarget(&gpu, Some(above), (2, 4), Some((1.0, &fail))).is_err());
            assert!(s.elsewhere.is_none() && s.still.is_none());
            gpu.commit_and_wait().unwrap();
            s.retarget(&gpu, Some(above), (2, 4), Some((1.0, &|_| Ok(())))).unwrap();
            assert!(s.elsewhere.is_some() && s.still.is_some());
            s.retarget(&gpu, None, (0, 0), None).unwrap();
            assert!(s.elsewhere.is_none() && s.still.is_none());
            drop(s);
            DestroyWindow(above).unwrap();
            DestroyWindow(desktop).unwrap();
        }
    }

    /// A widget's part is drawn again somewhere else in graphics memory each time: its text must not move
    /// up or down by that. (The weather's second day stood at 225.5 and jumped.)
    #[test]
    fn text_stays_where_it_is_wherever_it_is_drawn() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let gpu = Gpu::again(true).unwrap();
            let l = gpu.text_format("Segoe UI", 14.0, false).and_then(|f| gpu.label_uncached(&f, "Tue", 60.0, 20.0, 1, false)).unwrap();
            let mut m = [DWRITE_LINE_METRICS::default(); 1];
            l.GetLineMetrics(Some(&mut m), &mut 0).unwrap();
            // Where its first row of ink is, for a line at `y` drawn from `origin` on.
            let ink = |y: f32, origin: f32| {
                let b = gpu.offscreen(40, 40, |dc| dc.moved(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: origin }, || draw_text(dc, &l, 0.0, y - m[0].baseline, rgba(255, 255, 255, 1.0)))).unwrap();
                let (w, _, px) = gpu.pixels_of(&b).unwrap();
                px.chunks_exact(w as usize * 4).position(|row| row.iter().any(|v| *v > 60)).map(|r| r as f32 - origin)
            };
            let at = |i: f32| 170.0 + 5.0 + i * ((162.0 - 10.0) / 5.0) + (162.0 - 10.0) / 10.0 + 14.0 * 0.35;
            let mut loose = 0;
            for i in 0..5 {
                let y = at(i as f32);
                // (What the parts' places in memory do to the numbers: a sum that is a hair off.)
                let all = |y: f32| {
                    let mut v: Vec<_> = [-1e-4f32, -3e-5, 0.0, 3e-5, 1e-4].iter().map(|d| ink(y + d, 20.0 - y.floor()).map(|r| r.round() as i32)).collect();
                    v.dedup();
                    v.len()
                };
                loose += usize::from(all(y) > 1);
                assert_eq!(all(on_pixel(y, 1.0)), 1, "day {i} at {y}");
            }
            assert_eq!(loose, 1, "it is no longer the case this was made for");
            for s in [1.0, 1.25, 1.5, 1.75, 2.0] {
                for i in 0..400 {
                    let y = i as f32 * 0.37;
                    let p = on_pixel(y, s) * s;
                    assert!((p - p.round()).abs() < 1e-3 && (on_pixel(y, s) - y).abs() <= 0.51 / s);
                }
            }
        }
    }

    /// Direct2D draws nothing after an error, and a surface's `EndDraw` succeeds all the same.
    #[test]
    fn an_error_while_drawing_is_told() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let (gpu, other) = (Gpu::again(true).unwrap(), Gpu::again(true).unwrap());
            let s = gpu.dcomp.CreateSurface(64, 64, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED).unwrap();
            assert!(Surface::draw_in(&s, None, 1.0, |_, _| Ok(())).is_ok());
            // (A picture of another device's cannot be drawn.)
            let foreign = other.offscreen(8, 8, |_| Ok(())).unwrap();
            let r = Surface::draw_in(&s, None, 1.0, |dc, _| {
                dc.DrawBitmap(&foreign, None, 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                Ok(())
            });
            assert!(r.is_err());
            // The next frame is not harmed by it.
            assert!(Surface::draw_in(&s, None, 1.0, |_, _| Ok(())).is_ok());
        }
    }

    /// A device taken away (Windows' software one, which Direct3D 12 can be told to remove; the
    /// PC's own is left alone): known from the event and from the device.
    #[test]
    fn a_removed_device_is_noticed() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let dxgi: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let warp: IDXGIAdapter = dxgi.EnumWarpAdapter().unwrap();
            let mut d12: Option<ID3D12Device5> = None;
            D3D12CreateDevice(&warp, D3D_FEATURE_LEVEL_11_0, &mut d12).unwrap();
            let d12 = d12.unwrap();
            let queue: ID3D12CommandQueue = d12.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let mut d11 = None;
            D3D11On12CreateDevice(&d12, D3D11_CREATE_DEVICE_BGRA_SUPPORT.0 as u32, None, Some(&[Some(queue.cast().unwrap())]), 0, Some(&mut d11), None, None).unwrap();
            let gpu = Gpu::with_device(d11.unwrap(), Factories::new().unwrap()).unwrap();

            let event = CreateEventW(None, true, false, None).unwrap();
            let registration = gpu.signal_when_lost(event).unwrap();
            assert!(gpu.lost().is_none());
            assert_eq!(WaitForSingleObject(event, 0), WAIT_TIMEOUT);

            d12.RemoveDevice();

            assert_eq!(WaitForSingleObject(event, 5000), WAIT_OBJECT_0);
            assert!(device_lost(&gpu.lost().unwrap()), "{:?}", gpu.lost());
            drop(registration);
            let _ = CloseHandle(event);
        }
    }
}

/// Whether a font of this name is on this PC.
pub fn has_font(name: &str) -> bool {
    let there = || -> R<bool> {
        unsafe {
            let f: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut all = None;
            f.GetSystemFontCollection(&mut all, false)?;
            let (mut i, mut there) = (0, windows::core::BOOL(0));
            if let Some(all) = all {
                all.FindFamilyName(&HSTRING::from(name), &mut i, &mut there)?;
            }
            Ok(there.as_bool())
        }
    };
    there().unwrap_or(false)
}

#[cfg(test)]
mod audit_backend {
    use super::*;
    #[test]
    fn audit_forced_warp_never_calls_hardware() {
        let mut opened = Vec::new();
        let (_, software) = select_device(Backend::HardwareOrSoftware, true, |sw| { opened.push(sw); Ok(()) }).unwrap();
        assert_eq!((opened, software), (vec![true], true));
    }
    #[test]
    fn audit_normal_start_uses_hardware_then_falls_back_only_if_needed() {
        let mut opened = Vec::new();
        select_device(Backend::HardwareOrSoftware, false, |sw| { opened.push(sw); Ok(()) }).unwrap();
        assert_eq!(opened, [false]);
        opened.clear();
        select_device(Backend::HardwareOrSoftware, false, |sw| {
            opened.push(sw); if sw { Ok(()) } else { Err(windows::Win32::Foundation::E_FAIL.into()) }
        }).unwrap();
        assert_eq!(opened, [false, true]);
        assert!(select_device(Backend::Hardware, true, |_| -> R<()> { panic!("unexpected adapter open") }).is_err());
    }
    #[test]
    fn audit_late_recovery_uses_software_after_downstream_failure() {
        let mut opened = Vec::new();
        for n in 0..6 {
            let (_, sw) = select_device(retry_backend(n >= 3), false, |sw| { opened.push(sw); Ok(()) }).unwrap();
            // The hardware D3D object exists, but creating its presentation surface always fails.
            if sw { break; }
        }
        assert_eq!(opened, [false, false, false, true]);
    }
}
