//! The graphics device going away while we run: a driver update or reset, a card removed or
//! switched. Nothing made with it can be drawn any more, so everything is made again on a new
//! one: the surfaces, and what is kept on the GPU (icons, label shadows, the wallpaper, covers,
//! widgets' pictures). Without it the desktop stayed as it last was until Deskboxes was restarted.

use crate::app::App;
use deskboxes_render::{DeviceRemovedRegistration, Gpu, Surface};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// A new device is tried for again (`App::device_retry`).
pub const T_DEVICE: usize = 65;

/// How long after each failed try for a new device the next one comes: a driver being replaced
/// takes a few seconds to be there again. The last tries take Windows' software device too.
const RETRY: [Duration; 5] = [Duration::from_millis(250), Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(6), Duration::from_secs(10)];
const SOFTWARE_FROM: usize = 3;

/// What could not be drawn is drawn again (`App::draw_again`).
pub const T_REDRAW: usize = 69;

/// How long after each frame that failed on end the next try comes (video memory is full while a
/// game loads, say), and how long without one starts at the first again.
const REDRAW: [Duration; 5] = [Duration::from_millis(250), Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(10), Duration::from_secs(30)];
const REDRAW_OVER: Duration = Duration::from_secs(60);

/// The device as the App watches it.
#[derive(Default)]
pub struct DeviceState {
    /// Frames that failed on end though the device is there, and when the last one did.
    failed: Option<(usize, std::time::Instant)>,
    /// It is gone, and this many tries for a new one failed: nothing is drawn meanwhile.
    pub lost: Option<usize>,
    target_lost: bool,
    watch: Option<Watch>,
}

/// Tells the message window when the device goes (nothing is drawn for hours on an idle desktop,
/// so no drawing would fail).
struct Watch {
    event: HANDLE,
    wait: HANDLE,
    registration: Option<DeviceRemovedRegistration>,
}

static TARGET: AtomicIsize = AtomicIsize::new(0);

fn tell_gone() {
    unsafe {
        let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::SeqCst) as _)), crate::events::WM_APP_DEVICE_LOST, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn gone(_: *mut core::ffi::c_void, _: bool) {
    tell_gone();
}

impl Watch {
    fn new(gpu: &Gpu) -> windows::core::Result<Watch> {
        unsafe {
            let mut w = Watch { event: CreateEventW(None, true, false, None)?, wait: HANDLE::default(), registration: None };
            w.registration = Some(gpu.signal_when_lost(w.event)?);
            RegisterWaitForSingleObject(&mut w.wait, w.event, Some(gone), None, INFINITE, WT_EXECUTEONLYONCE)?;
            Ok(w)
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            if !self.wait.is_invalid() {
                // (Waits for a callback that runs now; it only posts a message.)
                let _ = UnregisterWaitEx(self.wait, Some(INVALID_HANDLE_VALUE));
            }
            drop(self.registration.take());
            let _ = CloseHandle(self.event);
        }
    }
}

impl App {
    /// Told when this device goes, from now on.
    pub fn watch_device(&mut self) {
        TARGET.store(self.msg_hwnd.0 as isize, Ordering::SeqCst);
        match Watch::new(&self.gpu) {
            Ok(w) => self.device.watch = Some(w),
            // (Found when drawing fails, then.)
            Err(e) => log::info!("graphics device: not told when it goes: {e}"),
        }
    }

    /// Drawing failed: made anew if it is because the device is gone. (Posted: not from within a
    /// frame.)
    pub fn draw_failed(&mut self, e: &windows::core::Error) {
        log::warn!("draw: {e}");
        self.device.target_lost |= deskboxes_render::device_lost(e);
        if self.device.target_lost || self.gpu.lost().is_some() {
            tell_gone();
        } else {
            self.draw_later();
        }
    }

    /// Something could not be drawn, or made to draw with, though the device is there: again in a
    /// while. (Nothing else may ask for a frame for hours, and what is on screen lacks it.)
    pub fn draw_later(&mut self) {
        let n = self.device.failed.filter(|(_, t)| t.elapsed() < REDRAW_OVER).map_or(0, |(n, _)| n);
        self.device.failed = Some((n + 1, crate::beat::now()));
        let wait = REDRAW[n.min(REDRAW.len() - 1)];
        log::info!("draw: again in {wait:?}");
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_REDRAW, wait.as_millis() as u32, None);
        }
    }

    /// `T_REDRAW`: all of every screen, with the backgrounds that could not be made.
    pub fn draw_again(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_REDRAW);
        }
        if self.device.lost.is_none() {
            self.upload_retries.due(&mut self.uploads);
            self.for_each_screen(|a| a.ensure_backdrops());
            self.invalidate();
        }
    }

    /// `WM_APP_DEVICE_LOST`: the device may be gone. `force`: taken as gone (a fixture's tests).
    pub fn device_gone(&mut self, force: bool) {
        if self.device.lost.is_some() {
            return;
        }
        let why = self.gpu.lost();
        if !should_recreate(why.is_some(), std::mem::take(&mut self.device.target_lost), force) {
            return;
        }
        log::error!("graphics device lost ({}); making everything on a new one", why.map(|e| e.to_string()).unwrap_or_else(|| if force { "fixture".into() } else { "render target invalid".into() }));
        self.device.watch = None;
        self.device.lost = Some(0);
        self.device_retry();
    }

    /// Windows' software device was all there was (a driver being replaced): the display changed,
    /// so the real one may be there again.
    pub fn device_better(&mut self) {
        if self.device.lost.is_none() && self.gpu.software {
            match Gpu::again(false) {
                Ok(gpu) => {
                    log::info!("graphics device: a hardware one is there again");
                    self.device.watch = None;
                    self.device_replace(gpu);
                    if !self.all_frames_ready() {
                        self.device.lost = Some(0);
                        self.device_retry();
                    }
                }
                Err(_) => log::debug!("graphics device: still none but the software one"),
            }
        }
    }

    /// A try for a new device.
    pub fn device_retry(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_DEVICE);
        }
        let Some(n) = self.device.lost else { return };
        let failed = match Gpu::again(n >= SOFTWARE_FROM) {
            Ok(gpu) => {
                self.device_replace(gpu);
                if self.all_frames_ready() {
                    return;
                }
                // (Gone again already, or the surfaces could not be made.)
                "no frame on the new one".to_string()
            }
            Err(e) => e.to_string(),
        };
        self.device.lost = Some(n + 1);
        // Keep a usable desktop during the bounded retry sequence, not only after it exhausts.
        if n == 0 && self.desktop_mode && !self.args.no_hide { deskboxes_shell::hide::restore(); }
        let Some(wait) = RETRY.get(n) else {
            log::error!("graphics device: {failed}; giving up");
            // Nothing on screen to show the icons: Explorer's own come back, and the watchdog
            // starts a fresh core (a nonzero exit is a crash to it).
            if self.desktop_mode {
                deskboxes_shell::hide::restore();
            }
            unsafe { PostQuitMessage(4) };
            return;
        };
        log::warn!("graphics device: {failed}; again in {wait:?}");
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_DEVICE, wait.as_millis() as u32, None);
        }
    }

    /// Everything on the GPU made again on `gpu`.
    fn device_replace(&mut self, gpu: Gpu) {
        let t = std::time::Instant::now();
        // (Its window is one of the old device's.)
        self.set_above(false);
        let n = self.screens.len();
        let cur = self.cur;
        // The old surfaces first: a window has one at a time.
        self.surf = None;
        self.wall = None;
        self.wall_src = None;
        self.backdrops.clear();
        self.liquid.forget();
        self.front_forget();
        for s in &mut self.screens {
            s.surf = None;
            s.frame_ok = false;
            s.wall = None;
            s.wall_src = None;
            s.backdrops.clear();
            s.liquid.forget();
        }
        self.saved_backdrops = None;
        self.clear_label_bmps_all();
        self.bitmaps.clear();
        self.uploads = self.icon_imgs.keys().copied().collect();
        self.upload_retries = Default::default();
        let _ = self.worker.send(crate::worker::Req::KeepSizedIcons(Default::default()));
        self.views.sized.clear();
        self.views.pending.clear();
        self.views.covers.forget();
        self.fx_cache.borrow_mut().clear();
        self.vanishing.clear();
        self.widgets_forget_device();
        // (The old device's last word: its windows let go of.)
        let _ = self.gpu.commit();
        self.gpu = gpu;
        self.device.target_lost = false; // ignore a stale signal from the retired device
        self.live.windows_anew(self.gpu.software);
        let mut complete = true;
        for k in (0..n).filter(|k| *k != cur).chain([cur]) {
            self.use_screen(k);
            let mut rect = RECT::default();
            self.surf = unsafe { GetClientRect(self.hwnd, &mut rect) }
                .and_then(|_| Surface::new(&self.gpu, self.hwnd, (rect.right - rect.left).max(1) as u32, (rect.bottom - rect.top).max(1) as u32, self.over_wallpaper))
                .map_err(|e| log::error!("surface: {e}"))
                .ok();
            if self.surf.is_some() {
                self.load_wallpaper();
            } else {
                complete = false;
            }
        }
        self.frame_ok = false;
        if !complete {
            return;
        }
        self.device.lost = None;
        self.others_dirty = true;
        self.widget_tick();
        self.draw();
        if self.all_frames_ready() {
            self.watch_device();
            log::info!("graphics device: everything made again in {:.0} ms{}", t.elapsed().as_secs_f64() * 1000.0, if self.gpu.software { " (software)" } else { "" });
        }
    }
}

fn should_recreate(removed: bool, target_lost: bool, force: bool) -> bool { removed || target_lost || force }

#[cfg(test)]
mod audit_target {
    use super::*;
    #[test]
    fn audit_recreate_target_is_not_dropped_if_d3d_is_healthy() {
        let err = windows::core::Error::from(windows::Win32::Foundation::D2DERR_RECREATE_TARGET);
        assert!(should_recreate(false, deskboxes_render::device_lost(&err), false));
        assert!(!should_recreate(false, false, false)); // a stale signal after replacement
        assert!(should_recreate(true, false, false));
    }
}
