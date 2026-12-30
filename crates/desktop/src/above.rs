//! Boxes above windows (Settings › Boxes above windows): a shortcut, or a screen corner, brings
//! the boxes above the open windows for a moment, so a file can be opened or dropped into a box
//! without minimizing anything. The windows behind are dimmed a little. Clicking anywhere
//! outside a box, Esc, the shortcut again, or switching to another app puts them back.
//!
//! How: a top-level window over the monitor (not topmost, so our menus still open above it)
//! takes over the surface's composition visual and input while it is up (`App::hwnd` points at
//! it); the desktop surface gets it back afterwards. Nothing is drawn twice.
//!
//! Dragging while they are up: the dim fades and the window shrinks (its region) to the boxes,
//! so outside them the drag reaches the app below (a file dropped into it), or the desktop where
//! no window is; over a box, the box takes it. Back to the whole screen when the drag ends.

use crate::beat::Gone;
use crate::app::{ease_out, App, Behind};
use deskboxes_core::*;
use deskboxes_render as r;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const HK_ABOVE: i32 = 0x4442;
/// Dimming in, s.
const DIM_S: f32 = crate::pace::NORMAL;
/// How long the pointer rests in the corner before the boxes come up, ms.
const CORNER_MS: u128 = 250;

/// The shortcuts Settings offers: id, modifiers, key.
pub const HOTKEYS: &[(&str, HOT_KEY_MODIFIERS, u32)] = &[
    ("win+shift+d", HOT_KEY_MODIFIERS(MOD_WIN.0 | MOD_SHIFT.0), b'D' as u32),
    ("ctrl+alt+d", HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0), b'D' as u32),
    ("ctrl+shift+space", HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_SHIFT.0), 0x20),
    ("ctrl+alt+b", HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0), b'B' as u32),
];

/// Where other apps' windows are on the monitor (px relative to its top-left, clipped to it):
/// visible, not minimized or cloaked, not ours, not the desktop or the taskbar.
fn app_windows(mon: RECT) -> Vec<RECT> {
    use windows::Win32::Graphics::Dwm::*;
    let mut rects: Vec<RECT> = vec![];
    unsafe extern "system" fn each(hw: HWND, l: LPARAM) -> windows::core::BOOL {
        let v = &mut *(l.0 as *mut Vec<RECT>);
        if !IsWindowVisible(hw).as_bool() || IsIconic(hw).as_bool() {
            return windows::core::BOOL(1);
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hw, DWMWA_CLOAKED, &mut cloaked as *mut u32 as _, 4);
        if cloaked != 0 {
            return windows::core::BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hw, Some(&mut pid));
        if pid == std::process::id() {
            return windows::core::BOOL(1);
        }
        // Click-through overlays (game and recording overlays) cover the screen but show nothing.
        if GetWindowLongW(hw, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 {
            return windows::core::BOOL(1);
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(hw, &mut cls) as usize;
        let c = String::from_utf16_lossy(&cls[..n]);
        if matches!(c.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return windows::core::BOOL(1);
        }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(hw, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as _, std::mem::size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(hw, &mut r);
        }
        if r.right > r.left && r.bottom > r.top {
            v.push(r);
        }
        windows::core::BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut rects as *mut Vec<RECT> as isize));
    }
    rects
        .into_iter()
        .filter_map(|r| {
            let (l, t, rr, b) = (r.left.max(mon.left) - mon.left, r.top.max(mon.top) - mon.top, r.right.min(mon.right) - mon.left, r.bottom.min(mon.bottom) - mon.top);
            (rr > l && b > t).then_some(RECT { left: l, top: t, right: rr, bottom: b })
        })
        .collect()
}

/// The monitor's pixels where other apps' windows are, captured directly at `1/down` scale
/// (premultiplied BGRA; transparent where the desktop shows, so boxes are never blurred into their
/// own backdrop). Capturing at `1/down` cuts transient DIB + Vec + GPU upload memory by `down^2` (16x).
fn capture_windows(mon: RECT, inside: &[RECT], down: u32) -> Option<deskboxes_core::snapshot::IconImage> {
    use windows::Win32::Graphics::Gdi::*;
    let (w, h) = (mon.right - mon.left, mon.bottom - mon.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let down = down.max(1) as i32;
    let (bw, bh) = ((w + down - 1) / down, (h + down - 1) / down);
    let bytes = (bw as usize).checked_mul(bh as usize)?.checked_mul(4)?;
    // (Tests: a desktop that is not on screen has no picture. A file of its pixels, BGRA.)
    if let Some(all) = std::env::var_os("DBX_WINDOWS").and_then(|p| std::fs::read(p).ok()).filter(|v| v.len() == w as usize * h as usize * 4) {
        let mut out = vec![0u8; bytes];
        for (i, px) in out.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as i32 % bw * down, i as i32 / bw * down);
            if inside.iter().any(|r| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)) {
                let at = (y as usize * w as usize + x as usize) * 4;
                px.copy_from_slice(&all[at..at + 4]);
            }
        }
        return Some(deskboxes_core::snapshot::IconImage { w: bw as u32, h: bh as u32, bgra: out });
    }
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        if mem.is_invalid() {
            ReleaseDC(None, screen);
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: bw, biHeight: -bh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return None;
        };
        let old = SelectObject(mem, dib.into());
        if bits.is_null() || old.is_invalid() {
            let _ = DeleteDC(mem);
            let _ = DeleteObject(dib.into());
            ReleaseDC(None, screen);
            return None;
        }
        let _ = SetStretchBltMode(mem, HALFTONE);
        let _ = SetBrushOrgEx(mem, 0, 0, None);
        let ok = StretchBlt(mem, 0, 0, bw, bh, Some(screen), mon.left, mon.top, w, h, SRCCOPY).as_bool();
        SelectObject(mem, old);
        let src = std::slice::from_raw_parts(bits as *const u8, bytes);
        // Only the windows' pixels, opaque; the rest transparent.
        let mut out = vec![0u8; src.len()];
        if ok {
            let row = (bw * 4) as usize;
            for r in inside {
                let l = (r.left / down).clamp(0, bw);
                let t = (r.top / down).clamp(0, bh);
                let ri = ((r.right + down - 1) / down).clamp(0, bw);
                let b = ((r.bottom + down - 1) / down).clamp(0, bh);
                for y in t..b {
                    let a = y as usize * row + l as usize * 4;
                    let end = y as usize * row + ri as usize * 4;
                    out[a..end].copy_from_slice(&src[a..end]);
                    for px in out[a..end].chunks_exact_mut(4) {
                        px[3] = 255;
                    }
                }
            }
        }
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        ok.then_some(deskboxes_core::snapshot::IconImage { w: bw as u32, h: bh as u32, bgra: out })
    }
}

impl App {
    /// (Re)register the shortcut from Settings; remembers whether Windows gave it to us.
    pub fn register_above_hotkey(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.msg_hwnd), HK_ABOVE);
            self.above_hotkey_ok = true;
            let want = self.settings.above.hotkey.clone();
            if let Some((_, m, vk)) = HOTKEYS.iter().find(|(id, _, _)| *id == want) {
                self.above_hotkey_ok = RegisterHotKey(Some(self.msg_hwnd), HK_ABOVE, *m | MOD_NOREPEAT, *vk).is_ok();
                if !self.above_hotkey_ok {
                    log::warn!("boxes above windows: shortcut {want} is taken");
                }
            }
        }
    }

    /// Only the screen whose surface was moved. While drawing the others, their icons and
    /// widgets stay on their own desktops.
    pub fn is_above(&self) -> bool {
        self.above.is_some_and(|(hw, _, _)| hw == self.hwnd)
    }

    /// How far the windows behind are dimmed (0..dim).
    pub fn above_dim(&self) -> f32 {
        let undim = match self.above_undim {
            Some((true, t0)) => 1.0 - ease_out(t0.gone() / DIM_S),
            Some((false, t0)) => ease_out(t0.gone() / DIM_S),
            None => 1.0,
        };
        match &self.above {
            Some((_, _, t0)) if self.settings.above.dim => 0.24 * ease_out(t0.gone() / DIM_S) * undim,
            _ => 0.0,
        }
    }

    pub fn above_animating(&self) -> bool {
        self.is_above() && (self.above.is_some_and(|(_, _, t0)| t0.gone() < DIM_S)
            || self.above_undim.is_some_and(|(_, t0)| t0.gone() < DIM_S))
    }

    /// The desktop is in front (it, or our surface, has the focus), or no app window is open on
    /// the screen: the boxes are in front already, so the shortcut and the corner do nothing.
    pub fn desktop_in_front(&self) -> bool {
        // (A test's window, on a desktop where nothing is ever in front: by the windows there are.)
        if !self.desktop_mode {
            return app_windows(self.mon).is_empty();
        }
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() {
                return true;
            }
            let root = GetAncestor(fg, GA_ROOT);
            let mut cls = [0u16; 64];
            let n = GetClassNameW(root, &mut cls) as usize;
            let c = String::from_utf16_lossy(&cls[..n]);
            let mut pid = 0u32;
            GetWindowThreadProcessId(root, Some(&mut pid));
            if matches!(c.as_str(), "Progman" | "WorkerW") || pid == std::process::id() {
                return true;
            }
        }
        app_windows(self.mon).is_empty()
    }

    /// A drag starts over the boxes (ours, or one from an app entering them): the dim fades, then
    /// the window shrinks to the boxes so the apps behind can take the drop.
    pub fn above_drag_begin(&mut self) {
        if !self.is_above() || self.above_drag.is_some() {
            return;
        }
        log::info!("boxes above windows: drag; the windows behind take drops outside the boxes");
        self.above_drag = Some(crate::beat::now());
        self.above_undim = Some((true, crate::beat::now()));
        unsafe {
            SetTimer(Some(self.msg_hwnd), crate::app::T_ABOVE_DRAG, 40, None);
        }
        crate::anim::set(true);
        self.invalidate();
    }

    /// The drag is over (dropped or cancelled): the whole screen again, dimmed again, and the
    /// desktop behind shown as it is now (an icon may have been dropped there).
    pub fn above_drag_end(&mut self) {
        if self.above_drag.take().is_none() {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), crate::app::T_ABOVE_DRAG);
        }
        self.set_above_region(vec![]);
        if self.is_above() {
            self.above_undim = Some((false, crate::beat::now()));
            self.redraw_still();
        } else {
            self.above_undim = None;
        }
        crate::anim::set(true);
        self.invalidate();
    }

    /// While dragging: once the dim is gone, the window covers only the boxes (as they are now:
    /// one opened on hover grows). And the drag's end, noticed by the buttons being up (a drag
    /// from an app that ends elsewhere doesn't tell us).
    pub fn above_drag_tick(&mut self) {
        let Some(t0) = self.above_drag else {
            unsafe {
                let _ = KillTimer(Some(self.msg_hwnd), crate::app::T_ABOVE_DRAG);
            }
            return;
        };
        let held = unsafe { [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|v| GetAsyncKeyState(v.0 as i32) as u16 & 0x8000 != 0) };
        if !held && self.own_drag.is_none() {
            self.above_drag_end();
            return;
        }
        if t0.gone() >= DIM_S {
            let s = self.scale;
            let (ox, oy) = self.above_off;
            let rects: Vec<(i32, i32, i32, i32)> = self
                .layout
                .boxes
                .iter()
                .map(|b| self.shown_rect(b).inflate(2.0))
                .map(|r| ((r.x * s).floor() as i32 - ox, (r.y * s).floor() as i32 - oy, (r.right() * s).ceil() as i32 - ox, (r.bottom() * s).ceil() as i32 - oy))
                .collect();
            self.set_above_region(rects);
        }
        // The WM_TIMER dispatcher kills every timer it dispatches: armed again while the drag
        // lasts (to shrink the window after the dim, and to notice a drag ending elsewhere).
        if self.above_drag.is_some() {
            unsafe {
                SetTimer(Some(self.msg_hwnd), crate::app::T_ABOVE_DRAG, 40, None);
            }
        }
    }

    /// The boxes-above window answers (and shows) only inside `rects` (empty: everywhere).
    fn set_above_region(&mut self, rects: Vec<(i32, i32, i32, i32)>) {
        if rects == self.above_rgn {
            return;
        }
        let Some((hw, _, _)) = self.above else {
            self.above_rgn.clear();
            return;
        };
        unsafe {
            use windows::Win32::Graphics::Gdi::*;
            if rects.is_empty() {
                SetWindowRgn(hw, None, true);
            } else {
                let rgn = CreateRectRgn(0, 0, 0, 0);
                for (l, t, r, b) in &rects {
                    let one = CreateRectRgn(*l, *t, *r, *b);
                    CombineRgn(Some(rgn), Some(rgn), Some(one), RGN_OR);
                    let _ = DeleteObject(one.into());
                }
                // (Windows owns the region from here.)
                SetWindowRgn(hw, Some(rgn), true);
            }
        }
        self.above_rgn = rects;
    }

    /// The desktop window behind the boxes-above window, drawn again (its icons as they are now).
    pub fn redraw_still(&mut self) {
        if let Some(surf) = self.surf.take() {
            let r = self.as_desktop(|a| surf.redraw_still(&a.gpu, a.scale, &|dc| a.paint_still(dc)));
            if let Err(e) = r {
                log::warn!("boxes above windows: desktop behind: {e}");
            }
            self.surf = Some(surf);
        }
    }

    /// `f` with the blurred wallpaper the desktop has behind its glass (the boxes above have the
    /// windows'), and drawn: the live glass is not there meanwhile.
    fn as_desktop<T>(&mut self, f: impl FnOnce(&App) -> T) -> T {
        let swap = |a: &mut App| {
            if let Some(b) = a.saved_backdrops.as_mut() {
                std::mem::swap(b, &mut a.backdrops);
            }
            a.liquid.swap_desk();
        };
        swap(self);
        let up = std::mem::replace(&mut self.glass_up, false);
        let r = f(self);
        self.glass_up = up;
        swap(self);
        r
    }

    pub fn toggle_above(&mut self) {
        self.set_above(self.above.is_none());
    }

    pub fn set_above(&mut self, on: bool) {
        if on == self.above.is_some() {
            return;
        }
        // A search or undo can switch screens without moving the pointer. Return the
        // visual and the cached backdrops to the screen that lent them.
        if let Some((hw, _, _)) = self.above.filter(|(hw, _, _)| *hw != self.hwnd) {
            if let Some(k) = self.screen_of_hwnd(hw) {
                let cur = self.cur;
                self.use_screen(k);
                self.set_above(false);
                self.use_screen(cur);
            }
            return;
        }
        if on {
            let t0 = Instant::now();
            let Some((sw, sh)) = self.surf.as_ref().map(|s| (s.w as i32, s.h as i32)) else { return };
            // Over the work area only: the taskbar stays in front (a window as big as the screen
            // is taken for a full-screen app and the taskbar goes behind it, uncovering the parts
            // of boxes it hides).
            let work = unsafe {
                let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO { cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32, ..Default::default() };
                let hm = windows::Win32::Graphics::Gdi::MonitorFromPoint(POINT { x: self.mon.left, y: self.mon.top }, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST);
                let _ = windows::Win32::Graphics::Gdi::GetMonitorInfoW(hm, &mut mi);
                mi.rcWork
            };
            let (x, y) = (work.left.max(self.origin_px.x), work.top.max(self.origin_px.y));
            let (r, b) = (work.right.min(self.origin_px.x + sw), work.bottom.min(self.origin_px.y + sh));
            let (w, h) = ((r - x).max(1), (b - y).max(1));
            let off = (x - self.origin_px.x, y - self.origin_px.y);
            let hw = unsafe {
                CreateWindowExW(
                    WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW,
                    w!("DeskboxesAbove"),
                    w!("Deskboxes"),
                    WS_POPUP,
                    x,
                    y,
                    w,
                    h,
                    None,
                    None,
                    GetModuleHandleW(None).ok().map(|m| m.into()),
                    None,
                )
            };
            let Ok(hw) = hw else {
                log::warn!("boxes above windows: no window");
                return;
            };
            self.front_back();
            // The windows behind, as they are now, in place of the wallpaper.
            self.above_backdrops();
            // What only the desktop shows is put away first.
            self.end_rename(true);
            self.set_tucked(false);
            self.side_shut();
            // The desktop keeps showing the wallpaper, its icons and widgets meanwhile.
            let r = if let Some(mut surf) = self.surf.take() {
                let result = self.as_desktop(|a| surf.retarget(&a.gpu, Some(hw), off, Some((a.scale, &|dc| a.paint_still(dc)))));
                self.surf = Some(surf);
                result
            } else {
                Err(E_UNEXPECTED.into())
            };
            if let Err(e) = r {
                unsafe {
                    let _ = DestroyWindow(hw);
                }
                self.restore_backdrops();
                self.draw_failed(&e);
                self.invalidate();
                return;
            }
            self.above_off = off;
            self.above = Some((hw, self.hwnd, crate::beat::now()));
            self.above_had_front = false;
            self.above_drag = None;
            self.above_undim = None;
            self.above_rgn.clear();
            self.hwnd = hw;
            self.hover = None;
            // Its first frame is there before the window is: shown first, it had the desktop's last
            // one, icons and widgets, for a moment.
            if !self.draw_now() {
                self.set_above(false);
                return;
            }
            unsafe {
                let _ = windows::Win32::System::Ole::RegisterDragDrop(hw, &crate::droptarget::DropTarget::create(hw));
                let _ = ShowWindow(hw, SW_SHOW);
                self.above_had_front = SetForegroundWindow(hw).as_bool();
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hw));
            }
            log::info!("boxes above windows: up in {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0);
            self.above_poll();
            log::info!("boxes above windows: on");
        } else {
            if self.above_drag.take().is_some() {
                self.set_above_region(vec![]);
                unsafe {
                    let _ = KillTimer(Some(self.msg_hwnd), crate::app::T_ABOVE_DRAG);
                }
            }
            self.above_undim = None;
            self.above_rgn.clear();
            let Some((hw, desk, _)) = self.above.take() else { return };
            self.side_shut();
            self.cancel_drag();
            self.hwnd = desk;
            if let Some(surf) = self.surf.as_mut() {
                if let Err(e) = surf.retarget(&self.gpu, None, (0, 0), None) {
                    self.draw_failed(&e);
                }
            }
            self.above_off = (0, 0);
            self.restore_backdrops();
            self.hover = None;
            // (Over a live wallpaper the glass is made again: its still copy until that shows.)
            (self.glass_up, self.glass_asked) = (false, false);
            // The desktop as it is, then the window goes.
            self.draw_now();
            unsafe {
                let _ = windows::Win32::System::Ole::RevokeDragDrop(hw);
                crate::uia::forget(hw);
                let _ = DestroyWindow(hw);
            }
            self.above_poll();
            log::info!("boxes above windows: off");
        }
        crate::anim::set(true);
        // (The page's widgets' moving pictures stop meanwhile, and go on after.)
        self.widget_tick();
    }

    /// A frame now, and on screen when this returns.
    fn draw_now(&mut self) -> bool {
        self.draw();
        if let Err(e) = self.gpu.commit_and_wait() {
            self.draw_failed(&e);
            return false;
        }
        self.frame_ok
    }

    /// The boxes' backdrops while they are above the windows: what is behind them now (the
    /// windows where there are windows, the wallpaper elsewhere), blurred as their wallpaper is.
    fn above_backdrops(&mut self) {
        let t0 = Instant::now();
        let (mw, mh) = ((self.mon.right - self.mon.left) as u32, (self.mon.bottom - self.mon.top) as u32);
        let inside = app_windows(self.mon);
        if inside.is_empty() {
            return;
        }
        let mon = self.mon;
        self.liquid_over_windows(|down| capture_windows(mon, &inside, down));
        let Some(cap) = capture_windows(self.mon, &inside, self.backdrop_down) else {
            log::warn!("boxes above windows: no capture; boxes keep the wallpaper");
            return;
        };
        let Ok(cap) = self.gpu.bitmap(&cap) else { return };
        let Some((img, bg, pos, _, _)) = self.wall_from() else { return };
        // The wallpaper, then the windows over it, as small as they are blurred.
        let (bw, bh) = (mw.div_ceil(self.backdrop_down), mh.div_ceil(self.backdrop_down));
        let (k, all) = (1.0 / self.backdrop_down as f32, deskboxes_render::rect(0.0, 0.0, bw as f32, bh as f32));
        let Ok(behind) = self.gpu.offscreen(bw, bh, |dc| {
            unsafe { dc.d2d().Clear(Some(&bg)) };
            if let Some((b, (ow, oh))) = &img {
                let d = deskboxes_render::wallpaper_rect(pos, *ow as f32, *oh as f32, mw as f32, mh as f32);
                deskboxes_render::draw_bitmap(dc, b, deskboxes_render::rect(d.left * k, d.top * k, (d.right - d.left) * k, (d.bottom - d.top) * k), 1.0);
            }
            deskboxes_render::draw_bitmap(dc, &cap, all, 1.0);
            Ok(())
        }) else {
            return;
        };
        // (Mica shows the wallpaper, whatever is in front of it.)
        let mut fresh: std::collections::HashMap<Behind, r::Bitmap> = self.backdrops.iter().filter(|(k, _)| matches!(k, Behind::Made(m) if m.kind == r::Kind::Mica)).map(|(k, b)| (*k, b.clone())).collect();
        let black = deskboxes_render::rgba(0, 0, 0, 1.0);
        if let Ok(base) = self.gpu.wallpaper_base(Some((&behind, (mw, mh))), black, 2, mw, mh, self.backdrop_down) {
            let made = self.widget_materials().chain(self.box_materials()).map(Behind::Made);
            let blurs = self.layout.boxes.iter().map(|b| b.style.blur as i32).chain([self.settings.default_style.blur as i32]);
            for k in blurs.filter(|b| *b >= 1).map(Behind::Blur).chain(made) {
                if let std::collections::hash_map::Entry::Vacant(slot) = fresh.entry(k) {
                    if let Ok(bm) = self.make_behind(&base, k) {
                        slot.insert(bm);
                    }
                }
            }
        }
        self.saved_backdrops = Some(std::mem::replace(&mut self.backdrops, fresh));
        log::info!("boxes above windows: backdrops from the screen in {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0);
    }

    /// Back on the desktop: the wallpaper's backdrops again.
    fn restore_backdrops(&mut self) {
        self.liquid.desk_again();
        if let Some(b) = self.saved_backdrops.take() {
            self.backdrops = b;
        }
        self.ensure_liquid();
    }

    /// Keep polling (the corner, and who is in front) while it can matter.
    pub fn above_poll(&mut self) {
        unsafe {
            if self.above.is_some() || !self.settings.above.corner.is_empty() {
                SetTimer(Some(self.msg_hwnd), crate::app::T_ABOVE, 120, None);
            } else {
                let _ = KillTimer(Some(self.msg_hwnd), crate::app::T_ABOVE);
            }
        }
    }

    /// Another app came to the front (a file opened from a box, Alt+Tab, a click on the taskbar):
    /// put the boxes back. Our own menus and Settings keep them up. A corner reached while
    /// dragging from another app cannot take the foreground in the first place.
    pub fn above_check_foreground(&mut self) {
        // (Not in the middle of a drag: it goes where it was going first.)
        let Some((hw, desk, _)) = self.above else { return };
        if self.above_drag.is_some() {
            return;
        }
        unsafe {
            let fg = GetForegroundWindow();
            // Show Desktop can minimize the overlay or raise its owner before the very first
            // poll. In both cases the desktop is left with paint_still and no input (#15).
            let desktop = !fg.is_invalid() && fg == GetAncestor(desk, GA_ROOT);
            if IsIconic(hw).as_bool() || !IsWindowVisible(hw).as_bool() || desktop {
                self.set_above(false);
                return;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            let ours = !fg.0.is_null() && (pid == std::process::id() || self.host_child.as_ref().map(|c| c.id() == pid).unwrap_or(false));
            if ours {
                self.above_had_front = true;
            } else if self.above_had_front {
                self.set_above(false);
            }
        }
    }

    /// Hot corner: the pointer resting in the chosen corner of the monitor brings the boxes up.
    pub fn corner_tick(&mut self) {
        let c = self.settings.above.corner.clone();
        if c.is_empty() {
            self.corner_since = None;
            return;
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        // (Several screens: the corner of the screen the pointer is on.)
        let k = if self.multi_screen() && self.above.is_none() { self.screen_at(p.x, p.y).unwrap_or(self.cur) } else { self.cur };
        let m = if k == self.cur { self.mon } else { self.screens[k].mon_rect };
        let (l, t, r, b) = (p.x <= m.left + 1, p.y <= m.top + 1, p.x >= m.right - 2, p.y >= m.bottom - 2);
        // On this monitor (a monitor beside it lines up with its edges too).
        let on_mon = p.x >= m.left && p.x < m.right && p.y >= m.top && p.y < m.bottom;
        let inside = on_mon
            && match c.as_str() {
                "tl" => l && t,
                "tr" => r && t,
                "bl" => l && b,
                _ => r && b,
            };
        // (With a button held too: dragging a file from a window to the corner brings the boxes
        // up to drop it into one.)
        if !inside {
            self.corner_since = None;
            return;
        }
        match self.corner_since {
            None => self.corner_since = Some(crate::beat::now()),
            Some(t0) if t0.elapsed().as_millis() >= CORNER_MS && self.above.is_none() => {
                self.corner_since = Some(Instant::now() + std::time::Duration::from_secs(3600));
                if self.desktop_in_front() {
                    log::info!("boxes above windows: corner ignored (the desktop is in front)");
                } else {
                    self.enter_screen(k);
                    self.set_above(true);
                }
            }
            _ => {}
        }
    }

    /// The pointer pressed outside every box while the boxes are up: put them back.
    pub fn above_click_outside(&mut self, p: Pt) -> bool {
        // (The sidebar comes up with the boxes: a click on it, or its tab, is its own.)
        if self.is_above() && !self.side_takes(p) && matches!(self.hit_test(p), crate::app::Hit::Empty) {
            self.set_above(false);
            return true;
        }
        false
    }
}
