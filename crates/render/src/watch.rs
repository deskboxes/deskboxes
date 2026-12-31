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

/// Keep only the newest complete frame, but remember changes in any older frame we skip.
fn newest<F>(mut next: impl FnMut() -> R<F>, mut changed: impl FnMut(&F) -> bool) -> R<Option<(F, bool)>> {
    let (mut last, mut damage) = (None, false);
    // A busy producer can refill as fast as frames are released; never drain beyond one pool.
    for _ in 0..BUFFERS {
        let frame = match next() {
            Ok(f) => f,
            // TryGetNextFrame returns a successful null when empty. windows-rs 0.62
            // projects that as Error::empty() (S_OK); a failed HRESULT is *not* idle.
            Err(e) if e.code() == S_OK => break,
            Err(e) => return Err(e),
        };
        damage = damage || changed(&frame);
        last = Some(frame);
    }
    Ok(last.map(|f| (f, damage)))
}

fn frame_changed<V>(told: bool, regions: impl FnOnce() -> R<V>, count: impl FnOnce(&V) -> R<u32>) -> bool {
    // Only a *known* empty update is safe to skip. ReportOnly still provides a full
    // picture if the optional dirty-region information isn't available.
    !told || !matches!(regions().and_then(|v| count(&v)), Ok(0))
}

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
        let Some((f, changed)) = newest(|| self.pool.TryGetNextFrame(), |f| self.changed(f))? else { return Ok(None) };
        let size = f.ContentSize()?;
        if size != self.size.get() {
            // (Another resolution: the next picture has it.)
            drop(f);
            self.pool.Recreate(&self.device, DirectXPixelFormat::B8G8R8A8UIntNormalized, BUFFERS, size)?;
            self.size.set(size);
            return Ok(None);
        }
        if !changed {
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

    fn changed(&self, f: &Direct3D11CaptureFrame) -> bool {
        frame_changed(self.told, || f.DirtyRegions(), |regions| regions.Size())
    }
}

impl Drop for Captured {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// The window photographed again and again by a thread, publishing only changed pictures.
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
    }

    pub struct Photographed {
        last: Arc<Mutex<Option<Shot>>>,
        gone: Arc<AtomicBool>,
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
                    if before.as_slice() != px {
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
                        *l = Some(Shot { px: Sent(t), taken });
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
            desk.taken = Some(s.taken);
            Ok(Some(desk))
        }
    }

    impl Drop for Photographed {
        fn drop(&mut self) {
            self.gone.store(true, SeqCst);
        }
    }
}

#[cfg(test)]
mod capture_policy_tests {
    use super::*;
    use std::cell::Cell;

    // windows-rs 0.62 maps a successful WinRT null interface to Error::empty() (S_OK).
    // No graphics device, capture session, window or COM server is created here.
    fn empty_frame<T>() -> R<T> { Err(windows::core::Error::empty()) }

    #[test]
    fn empty_pool_is_an_idle_poll_not_a_retry() {
        let nul = unsafe { <Direct3D11CaptureFrame as windows::core::Type<_>>::from_abi(std::ptr::null_mut()) };
        assert_eq!(nul.unwrap_err().code(), S_OK);
        assert_eq!(newest(empty_frame::<u8>, |_| true).unwrap(), None);
        let mut frames = [Ok(7u8), empty_frame()].into_iter();
        assert_eq!(newest(|| frames.next().unwrap(), |_| true).unwrap(), Some((7, true)));
    }

    #[test]
    fn a_failed_pool_is_not_reported_as_idle() {
        for frames in [vec![Err(E_FAIL.into())], vec![Ok(7u8), Err(E_FAIL.into())]] {
            let mut frames = frames.into_iter();
            assert_eq!(newest(|| frames.next().unwrap(), |_| true).unwrap_err().code(), E_FAIL);
        }
    }

    #[test]
    fn unknown_region_size_does_not_hide_an_update() {
        assert!(frame_changed(true, || Ok(()), |_| Err(E_FAIL.into())));
        assert!(frame_changed(true, || Err::<(), _>(E_FAIL.into()), |_| unreachable!()));
        assert!(!frame_changed(true, || Ok(0), |v| Ok(*v)));
        assert!(frame_changed(true, || Ok(512), |v| Ok(*v)));
    }

    #[test]
    fn disabled_dirty_reporting_does_not_query_the_platform() {
        let calls = Cell::new(0);
        assert!(frame_changed(false, || { calls.set(calls.get() + 1); Ok(0) }, |v| Ok(*v)));
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn bounded_drain_checks_metadata_only_until_damage_is_known() {
        let (mut reads, mut queries) = (0u8, 0usize);
        let result = newest(|| { reads += 1; Ok(reads) }, |frame| { queries += 1; *frame == 1 }).unwrap();
        assert_eq!(result, Some((2, true))); // older dirty frame, newest clean frame
        assert_eq!(reads as i32, BUFFERS);
        assert_eq!(queries, 1);
    }

    #[test]
    fn later_frame_can_still_supply_the_damage() {
        for (next_dirty, expected) in [(2u8, true), (3, false)] {
            let mut i = 0u8;
            assert_eq!(newest(|| { i += 1; Ok(i) }, |f| *f == next_dirty).unwrap(), Some((2, expected)));
        }
    }
}
