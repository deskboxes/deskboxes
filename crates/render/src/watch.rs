//! What the desktop looks like, frame by frame (Windows.Graphics.Capture of Explorer's desktop window): needed for
//! one thing, the bent edge of Glass over a live wallpaper (`liquid.hlsl`). The pictures stay on the
//! graphics card and are gone with the next one.

use super::*;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use std::time::{Duration, Instant};

pub struct Watch {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: std::cell::Cell<windows::Graphics::SizeInt32>,
    /// Windows tells what changed from one picture to the next.
    told: bool,
}

impl Watch {
    /// Watch window `hwnd`; `news` is called (on a thread of the system's) when there is a new picture.
    /// An error: Windows can't, or not without a yellow frame around the desktop.
    pub fn new(gpu: &Gpu, hwnd: HWND, news: impl Fn() + Send + 'static) -> R<Watch> {
        let device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gpu.dev.cast::<IDXGIDevice>()?)?.cast()? };
        let item: GraphicsCaptureItem = unsafe { windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(hwnd)? };
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsBorderRequired(false)?;
        if session.IsBorderRequired()? {
            return Err(E_ACCESSDENIED.into());
        }
        let _ = session.SetIsCursorCaptureEnabled(false);
        let told = session.SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly).is_ok();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            news();
            Ok(())
        }))?;
        session.StartCapture()?;
        Ok(Watch { device, pool, session, size: std::cell::Cell::new(size), told })
    }

    /// The newest picture, if there is one and more changed than what is in `ours` (px of the window).
    pub fn look(&self, gpu: &Gpu, ours: &[RECT]) -> R<Option<Desk>> {
        let (mut last, mut other) = (None, false);
        while let Ok(f) = self.pool.TryGetNextFrame() {
            other |= self.changed(&f, ours);
            last = Some(f);
        }
        let Some(f) = last else { return Ok(None) };
        let size = f.ContentSize()?;
        if size != self.size.get() {
            // (Another resolution: the next picture has it.)
            self.size.set(size);
            self.pool.Recreate(&self.device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
            return Ok(None);
        }
        if !other {
            return Ok(None);
        }
        let t: ID3D11Texture2D = unsafe { f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
        let mut desk = Desk::of(gpu, &t)?;
        // (Its time counts as `QueryPerformanceCounter` does, in tenths of a microsecond.)
        desk.taken = f.SystemRelativeTime().ok().and_then(|t| {
            let (mut now, mut second) = (0i64, 0i64);
            unsafe {
                QueryPerformanceCounter(&mut now).ok()?;
                QueryPerformanceFrequency(&mut second).ok()?;
            }
            let ago = (now as i128 * 10_000_000 / second as i128 - t.Duration as i128).clamp(0, 5_000_000) as u64;
            Instant::now().checked_sub(Duration::from_nanos(ago * 100))
        });
        desk.frame = Some(f);
        Ok(Some(desk))
    }

    /// (Each edge drawn is a change of the desktop too: without this one picture led to the next without end.)
    fn changed(&self, f: &Direct3D11CaptureFrame, ours: &[RECT]) -> bool {
        if !self.told {
            return true;
        }
        let Ok(all) = f.DirtyRegions() else { return true };
        let n = all.Size().unwrap_or(0);
        (0..n).filter_map(|i| all.GetAt(i).ok()).any(|r| !ours.iter().any(|o| r.X >= o.left - 2 && r.Y >= o.top - 2 && r.X + r.Width <= o.right + 2 && r.Y + r.Height <= o.bottom + 2))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
