//! What a live wallpaper shows, picture by picture (Windows.Graphics.Capture of Explorer's desktop window): Glass over it
//! is drawn from that as from a still wallpaper. What Deskboxes shows must not be in that window meanwhile
//! (docs/ARCHITECTURE.md section 10). The pictures stay on the graphics card and are gone with the next one.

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
            // (`DBX_NO_WATCH` = so many times it is refused.)
            static REFUSED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let many = std::env::var("DBX_NO_WATCH").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            if REFUSED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < many {
                return Err(E_INVALIDARG.into());
            }
            return Ok(Watch::Test(photographed::Photographed::new(gpu, hwnd, news)));
        }
        let _ = test;
        Captured::new(gpu, hwnd, news).map(Watch::Windows)
    }

    /// The newest picture, if there is one and something changed.
    pub fn look(&self, gpu: &Gpu) -> R<Option<Desk>> {
        match self {
            Watch::Windows(w) => w.look(gpu),
            #[cfg(debug_assertions)]
            Watch::Test(w) => w.look(gpu),
        }
    }
}

pub struct Captured {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: std::cell::Cell<windows::Graphics::SizeInt32>,
    /// Windows tells what changed from one picture to the next.
    told: bool,
}

const BUFFERS: i32 = 2;

impl Captured {
    fn new(gpu: &Gpu, hwnd: HWND, news: impl Fn() + Send + 'static) -> R<Captured> {
        let device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gpu.dev.cast::<IDXGIDevice>()?)?.cast()? };
        let item: GraphicsCaptureItem = unsafe { windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(hwnd)? };
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, BUFFERS, size)?;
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

    fn look(&self, gpu: &Gpu) -> R<Option<Desk>> {
        let (mut last, mut changed) = (None, Some(vec![]));
        // Drain at most one pool. On a busy display Windows can refill buffers as fast
        // as we release them. The next FrameArrived wakes us for any newer pictures.
        for _ in 0..BUFFERS {
            let Ok(f) = self.pool.TryGetNextFrame() else { break };
            changed = changed.zip(self.changed(&f)).map(|(mut all, more)| {
                all.extend(more);
                all
            });
            last = Some(f);
        }
        let Some(f) = last else { return Ok(None) };
        let size = f.ContentSize()?;
        if size != self.size.get() {
            // (Another resolution: the next picture has it.)
            drop(f);
            self.pool.Recreate(&self.device, DirectXPixelFormat::B8G8R8A8UIntNormalized, BUFFERS, size)?;
            self.size.set(size);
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
    fn changed(&self, f: &Direct3D11CaptureFrame) -> Option<Vec<RECT>> {
        let all = f.DirtyRegions().ok().filter(|_| self.told)?;
        Some((0..all.Size().unwrap_or(0)).filter_map(|i| all.GetAt(i).ok()).map(|r| RECT { left: r.X, top: r.Y, right: r.X + r.Width, bottom: r.Y + r.Height }).collect())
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
                    // (What the window itself was painted with. What the compositor puts on it is not in that.)
                    let from = GetDC(Some(h));
                    let ok = BitBlt(mem, 0, 0, w as i32, d as i32, Some(from), 0, 0, SRCCOPY).is_ok();
                    ReleaseDC(Some(h), from);
                    if !ok {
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

        pub fn look(&self, gpu: &Gpu) -> R<Option<Desk>> {
            let Some(s) = self.last.lock().unwrap().take() else { return Ok(None) };
            let mut desk = Desk::of(gpu, &s.px.0)?;
            (desk.taken, desk.changed) = (Some(s.taken), Some(s.changed));
            Ok(Some(desk))
        }
    }

    impl Drop for Photographed {
        fn drop(&mut self) {
            self.gone.store(true, SeqCst);
        }
    }
}
