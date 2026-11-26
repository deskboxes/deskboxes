//! Rendering (docs/ARCHITECTURE.md §4): one D3D11 device, a Direct2D device, a DirectComposition
//! desktop device; one composition surface per window. Mica is emulated from the blurred wallpaper
//! (DWM backdrops do not apply to a child of Progman).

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
pub use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1 as Bitmap, ID2D1DeviceContext as Dc};
pub use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout as TextLayout;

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

pub struct Gpu {
    pub factory: ID2D1Factory1,
    pub d2d: ID2D1Device,
    /// Resource context: bitmaps and effects created here are usable by every surface's context.
    pub rdc: ID2D1DeviceContext,
    pub dcomp: IDCompositionDesktopDevice,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
    /// Short round dashes (outlines drawn in privacy mode).
    pub dash: ID2D1StrokeStyle,
    /// Text layouts made by `label`, reused: titles, tabs and letters are drawn every frame and
    /// making a layout costs far more than drawing it.
    labels: std::cell::RefCell<std::collections::HashMap<(usize, String, u32, u32, u32, bool), TextLayout>>,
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

/// A photo for the photos widget, decoded like `decode_image_cpu` and turned upright as its EXIF
/// orientation says (a phone's portrait shot is stored sideways).
pub fn decode_photo_cpu(path: &str, scale_for: impl FnOnce(u32, u32) -> f32) -> R<IconImage> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let p = HSTRING::from(path);
        let dec = wic.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let orient = (|| -> Option<u16> {
            let q = frame.GetMetadataQueryReader().ok()?;
            let mut pv = windows::Win32::System::Com::StructuredStorage::PROPVARIANT::default();
            q.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut pv).ok()?;
            let v = &pv.Anonymous.Anonymous;
            (v.vt == windows::Win32::System::Variant::VT_UI2).then(|| v.Anonymous.uiVal)
        })()
        .unwrap_or(1);
        let scale = scale_for(w, h).min(1.0);
        let mut src: IWICBitmapSource = frame.cast()?;
        if scale < 0.999 {
            let sc = wic.CreateBitmapScaler()?;
            sc.Initialize(&src, ((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1), WICBitmapInterpolationModeFant)?;
            src = sc.cast()?;
        }
        let t = match orient {
            2 => Some(WICBitmapTransformFlipHorizontal),
            3 => Some(WICBitmapTransformRotate180),
            4 => Some(WICBitmapTransformFlipVertical),
            5 => Some(WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0)),
            6 => Some(WICBitmapTransformRotate90),
            7 => Some(WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0)),
            8 => Some(WICBitmapTransformRotate270),
            _ => None,
        };
        if let Some(t) = t {
            let fr = wic.CreateBitmapFlipRotator()?;
            fr.Initialize(&src, t)?;
            src = fr.cast()?;
        }
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let (mut sw, mut sh) = (0u32, 0u32);
        conv.GetSize(&mut sw, &mut sh)?;
        let mut bgra = vec![0u8; (sw as usize) * (sh as usize) * 4];
        conv.CopyPixels(std::ptr::null(), sw * 4, &mut bgra)?;
        Ok(IconImage { w: sw, h: sh, bgra })
    }
}

/// The D3D11 device being made on a thread of its own (`start_device`).
pub struct PendingDevice(std::thread::JoinHandle<R<SendDevice>>);
struct SendDevice(ID3D11Device);
// A D3D11 device is free-threaded; it is only handed over to the thread that uses it.
unsafe impl Send for SendDevice {}

/// Start making the D3D11 device now, for `Gpu::from_pending` later. It is the slow part of
/// starting: ~40 ms (the graphics driver loading), and 135-770 ms at sign-in on the dev PC,
/// while the rest of the start (the window, the snapshot, the wallpaper) is a few ms of other
/// work that can go on meanwhile.
pub fn start_device() -> PendingDevice {
    PendingDevice(std::thread::spawn(|| create_device().map(SendDevice)))
}

fn create_device() -> R<ID3D11Device> {
    unsafe {
        let mut dev: Option<ID3D11Device> = None;
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        if D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, None).is_err() {
            // No usable GPU (VM, driver reset): WARP keeps the desktop working.
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)?;
        }
        dev.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
    }
}

impl Gpu {
    pub fn new() -> R<Gpu> {
        Self::with_device(create_device()?)
    }

    /// The device `start_device` made (waited for if it is still being made).
    pub fn from_pending(p: PendingDevice) -> R<Gpu> {
        let dev = p.0.join().map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))??;
        Self::with_device(dev.0)
    }

    fn with_device(dev: ID3D11Device) -> R<Gpu> {
        unsafe {
            let dxgi: IDXGIDevice = dev.cast()?;
            // At most one frame queued ahead of the GPU: when a slower GPU falls behind, the
            // picture (a selection rectangle, a dragged box) trails the pointer by one frame, not
            // three.
            if let Ok(d1) = dxgi.cast::<IDXGIDevice1>() {
                let _ = d1.SetMaximumFrameLatency(1);
            }
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi)?;
            let rdc = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice2(&d2d)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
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
                factory,
                d2d,
                rdc,
                dcomp,
                dwrite,
                wic,
                dash,
                labels: Default::default(),
            })
        }
    }

    pub fn commit(&self) -> R<()> {
        unsafe { self.dcomp.Commit() }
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

    /// Decode an image file with WIC into a premultiplied bitmap.
    pub fn load_image(&self, path: &str) -> R<Bitmap> {
        self.load_image_scaled(path, 1.0).map(|(b, _)| b)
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
    pub fn offscreen(&self, w: u32, h: u32, f: impl FnOnce(&ID2D1DeviceContext) -> R<()>) -> R<Bitmap> {
        unsafe {
            let bmp = self.rdc.CreateBitmap(D2D_SIZE_U { width: w.max(1), height: h.max(1) }, None, 0, &Self::props(true))?;
            self.rdc.SetTarget(&bmp);
            self.rdc.BeginDraw();
            self.rdc.Clear(Some(&Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            let r = f(&self.rdc);
            let e = self.rdc.EndDraw(None, None);
            self.rdc.SetTarget(None);
            r?;
            e?;
            Ok(bmp)
        }
    }

    /// Draw `f` (in DIPs, `origin` at the top-left, `scale` DIP → pixel) into `w`×`h` pixels and
    /// read them back: premultiplied BGRA, top-down rows of `w * 4` bytes.
    pub fn render_pixels(&self, w: u32, h: u32, scale: f32, origin: (f32, f32), f: impl FnOnce(&ID2D1DeviceContext) -> R<()>) -> R<Vec<u8>> {
        let (w, h) = (w.max(1), h.max(1));
        let target = self.offscreen(w, h, |dc| unsafe {
            dc.SetTransform(&Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: -origin.0 * scale,
                M32: -origin.1 * scale,
            });
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let r = f(dc);
            dc.SetTransform(&Matrix3x2::identity());
            r
        })?;
        unsafe {
            let mut p = Self::props(false);
            p.bitmapOptions = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let read = self.rdc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &p)?;
            read.CopyFromBitmap(None, &target, None)?;
            let m = read.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                out.extend_from_slice(std::slice::from_raw_parts(m.bits.add((y * m.pitch) as usize), (w * 4) as usize));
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
            let mb: Vec<u8> = m.iter().flat_map(|f| f.to_le_bytes()).collect();
            gray.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &mb)?;
            gray.SetValue(D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            let tt = self.rdc.CreateEffect(&CLSID_D2D1TableTransfer)?;
            tt.SetInput(0, &gray.GetOutput()?, true);
            let table = |f: fn(&Color) -> f32| -> Vec<u8> { ramp.iter().map(f).flat_map(|v| v.clamp(0.0, 1.0).to_le_bytes()).collect() };
            tt.SetValue(D2D1_TABLETRANSFER_PROP_RED_TABLE.0 as u32, D2D1_PROPERTY_TYPE_BLOB, &table(|c| c.r))?;
            tt.SetValue(D2D1_TABLETRANSFER_PROP_GREEN_TABLE.0 as u32, D2D1_PROPERTY_TYPE_BLOB, &table(|c| c.g))?;
            tt.SetValue(D2D1_TABLETRANSFER_PROP_BLUE_TABLE.0 as u32, D2D1_PROPERTY_TYPE_BLOB, &table(|c| c.b))?;
            tt.SetValue(D2D1_TABLETRANSFER_PROP_ALPHA_DISABLE.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            tt.SetValue(D2D1_TABLETRANSFER_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            let out = tt.GetOutput()?;
            self.offscreen(sz.width, sz.height, |dc| {
                dc.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                Ok(())
            })
        }
    }

    /// Read a bitmap's pixels back (premultiplied BGRA rows), drawn at its own size.
    pub fn pixels_of(&self, b: &Bitmap) -> R<(u32, u32, Vec<u8>)> {
        let sz = unsafe { b.GetPixelSize() };
        let px = self.render_pixels(sz.width, sz.height, 1.0, (0.0, 0.0), |dc| unsafe {
            dc.DrawBitmap(b, None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            Ok(())
        })?;
        Ok((sz.width, sz.height, px))
    }

    /// The wallpaper as Windows lays it out on a monitor of `mw`×`mh` px, downscaled by `down`, then
    /// Gaussian-blurred with `sigma` (in full-size px). `position` = DWPOS_*; `wall` None = solid.
    /// `wall` may be a scaled-down decode: `orig` is the image's original pixel size (layout).
    pub fn blurred_wallpaper(&self, wall: Option<(&Bitmap, (u32, u32))>, bg: Color, position: i32, mw: u32, mh: u32, down: u32, sigma: f32) -> R<Bitmap> {
        let (w, h) = (mw.div_ceil(down), mh.div_ceil(down));
        let base = self.offscreen(w, h, |dc| unsafe {
            dc.Clear(Some(&bg));
            if let Some((b, (ow, oh))) = wall {
                let dst = wallpaper_rect(position, ow as f32, oh as f32, mw as f32, mh as f32);
                let s = 1.0 / down as f32;
                let dst = RectF {
                    left: dst.left * s,
                    top: dst.top * s,
                    right: dst.right * s,
                    bottom: dst.bottom * s,
                };
                dc.DrawBitmap(b, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            Ok(())
        })?;
        let effect = unsafe { self.rdc.CreateEffect(&CLSID_D2D1GaussianBlur)? };
        unsafe {
            effect.SetInput(0, &base, true);
            effect.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(sigma / down as f32).to_le_bytes())?;
            effect.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &(D2D1_BORDER_MODE_HARD.0 as u32).to_le_bytes())?;
            effect.SetValue(
                D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &(D2D1_GAUSSIANBLUR_OPTIMIZATION_QUALITY.0 as u32).to_le_bytes(),
            )?;
        }
        let out = unsafe { effect.GetOutput()? };
        self.offscreen(w, h, |dc| unsafe {
            dc.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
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
        // Pages of at most 2048 x 2048 px (a texture any device takes), the labels in rows with
        // room between them so no blur reaches the next (the glow's blur: about 7.5 DIPs).
        const PAGE: u32 = 2048;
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
                if pw > PAGE || ph > PAGE {
                    break;
                }
                if x > 0 && x + pw > PAGE {
                    x = 0;
                    y += row_h + gap;
                    row_h = 0;
                }
                if y + ph > PAGE {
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
            let mut r = Ok(());
            for (l, x, y) in texts {
                self.rdc.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: *x, M32: *y });
                r = draw_text(&self.rdc, l, m, m, Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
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
        // Blurred copies of the glyphs in black; `gain` > 1 strengthens the blur's core (the
        // alpha is scaled and clamped), which gives Explorer's dark edge right at the strokes.
        let shadow = |sigma: f32, gain: f32| -> R<ID2D1Image> {
            unsafe {
                let fx = self.rdc.CreateEffect(&CLSID_D2D1Shadow)?;
                fx.SetInput(0, cl, true);
                fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(sigma * scale).to_le_bytes())?;
                let c: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0].iter().flat_map(|f| f.to_le_bytes()).collect();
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
                let mb: Vec<u8> = m.iter().flat_map(|f| f.to_le_bytes()).collect();
                cm.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &mb)?;
                cm.SetValue(D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
                cm.GetOutput()
            }
        };
        let (glow, drop) = (shadow(2.5, 0.7)?, shadow(1.2, 2.0)?);
        self.offscreen(pw, ph, |dc| unsafe {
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
        if let Some(l) = self.labels.borrow().get(&key) {
            return Ok(l.clone());
        }
        let l = self.make_label(tf, text, width, line_h, max_lines, center)?;
        let mut c = self.labels.borrow_mut();
        if c.len() > 6000 {
            c.clear();
        }
        c.insert(key, l.clone());
        Ok(l)
    }

    /// Text formats are replaced (title font or size changed): their layouts go too.
    pub fn forget_labels(&self) {
        self.labels.borrow_mut().clear();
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

    pub fn rounded_geometry(&self, r: RectF, radius: f32) -> R<ID2D1RoundedRectangleGeometry> {
        unsafe {
            self.factory.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: radius,
                radiusY: radius,
            })
        }
    }
}

/// Where Windows puts a wallpaper of `iw`×`ih` on a `mw`×`mh` monitor (DWPOS_*). Tile is drawn as
/// "center" in Phase 1 (UNVERIFIED for tiled wallpapers).
pub fn wallpaper_rect(position: i32, iw: f32, ih: f32, mw: f32, mh: f32) -> RectF {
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

pub struct Surface {
    _target: IDCompositionTarget,
    /// Another window showing the surface for now (boxes above windows).
    elsewhere: Option<IDCompositionTarget>,
    /// What its own window shows meanwhile.
    still: Option<IDCompositionVisual2>,
    visual: IDCompositionVisual2,
    surface: Option<IDCompositionSurface>,
    pub w: u32,
    pub h: u32,
}

impl Surface {
    pub fn new(gpu: &Gpu, hwnd: HWND, w: u32, h: u32) -> R<Surface> {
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
                w: 0,
                h: 0,
            };
            s.resize(gpu, w, h)?;
            Ok(s)
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, w: u32, h: u32) -> R<()> {
        if w == self.w && h == self.h && self.surface.is_some() {
            return Ok(());
        }
        unsafe {
            let s = gpu.dcomp.CreateSurface(w.max(1), h.max(1), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
            self.visual.SetContent(&s)?;
            self.surface = Some(s);
        }
        self.w = w;
        self.h = h;
        Ok(())
    }

    /// Show the surface in another window (`Some`, whose top-left is `offset` px from the
    /// surface's) instead of its own, or back in its own (`None`). Meanwhile its own window shows
    /// `still` (drawn once, in DIPs at `scale`), so it is not left empty (black).
    pub fn retarget(&mut self, gpu: &Gpu, hwnd: Option<HWND>, offset: (i32, i32), still: Option<(f32, &dyn Fn(&ID2D1DeviceContext) -> R<()>)>) -> R<()> {
        unsafe {
            match hwnd {
                Some(h) => {
                    let t = gpu.dcomp.CreateTargetForHwnd(h, true)?;
                    self._target.SetRoot(None::<&IDCompositionVisual>)?;
                    self.visual.SetOffsetX2(-offset.0 as f32)?;
                    self.visual.SetOffsetY2(-offset.1 as f32)?;
                    t.SetRoot(&self.visual)?;
                    self.elsewhere = Some(t);
                    if let Some((scale, f)) = still {
                        let v = gpu.dcomp.CreateVisual()?;
                        let s = gpu.dcomp.CreateSurface(self.w.max(1), self.h.max(1), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
                        let mut off = POINT::default();
                        let dc: ID2D1DeviceContext = s.BeginDraw(None, &mut off)?;
                        dc.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: off.x as f32, M32: off.y as f32 });
                        dc.Clear(Some(&Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                        let r = f(&dc);
                        let e = s.EndDraw();
                        if r.and(e).is_ok() {
                            v.SetContent(&s)?;
                            self._target.SetRoot(&v)?;
                            self.still = Some(v);
                        }
                    }
                }
                None => {
                    if let Some(t) = self.elsewhere.take() {
                        t.SetRoot(None::<&IDCompositionVisual>)?;
                    }
                    self.still = None;
                    self.visual.SetOffsetX2(0.0)?;
                    self.visual.SetOffsetY2(0.0)?;
                    self._target.SetRoot(&self.visual)?;
                }
            }
            gpu.commit()
        }
    }

    /// Draw what its own window shows while the surface is elsewhere (see `retarget`) again.
    pub fn redraw_still(&self, gpu: &Gpu, scale: f32, f: &dyn Fn(&ID2D1DeviceContext) -> R<()>) -> R<()> {
        let Some(v) = self.still.as_ref() else { return Ok(()) };
        unsafe {
            let s = gpu.dcomp.CreateSurface(self.w.max(1), self.h.max(1), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
            let mut off = POINT::default();
            let dc: ID2D1DeviceContext = s.BeginDraw(None, &mut off)?;
            dc.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: off.x as f32, M32: off.y as f32 });
            dc.Clear(Some(&Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let r = f(&dc);
            s.EndDraw()?;
            r?;
            v.SetContent(&s)?;
            gpu.commit()
        }
    }

    /// Redraw the whole surface (Phase 1: full redraws; dirty rects are a Phase 2 optimization).
    /// `scale` = DIP → pixel factor; callers draw in DIPs.
    pub fn draw(&self, scale: f32, f: impl FnOnce(&ID2D1DeviceContext) -> R<()>) -> R<()> {
        let Some(s) = &self.surface else { return Ok(()) };
        unsafe {
            let mut off = POINT::default();
            let dc: ID2D1DeviceContext = s.BeginDraw(None, &mut off)?;
            dc.SetTransform(&Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: off.x as f32,
                M32: off.y as f32,
            });
            dc.Clear(Some(&Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let r = f(&dc);
            let e = s.EndDraw();
            r?;
            e
        }
    }
}

/// Fill a rounded rect with a region of `bmp` that maps the bitmap (scaled by `scale`) to (0,0) of
/// the surface: the Mica backdrop of a box.
pub fn fill_with_backdrop(dc: &ID2D1DeviceContext, bmp: &Bitmap, scale: f32, offset: (f32, f32), r: RectF, radius: f32) -> R<()> {
    unsafe {
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        let br = dc.CreateBitmapBrush(bmp, Some(&props), None)?;
        br.SetTransform(&Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: offset.0,
            M32: offset.1,
        });
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: radius,
                radiusY: radius,
            },
            &br,
        );
        Ok(())
    }
}

/// An icon as frosted glass: the blurred wallpaper (`backdrop`, placed as in
/// `fill_with_backdrop`) seen through the icon's shape, lit by `light`, at `alpha`.
pub fn draw_frosted(dc: &ID2D1DeviceContext, icon: &Bitmap, dst: RectF, backdrop: &Bitmap, scale: f32, offset: (f32, f32), light: Color, alpha: f32) -> R<()> {
    unsafe {
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        let br = dc.CreateBitmapBrush(backdrop, Some(&props), None)?;
        br.SetTransform(&Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: offset.0,
            M32: offset.1,
        });
        br.SetOpacity(alpha.clamp(0.0, 1.0));
        let lb = brush(dc, Color { a: light.a * alpha.clamp(0.0, 1.0), ..light })?;
        let aa = dc.GetAntialiasMode();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        dc.FillOpacityMask(icon, &br, Some(&dst), None);
        dc.FillOpacityMask(icon, &lb, Some(&dst), None);
        dc.SetAntialiasMode(aa);
        Ok(())
    }
}

/// A solid brush of color `c` for `dc`. Kept per drawing context and color (a frame fills and
/// writes with a few dozen colors, and made one brush per rectangle and label): the brushes
/// handed out are never changed, so two in use at once are two brushes.
pub fn brush(dc: &ID2D1DeviceContext, c: Color) -> R<ID2D1SolidColorBrush> {
    type Kept = Vec<(ID2D1DeviceContext, std::collections::HashMap<[u32; 4], ID2D1SolidColorBrush>)>;
    thread_local! {
        static KEPT: std::cell::RefCell<Kept> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let key = [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()];
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        // (The context is held: a new one can't be made at the address of one kept here.)
        let i = match k.iter().position(|(d, _)| d.as_raw() == dc.as_raw()) {
            Some(i) => i,
            None => {
                if k.len() >= 4 {
                    k.remove(0);
                }
                k.push((dc.clone(), std::collections::HashMap::new()));
                k.len() - 1
            }
        };
        let m = &mut k[i].1;
        if let Some(b) = m.get(&key) {
            return Ok(b.clone());
        }
        if m.len() >= 512 {
            m.clear();
        }
        let b = unsafe { dc.CreateSolidColorBrush(&c, None)? };
        m.insert(key, b.clone());
        Ok(b)
    })
}

pub fn fill_round(dc: &ID2D1DeviceContext, r: RectF, radius: f32, c: Color) -> R<()> {
    unsafe {
        let b = brush(dc, c)?;
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: radius,
                radiusY: radius,
            },
            &b,
        );
        Ok(())
    }
}

pub fn stroke_round(dc: &ID2D1DeviceContext, r: RectF, radius: f32, c: Color, width: f32) -> R<()> {
    unsafe {
        let b = brush(dc, c)?;
        dc.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: radius,
                radiusY: radius,
            },
            &b,
            width,
            None,
        );
        Ok(())
    }
}

pub fn fill_rect(dc: &ID2D1DeviceContext, r: RectF, c: Color) -> R<()> {
    unsafe {
        let b = brush(dc, c)?;
        dc.FillRectangle(&r, &b);
        Ok(())
    }
}

/// A bitmap stretched over `dst` with rounded corners (a game's cover).
pub fn draw_bitmap_round(dc: &ID2D1DeviceContext, b: &Bitmap, dst: RectF, radius: f32, opacity: f32) -> R<()> {
    unsafe {
        let sz = b.GetSize();
        if sz.width <= 0.0 || sz.height <= 0.0 {
            return Ok(());
        }
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        };
        let br = dc.CreateBitmapBrush(b, Some(&props), None)?;
        br.SetTransform(&Matrix3x2 {
            M11: (dst.right - dst.left) / sz.width,
            M12: 0.0,
            M21: 0.0,
            M22: (dst.bottom - dst.top) / sz.height,
            M31: dst.left,
            M32: dst.top,
        });
        br.SetOpacity(opacity.clamp(0.0, 1.0));
        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: dst, radiusX: radius, radiusY: radius }, &br);
        Ok(())
    }
}

/// A photo in `dst` with rounded corners: filling it (cropped to its middle) or, with `fit`,
/// whole in it (centred).
pub fn draw_bitmap_cover(dc: &ID2D1DeviceContext, b: &Bitmap, dst: RectF, radius: f32, opacity: f32, fit: bool) -> R<()> {
    unsafe {
        let sz = b.GetSize();
        let (dw, dh) = (dst.right - dst.left, dst.bottom - dst.top);
        if sz.width <= 0.0 || sz.height <= 0.0 || dw <= 0.0 || dh <= 0.0 {
            return Ok(());
        }
        let (sx, sy) = (dw / sz.width, dh / sz.height);
        let s = if fit { sx.min(sy) } else { sx.max(sy) };
        let (w, h) = (sz.width * s, sz.height * s);
        let (x, y) = (dst.left + (dw - w) / 2.0, dst.top + (dh - h) / 2.0);
        let shown = if fit { RectF { left: x, top: y, right: x + w, bottom: y + h } } else { dst };
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        };
        let br = dc.CreateBitmapBrush(b, Some(&props), None)?;
        br.SetTransform(&Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: x, M32: y });
        br.SetOpacity(opacity.clamp(0.0, 1.0));
        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: shown, radiusX: radius, radiusY: radius }, &br);
        Ok(())
    }
}

/// A rounded rectangle shading from `top` to `bottom` (a sky, a caption's backing).
pub fn fill_round_gradient(dc: &ID2D1DeviceContext, r: RectF, radius: f32, top: Color, bottom: Color) -> R<()> {
    unsafe {
        let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: top }, D2D1_GRADIENT_STOP { position: 1.0, color: bottom }];
        let coll = ID2D1RenderTarget::CreateGradientStopCollection(dc, &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: r.left, Y: r.top }, endPoint: Vector2 { X: r.left, Y: r.bottom } };
        let br = dc.CreateLinearGradientBrush(&props, None, &coll)?;
        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &br);
        Ok(())
    }
}

/// A line with round ends (clock hands, charts, weather icons).
pub fn line(dc: &ID2D1DeviceContext, x0: f32, y0: f32, x1: f32, y1: f32, c: Color, width: f32) -> R<()> {
    unsafe {
        let b = brush(dc, c)?;
        dc.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, &b, width, None);
        // (Round ends: a dot at each.)
        if width > 1.5 {
            for (x, y) in [(x0, y0), (x1, y1)] {
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: width / 2.0, radiusY: width / 2.0 }, &b);
            }
        }
        Ok(())
    }
}

pub fn fill_ellipse(dc: &ID2D1DeviceContext, cx: f32, cy: f32, rx: f32, ry: f32, c: Color) -> R<()> {
    unsafe {
        let b = brush(dc, c)?;
        dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: rx, radiusY: ry }, &b);
        Ok(())
    }
}

pub fn stroke_ellipse(dc: &ID2D1DeviceContext, cx: f32, cy: f32, rx: f32, ry: f32, c: Color, width: f32) -> R<()> {
    unsafe {
        let b = brush(dc, c)?;
        dc.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: rx, radiusY: ry }, &b, width, None);
        Ok(())
    }
}

pub fn draw_bitmap(dc: &ID2D1DeviceContext, b: &Bitmap, dst: RectF, opacity: f32) {
    unsafe { dc.DrawBitmap(b, Some(&dst), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) }
}

/// A label's shadow (`Gpu::shadowed_labels`): its part, in px, of a picture it may share with
/// other labels' shadows.
#[derive(Clone)]
pub struct Shadow {
    pub bmp: Bitmap,
    pub src: RectF,
}

/// A label's shadow under the label at (`x`, `y`) DIPs (its picture has `LABEL_MARGIN` around it).
pub fn draw_shadow(dc: &ID2D1DeviceContext, s: &Shadow, x: f32, y: f32, scale: f32, opacity: f32) {
    let m = LABEL_MARGIN;
    let dst = rect(x - m, y - m, (s.src.right - s.src.left) / scale, (s.src.bottom - s.src.top) / scale);
    unsafe { dc.DrawBitmap(&s.bmp, Some(&dst), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&s.src), None) }
}

thread_local! {
    /// The color-matrix effect for tinted icons, made once per device context.
    static TINT_FX: std::cell::RefCell<Option<(usize, ID2D1Effect)>> = const { std::cell::RefCell::new(None) };
}

/// Draw an icon tinted toward `tint`: by `strength` (0 = as it is, 1 = only the tint, shaded by
/// the icon's own lightness), at `opacity`.
pub fn draw_bitmap_tinted(dc: &ID2D1DeviceContext, b: &Bitmap, dst: RectF, opacity: f32, tint: Color, strength: f32) -> R<()> {
    unsafe {
        let key = dc.as_raw() as usize;
        let fx = TINT_FX.with(|c| -> R<ID2D1Effect> {
            let mut c = c.borrow_mut();
            if let Some((k, fx)) = c.as_ref() {
                if *k == key {
                    return Ok(fx.clone());
                }
            }
            let fx = dc.CreateEffect(&CLSID_D2D1ColorMatrix)?;
            fx.SetValue(D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            *c = Some((key, fx.clone()));
            Ok(fx)
        })?;
        fx.SetInput(0, b, true);
        let s = strength.clamp(0.0, 1.0);
        // Lightness of the icon, brightened a little so a tinted white page stays light.
        let lum = [0.299f32 * 1.35, 0.587 * 1.35, 0.114 * 1.35];
        let tc = [tint.r, tint.g, tint.b];
        let mut m = [0f32; 20];
        for i in 0..3 {
            for j in 0..3 {
                m[i * 4 + j] = if i == j { 1.0 - s } else { 0.0 } + s * lum[i] * tc[j];
            }
        }
        m[15] = opacity.clamp(0.0, 1.0);
        let mb: Vec<u8> = m.iter().flat_map(|f| f.to_le_bytes()).collect();
        fx.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &mb)?;
        let size = b.GetSize();
        if size.width <= 0.0 || size.height <= 0.0 {
            return Ok(());
        }
        let mut old = Matrix3x2::identity();
        dc.GetTransform(&mut old);
        let m = Matrix3x2 {
            M11: (dst.right - dst.left) / size.width,
            M12: 0.0,
            M21: 0.0,
            M22: (dst.bottom - dst.top) / size.height,
            M31: dst.left,
            M32: dst.top,
        };
        dc.SetTransform(&(m * old));
        dc.DrawImage(&fx.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.SetTransform(&old);
        Ok(())
    }
}

pub fn draw_text(dc: &ID2D1DeviceContext, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
    unsafe {
        let b = brush(dc, c)?;
        dc.DrawTextLayout(Vector2 { X: x, Y: y }, l, &b, D2D1_DRAW_TEXT_OPTIONS_NONE);
        Ok(())
    }
}

/// Text with ClearType (colored subpixel edges), as Explorer draws desktop labels. Only over
/// opaque pixels (the wallpaper or a box we drew): ClearType needs to know the background.
pub fn draw_text_cleartype(dc: &ID2D1DeviceContext, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
    unsafe {
        let old = dc.GetTextAntialiasMode();
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
        let r = draw_text(dc, l, x, y, c);
        dc.SetTextAntialiasMode(old);
        r
    }
}

/// Label with Explorer-like legibility on the bare wallpaper: a soft dark shadow, then the text.
pub fn draw_text_shadowed(dc: &ID2D1DeviceContext, l: &TextLayout, x: f32, y: f32, c: Color) -> R<()> {
    draw_text(dc, l, x + 1.0, y + 1.0, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.75 })?;
    draw_text(dc, l, x, y + 0.5, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.35 })?;
    draw_text(dc, l, x, y, c)
}

pub fn text_height(l: &TextLayout) -> f32 {
    unsafe {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.height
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

/// A rounded rectangle's outline in a stroke style (dashes).
pub fn stroke_round_styled(dc: &ID2D1DeviceContext, r: RectF, radius: f32, c: Color, width: f32, style: &ID2D1StrokeStyle) -> R<()> {
    unsafe {
        let b = brush(dc, c)?;
        dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &b, width, style);
        Ok(())
    }
}

/// Draw `f` scaled by `s` around (`cx`, `cy`).
pub fn scaled<T>(dc: &ID2D1DeviceContext, cx: f32, cy: f32, s: f32, f: impl FnOnce() -> R<T>) -> R<T> {
    unsafe {
        let mut old = Matrix3x2::identity();
        dc.GetTransform(&mut old);
        let m = Matrix3x2 {
            M11: s,
            M12: 0.0,
            M21: 0.0,
            M22: s,
            M31: cx * (1.0 - s),
            M32: cy * (1.0 - s),
        };
        dc.SetTransform(&(m * old));
        let r = f();
        dc.SetTransform(&old);
        r
    }
}

/// Draw `f` moved by (`dx`, `dy`).
pub fn translated<T>(dc: &ID2D1DeviceContext, dx: f32, dy: f32, f: impl FnOnce() -> R<T>) -> R<T> {
    if dx == 0.0 && dy == 0.0 {
        return f();
    }
    unsafe {
        let mut old = Matrix3x2::identity();
        dc.GetTransform(&mut old);
        let m = Matrix3x2 {
            M11: 1.0,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            M31: dx,
            M32: dy,
        };
        dc.SetTransform(&(m * old));
        let r = f();
        dc.SetTransform(&old);
        r
    }
}

/// Draw what follows at `opacity` (within `bounds`) until `pop_layer`.
pub fn push_layer(dc: &ID2D1DeviceContext, bounds: RectF, opacity: f32) -> R<()> {
    unsafe {
        let p = D2D1_LAYER_PARAMETERS1 {
            contentBounds: bounds,
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: opacity.clamp(0.0, 1.0),
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        dc.PushLayer(&p, None);
        Ok(())
    }
}

pub fn pop_layer(dc: &ID2D1DeviceContext) {
    unsafe { dc.PopLayer() }
}

pub fn push_clip(dc: &ID2D1DeviceContext, r: RectF) {
    unsafe { dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) }
}

pub fn pop_clip(dc: &ID2D1DeviceContext) {
    unsafe { dc.PopAxisAlignedClip() }
}
