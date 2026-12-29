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

/// The desktop's window, looked at.
pub enum Watch {
    Windows(Captured),
    /// (Tests: on a desktop nobody sees Windows captures nothing.)
    #[cfg(debug_assertions)]
    Test(photographed::Photographed),
}

impl Watch {
    /// Watch window `hwnd`; `news` is called (on another thread) when there is a new picture.
    /// An error: Windows can't, or not without a yellow frame around the desktop.
    pub fn new(gpu: &Gpu, hwnd: HWND, test: bool, news: impl Fn() + Send + 'static) -> R<Watch> {
        #[cfg(debug_assertions)]
        if test {
            return Ok(Watch::Test(photographed::Photographed::new(gpu, hwnd, news)));
        }
        let _ = test;
        Captured::new(gpu, hwnd, news).map(Watch::Windows)
    }

    /// The newest picture, if there is one and more changed than what is in `ours` (px of the window).
    pub fn look(&self, gpu: &Gpu, ours: &[RECT]) -> R<Option<Desk>> {
        match self {
            Watch::Windows(w) => w.look(gpu, ours),
            #[cfg(debug_assertions)]
            Watch::Test(w) => w.look(gpu, ours),
        }
    }
}

/// What changed (`all`) but for what is in `ours`. (Each edge drawn is a change of the desktop too: without this
/// one picture led to the next without end.)
fn others(all: impl IntoIterator<Item = RECT>, ours: &[RECT]) -> Vec<RECT> {
    all.into_iter().filter(|r| !ours.iter().any(|o| r.left >= o.left - 2 && r.top >= o.top - 2 && r.right <= o.right + 2 && r.bottom <= o.bottom + 2)).collect()
}

pub struct Captured {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: std::cell::Cell<windows::Graphics::SizeInt32>,
    /// Windows tells what changed from one picture to the next.
    told: bool,
}

impl Captured {
    fn new(gpu: &Gpu, hwnd: HWND, news: impl Fn() + Send + 'static) -> R<Captured> {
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
        Ok(Captured { device, pool, session, size: std::cell::Cell::new(size), told })
    }

    fn look(&self, gpu: &Gpu, ours: &[RECT]) -> R<Option<Desk>> {
        let (mut last, mut changed) = (None, Some(vec![]));
        while let Ok(f) = self.pool.TryGetNextFrame() {
            changed = changed.zip(self.changed(&f, ours)).map(|(mut all, more)| {
                all.extend(more);
                all
            });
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
        if changed.as_ref().is_some_and(|c| c.is_empty()) {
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
        (desk.frame, desk.changed) = (Some(f), changed);
        Ok(Some(desk))
    }

    /// (None: Windows does not tell.)
    fn changed(&self, f: &Direct3D11CaptureFrame, ours: &[RECT]) -> Option<Vec<RECT>> {
        let all = f.DirtyRegions().ok().filter(|_| self.told)?;
        let all = (0..all.Size().unwrap_or(0)).filter_map(|i| all.GetAt(i).ok()).map(|r| RECT { left: r.X, top: r.Y, right: r.X + r.Width, bottom: r.Y + r.Height });
        Some(others(all, ours))
    }
}

impl Drop for Captured {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// The window photographed again and again by a thread, as fast as that goes, with what changed since the last
/// picture (in tiles).
#[cfg(debug_assertions)]
pub mod photographed {
    use super::*;
    use std::sync::{atomic::{AtomicBool, Ordering::SeqCst}, Arc, Mutex};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

    #[link(name = "user32")]
    extern "system" {
        fn PrintWindow(h: HWND, to: HDC, flags: u32) -> i32;
    }

    /// (Direct3D makes textures on any thread.)
    struct Sent<T>(T);
    unsafe impl<T> Send for Sent<T> {}

    struct Shot {
        px: Sent<ID3D11Texture2D>,
        taken: Instant,
        /// (Of all the pictures nobody looked at too.)
        changed: Vec<RECT>,
    }

    pub struct Photographed {
        last: Arc<Mutex<Option<Shot>>>,
        gone: Arc<AtomicBool>,
    }

    const TILE: usize = 32;

    fn changed(a: &[u8], b: &[u8], w: usize, h: usize) -> Vec<RECT> {
        let mut got = vec![];
        for y in (0..h).step_by(TILE) {
            for x in (0..w).step_by(TILE) {
                let (r, d) = ((x + TILE).min(w), (y + TILE).min(h));
                if (y..d).any(|y| a[(y * w + x) * 4..(y * w + r) * 4] != b[(y * w + x) * 4..(y * w + r) * 4]) {
                    got.push(RECT { left: x as i32, top: y as i32, right: r as i32, bottom: d as i32 });
                }
            }
        }
        got
    }

    impl Photographed {
        pub fn new(gpu: &Gpu, hwnd: HWND, news: impl Fn() + Send + 'static) -> Photographed {
            let dev = Sent(gpu.dev.clone());
            let (last, gone) = (Arc::new(Mutex::new(None::<Shot>)), Arc::new(AtomicBool::new(false)));
            let (to, end, h) = (last.clone(), gone.clone(), hwnd.0 as isize);
            std::thread::spawn(move || unsafe {
                let dev = { &dev }.0.clone();
                let h = HWND(h as _);
                let mut r = RECT::default();
                let _ = GetClientRect(h, &mut r);
                let (w, d) = (r.right as usize, r.bottom as usize);
                let mut info = BITMAPINFO::default();
                info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: w as i32, biHeight: -(d as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
                let mem = CreateCompatibleDC(None);
                let mut bits = std::ptr::null_mut();
                let Ok(b) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
                let old = SelectObject(mem, b.into());
                let mut before = vec![0u8; w * d * 4];
                while !end.load(SeqCst) {
                    let taken = Instant::now();
                    if PrintWindow(h, mem, 3) == 0 {
                        break;
                    }
                    let _ = GdiFlush();
                    let px = std::slice::from_raw_parts(bits as *const u8, w * d * 4);
                    let mut new = changed(&before, px, w, d);
                    if !new.is_empty() {
                        before.copy_from_slice(px);
                        let desc = D3D11_TEXTURE2D_DESC {
                            Width: w as u32,
                            Height: d as u32,
                            MipLevels: 1,
                            ArraySize: 1,
                            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                            ..Default::default()
                        };
                        let data = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as *const _, SysMemPitch: w as u32 * 4, SysMemSlicePitch: 0 };
                        let mut t = None;
                        let _ = dev.CreateTexture2D(&desc, Some(&data), Some(&mut t));
                        let Some(t) = t else { break };
                        let mut l = to.lock().unwrap();
                        new.extend(l.take().into_iter().flat_map(|l| l.changed));
                        *l = Some(Shot { px: Sent(t), taken, changed: new });
                        drop(l);
                        news();
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                SelectObject(mem, old);
                let _ = DeleteObject(b.into());
                let _ = DeleteDC(mem);
            });
            Photographed { last, gone }
        }

        pub fn look(&self, gpu: &Gpu, ours: &[RECT]) -> R<Option<Desk>> {
            let Some(s) = self.last.lock().unwrap().take() else { return Ok(None) };
            let changed = others(s.changed, ours);
            if changed.is_empty() {
                return Ok(None);
            }
            let mut desk = Desk::of(gpu, &s.px.0)?;
            (desk.taken, desk.changed) = (Some(s.taken), Some(changed));
            Ok(Some(desk))
        }
    }

    impl Drop for Photographed {
        fn drop(&mut self) {
            self.gone.store(true, SeqCst);
        }
    }
}
