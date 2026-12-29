//! Whether anyone can see what moves by itself on the desktop (the weather's effects, a clock's
//! springing hand): not while the PC is locked, the display is off, a game or presentation fills
//! the screen, or other windows cover it. What nobody can see is not drawn at every step.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, MonitorFromWindow, HRGN, MONITOR_DEFAULTTONEAREST, RGN_ERROR};
use windows::Win32::System::Power::{GetSystemPowerStatus, RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY, POWERBROADCAST_SETTING, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemServices::{GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::*;

static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);
/// (The display, and Energy saver.)
static POWER_NOTIFY: [AtomicIsize; 2] = [AtomicIsize::new(0), AtomicIsize::new(0)];

/// Tell `hwnd` (WM_POWERBROADCAST) when the display goes off and on again (`display_setting`), and
/// Energy saver.
pub fn watch_display(hwnd: HWND) {
    for (kept, what) in POWER_NOTIFY.iter().zip([&GUID_CONSOLE_DISPLAY_STATE, &GUID_POWER_SAVING_STATUS]) {
        match unsafe { RegisterPowerSettingNotification(hwnd.into(), what, DEVICE_NOTIFY_WINDOW_HANDLE) } {
            Ok(h) => {
                let prev = kept.swap(h.0 as isize, Ordering::SeqCst);
                if prev != 0 {
                    let _ = unsafe { UnregisterPowerSettingNotification(HPOWERNOTIFY(prev as _)) };
                }
            }
            Err(e) => log::warn!("power state: {e}"),
        }
    }
}

/// Stop receiving display-power notifications (called on shutdown).
pub fn unwatch_display() {
    for kept in &POWER_NOTIFY {
        let prev = kept.swap(0, Ordering::SeqCst);
        if prev != 0 {
            let _ = unsafe { UnregisterPowerSettingNotification(HPOWERNOTIFY(prev as _)) };
        }
    }
}

pub fn display_off() -> bool {
    DISPLAY_OFF.load(Ordering::Relaxed)
}

/// (Tests: `DBX_DISPLAY_ON`, what moves on a desktop nobody sees moves while the display is off too.)
fn tested_as_on() -> bool {
    cfg!(debug_assertions) && std::env::var_os("DBX_DISPLAY_ON").is_some()
}

/// PBT_POWERSETTINGCHANGE: `Some(off)` when the display went off or on (it was the other way before).
pub fn display_setting(l: LPARAM) -> Option<bool> {
    if l.0 == 0 {
        return None;
    }
    let s = unsafe { &*(l.0 as *const POWERBROADCAST_SETTING) };
    if s.PowerSetting != GUID_CONSOLE_DISPLAY_STATE || s.DataLength < 1 {
        return None;
    }
    // (0 off, 1 on, 2 dimmed.)
    let off = s.Data[0] == 0 && !tested_as_on();
    let changed = DISPLAY_OFF.swap(off, Ordering::Relaxed) != off;
    if changed {
        log::info!("the display is {}", if off { "off" } else { "on" });
        Some(off)
    } else {
        None
    }
}

/// Whether nobody looks at the desktop of the screen `hwnd` is on: the display off, the PC locked
/// (or a screen saver), a full-screen game or presentation, a maximized window in front of it. Or
/// Battery saver is on.
pub fn unseen(hwnd: HWND) -> bool {
    if DISPLAY_OFF.load(Ordering::Relaxed) {
        return true;
    }
    unsafe {
        if let Ok(q) = SHQueryUserNotificationState() {
            if q == QUNS_NOT_PRESENT || q == QUNS_BUSY || q == QUNS_RUNNING_D3D_FULL_SCREEN || q == QUNS_PRESENTATION_MODE {
                return true;
            }
        }
        let mut ps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut ps).is_ok() && ps.SystemStatusFlag == 1 {
            return true;
        }
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        !fg.is_invalid() && pid != std::process::id() && IsZoomed(fg).as_bool() && MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
    }
}

/// The windows over the one `hwnd` is (in) that nothing under them shows through, in px. (A
/// window this is not sure of — see-through, shaped, with no frame, an overlay — is left out.)
pub fn covers(hwnd: HWND) -> Vec<RECT> {
    struct To {
        root: HWND,
        rgn: HRGN,
        found: bool,
        v: Vec<RECT>,
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let to = unsafe { &mut *(l.0 as *mut To) };
        if h == to.root {
            to.found = true;
            return BOOL(0);
        }
        unsafe {
            if to.v.len() < 64 && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() {
                if let Some(r) = solid(h, to.rgn) {
                    to.v.push(r);
                }
            }
        }
        BOOL(1)
    }
    unsafe {
        let rgn = CreateRectRgn(0, 0, 0, 0);
        let mut to = To { root: GetAncestor(hwnd, GA_ROOT), rgn, found: false, v: vec![] };
        let _ = EnumWindows(Some(each), LPARAM(&mut to as *mut To as isize));
        if !rgn.is_invalid() {
            let _ = DeleteObject(rgn.into());
        }
        // (Not come across: which of them are over it is not known.)
        if to.found {
            to.v
        } else {
            vec![]
        }
    }
}

/// Where window `h` is, when it has a frame and nothing under it shows through.
unsafe fn solid(h: HWND, rgn: HRGN) -> Option<RECT> {
    let (style, ex) = (GetWindowLongW(h, GWL_STYLE) as u32, GetWindowLongW(h, GWL_EXSTYLE) as u32);
    if style & WS_CAPTION.0 != WS_CAPTION.0 || ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT).0 != 0 {
        return None;
    }
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as _, 4);
    if cloaked != 0 {
        return None;
    }
    if !rgn.is_invalid() && GetWindowRgn(h, rgn) != RGN_ERROR {
        return None;
    }
    // (As it is drawn: without the invisible borders it is resized by.)
    let mut r = RECT::default();
    DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as _, std::mem::size_of::<RECT>() as u32).ok()?;
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

/// Whether `covers` hide all of `r`.
pub fn hidden(r: RECT, covers: &[RECT]) -> bool {
    if r.right <= r.left || r.bottom <= r.top {
        return true;
    }
    let mut clipped: Vec<RECT> = Vec::new();
    let mut ys: Vec<i32> = Vec::with_capacity(covers.len() * 2 + 2);
    ys.push(r.top);
    ys.push(r.bottom);
    for c in covers {
        if c.left <= r.left && c.right >= r.right && c.top <= r.top && c.bottom >= r.bottom {
            return true;
        }
        let l = c.left.max(r.left);
        let t = c.top.max(r.top);
        let ri = c.right.min(r.right);
        let b = c.bottom.min(r.bottom);
        if ri > l && b > t {
            clipped.push(RECT { left: l, top: t, right: ri, bottom: b });
            ys.push(t);
            ys.push(b);
        }
    }
    if clipped.is_empty() {
        return false;
    }
    ys.sort_unstable();
    ys.dedup();
    let mut xs: Vec<(i32, i32)> = Vec::with_capacity(clipped.len());
    for band in ys.windows(2) {
        let (y0, y1) = (band[0], band[1]);
        xs.clear();
        for c in &clipped {
            if c.top <= y0 && c.bottom >= y1 {
                xs.push((c.left, c.right));
            }
        }
        if xs.is_empty() {
            return false;
        }
        xs.sort_unstable_by_key(|&(l, _)| l);
        let mut covered = r.left;
        for &(l, ri) in &xs {
            if l > covered {
                return false;
            }
            if ri > covered {
                covered = ri;
                if covered >= r.right {
                    break;
                }
            }
        }
        if covered < r.right {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: r, bottom: b }
    }

    #[test]
    fn hidden_by_windows_together() {
        let w = rc(100, 100, 300, 200);
        assert!(!hidden(w, &[]));
        assert!(!hidden(w, &[rc(0, 0, 300, 199)]));
        assert!(!hidden(w, &[rc(300, 0, 900, 900)]));
        assert!(hidden(w, &[rc(0, 0, 900, 900)]));
        assert!(hidden(w, &[w]));
        // Two side by side, with and without a gap; a hole between others.
        assert!(hidden(w, &[rc(0, 0, 200, 900), rc(200, 0, 900, 900)]));
        assert!(!hidden(w, &[rc(0, 0, 200, 900), rc(201, 0, 900, 900)]));
        assert!(hidden(w, &[rc(150, 120, 250, 180), rc(0, 0, 900, 120), rc(0, 180, 900, 900), rc(0, 0, 150, 900), rc(250, 0, 900, 900)]));
        assert!(!hidden(w, &[rc(150, 120, 250, 180), rc(0, 0, 900, 119), rc(0, 180, 900, 900), rc(0, 0, 150, 900), rc(250, 0, 900, 900)]));
    }

    /// As counted pixel by pixel, for any windows.
    #[test]
    fn hidden_as_counted() {
        let mut x = 7u64;
        let mut rnd = |n: i32| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as i32
        };
        for _ in 0..3000 {
            let mut one = |small: i32| {
                let (l, t) = (rnd(20), rnd(20));
                rc(l, t, l + small + rnd(16), t + small + rnd(16))
            };
            let w = one(1);
            let c: Vec<RECT> = (0..6).map(|_| one(0)).collect();
            let all = (w.left..w.right).all(|x| (w.top..w.bottom).all(|y| c.iter().any(|c| x >= c.left && x < c.right && y >= c.top && y < c.bottom)));
            assert_eq!(hidden(w, &c), all, "{w:?} {c:?}");
        }
    }

    #[test]
    fn many_cascaded_windows_stay_fast() {
        let w = rc(0, 0, 400, 400);
        // 30 small staggered windows above a maximized window covering everything.
        let mut c: Vec<RECT> = (0..30).map(|i| rc(10 + i * 10, 10 + i * 10, 60 + i * 10, 60 + i * 10)).collect();
        c.push(rc(-100, -100, 1000, 1000));
        assert!(hidden(w, &c));
        // Same without the maximized cover, replaced by two halves so the full-cover fast path isn't hit.
        c.pop();
        c.push(rc(-100, -100, 200, 1000));
        c.push(rc(200, -100, 1000, 1000));
        assert!(hidden(w, &c));
    }
}
