//! Windows of our own besides the desktop: quick paste (a popup) and the Space preview (a window
//! with Windows' own frame and snapping, and our title bar and buttons). Made when asked for
//! and gone when closed: neither takes memory or a timer meanwhile. The popup is Acrylic of our own
//! (Windows' turns into one gray whenever the popup is not the active window), the window has Windows'
//! Mica; where neither can be had, a plain background.

use crate::app::{with, App};
use deskboxes_render::{self as r, rgba, Color, Dc, Gpu};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Popup,
    Window,
    /// A tooltip: never active, the pointer goes through it, and it draws its own corners and shadow.
    Tip,
}

/// Our title bar's height, DIPs, and a caption button's width. The buttons are as tall as the bar:
/// Windows' own would be 30 whatever it is (so the window has no `WS_SYSMENU`, which brings them).
pub const TITLE_H: f32 = 40.0;
const CAPTION_W: f32 = 46.0;

/// Minimize, maximize and close.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Caption {
    Min,
    Max,
    Close,
}

impl Caption {
    /// Where each is in a window `w` wide, DIPs.
    pub fn all(w: f32) -> [(Caption, deskboxes_core::Rect); 3] {
        let at = |i: f32| deskboxes_core::Rect::new(w - i * CAPTION_W, 0.0, CAPTION_W, TITLE_H);
        [(Caption::Min, at(3.0)), (Caption::Max, at(2.0)), (Caption::Close, at(1.0))]
    }

    /// What Windows calls it: over `HTMAXBUTTON` it shows its snap layouts.
    pub fn hit(self) -> u32 {
        match self {
            Caption::Min => HTMINBUTTON,
            Caption::Max => HTMAXBUTTON,
            Caption::Close => HTCLOSE,
        }
    }

    pub fn of(hit: usize) -> Option<Caption> {
        [Caption::Min, Caption::Max, Caption::Close].into_iter().find(|c| c.hit() as usize == hit)
    }

    pub fn glyph(self, maximized: bool) -> &'static str {
        match self {
            Caption::Min => "\u{E921}",
            Caption::Max if maximized => "\u{E923}",
            Caption::Max => "\u{E922}",
            Caption::Close => "\u{E8BB}",
        }
    }
}

pub struct PaneWin {
    pub hwnd: HWND,
    pane: r::Pane,
    back: Color,
    glass: bool,
}

impl PaneWin {
    /// A window at `at` (px), not shown yet.
    /// (`plain`: Windows shows no materials now.)
    pub fn open(gpu: &Gpu, kind: Kind, title: &str, at: RECT, light: bool, plain: bool) -> r::R<PaneWin> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let class = w!("DeskboxesPane");
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                RegisterClassExW(&WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(proc),
                    hInstance: hinst.into(),
                    lpszClassName: class,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                });
            });
            let (style, ex) = match kind {
                Kind::Popup => (WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST),
                Kind::Tip => (WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT),
                Kind::Window => (WS_OVERLAPPEDWINDOW & !WS_SYSMENU, WS_EX_APPWINDOW),
            };
            let hwnd = CreateWindowExW(
                ex | WS_EX_NOREDIRECTIONBITMAP,
                class,
                &HSTRING::from(title),
                style,
                at.left,
                at.top,
                at.right - at.left,
                at.bottom - at.top,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, match kind { Kind::Popup => 0, Kind::Window => 1, Kind::Tip => 2 });
            let set = |what: DWMWINDOWATTRIBUTE, v: i32| DwmSetWindowAttribute(hwnd, what, &v as *const i32 as _, 4).is_ok();
            set(DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(!light));
            let tip = kind == Kind::Tip;
            set(DWMWA_WINDOW_CORNER_PREFERENCE, if tip { DWMWCP_DONOTROUND } else { DWMWCP_ROUND }.0);
            let popup = kind != Kind::Window;
            let asked = if popup { set(DWMWA_USE_HOSTBACKDROPBRUSH, 1) } else { set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW.0) };
            let glass = !gpu.software && !(popup && plain) && asked && (tip || DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 }).is_ok());
            if kind == Kind::Window {
                // (The frame is asked for again, now that `proc` knows it is a window: no caption.)
                let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            let made = crate::undobar::made(light);
            let solid = if popup { made.plain() } else if light { rgba(0xF3, 0xF3, 0xF3, 1.0) } else { rgba(0x20, 0x20, 0x20, 1.0) };
            let mut pane = r::Pane::new(gpu, hwnd).inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })?;
            let glass = glass && (!popup || pane.made_of(gpu, hwnd, made).inspect_err(|e| log::warn!("popup: no Acrylic: {e}")).is_ok());
            // (Around a tooltip there is nothing: it draws its card itself.)
            let back = if glass || tip { Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 } } else { solid };
            Ok(PaneWin { hwnd, pane, back, glass })
        }
    }

    pub fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    fn px(&self) -> (u32, u32) {
        let mut c = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut c);
        }
        ((c.right - c.left).max(1) as u32, (c.bottom - c.top).max(1) as u32)
    }

    /// Its inside, in DIPs.
    pub fn size(&self) -> (f32, f32) {
        let ((w, h), s) = (self.px(), self.scale());
        (w as f32 / s, h as f32 / s)
    }

    pub fn draw(&mut self, gpu: &Gpu, f: impl FnOnce(&Dc) -> r::R<()>) -> r::R<()> {
        let (px, s, back) = (self.px(), self.scale(), self.back);
        self.pane.draw(gpu, px, s, back, f)
    }

    /// Whether what it leaves clear shows the material.
    pub fn glass(&self) -> bool {
        self.glass
    }

    /// Draw a tooltip: `card` of it is glass, and `a` of all of it is there.
    pub fn draw_card(&mut self, gpu: &Gpu, scale: f32, card: r::RectF, rad: f32, a: f32, f: impl FnOnce(&Dc) -> r::R<()>) -> r::R<()> {
        let (w, h) = self.px();
        self.pane.draw_on(gpu, (w, h), scale, self.back, (card, rad, a), |dc| {
            r::push_layer(dc, r::rect(0.0, 0.0, w as f32 / scale, h as f32 / scale), a)?;
            let res = f(dc);
            r::pop_layer(dc);
            res
        })
    }

    /// Shown, in front, with the keyboard.
    pub fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.hwnd));
        }
    }

    pub fn maximized(&self) -> bool {
        unsafe { IsZoomed(self.hwnd) }.as_bool()
    }

    /// Does what the caption button says.
    pub fn press(&self, c: Caption) {
        unsafe {
            let _ = match c {
                Caption::Min => ShowWindow(self.hwnd, SW_MINIMIZE).ok(),
                Caption::Max => ShowWindow(self.hwnd, if self.maximized() { SW_RESTORE } else { SW_MAXIMIZE }).ok(),
                Caption::Close => PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)),
            };
        }
    }
}

impl Drop for PaneWin {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The work area of the monitor point (`x`, `y`) is on, px.
pub fn work_at(x: i32, y: i32) -> RECT {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    }
}

/// A `w` x `h` window near `x`, `y`, all of it in `work`.
pub fn fitted(work: RECT, x: i32, y: i32, w: i32, h: i32) -> RECT {
    let (w, h) = (w.min(work.right - work.left), h.min(work.bottom - work.top));
    let (x, y) = (x.clamp(work.left, work.right - w), y.clamp(work.top, work.bottom - h));
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if GetWindowLongPtrW(h, GWLP_USERDATA) == 1 {
            if let Some(r) = frame(h, m, w, l) {
                return r;
            }
        }
        if m == WM_NCHITTEST && GetWindowLongPtrW(h, GWLP_USERDATA) == 2 {
            return LRESULT(HTTRANSPARENT as isize);
        }
        if let Some(r) = with(|app| app.pane_message(h, m, w, l)).flatten() {
            return r;
        }
        DefWindowProcW(h, m, w, l)
    }
}

/// A window whose client area goes up to its top edge.
unsafe fn frame(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    match m {
        WM_NCCALCSIZE if w.0 != 0 => {
            let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
            let top = p.rgrc[0].top;
            let r = DefWindowProcW(h, m, w, l);
            let dpi = GetDpiForWindow(h);
            // (Maximized, a window reaches past the screen by its frame.)
            p.rgrc[0].top = if IsZoomed(h).as_bool() { top + GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) } else { top };
            Some(r)
        }
        WM_NCHITTEST => {
            let mut r = LRESULT(0);
            if DwmDefWindowProc(h, m, w, l, &mut r).as_bool() {
                return Some(r);
            }
            let r = DefWindowProcW(h, m, w, l);
            if r.0 != HTCLIENT as isize {
                return Some(r);
            }
            let mut p = POINT { x: (l.0 & 0xFFFF) as i16 as i32, y: ((l.0 >> 16) & 0xFFFF) as i16 as i32 };
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(h, &mut p);
            let s = GetDpiForWindow(h).max(96) as f32 / 96.0;
            if !IsZoomed(h).as_bool() && p.y < (4.0 * s) as i32 {
                return Some(LRESULT(HTTOP as isize));
            }
            let (x, y) = (p.x as f32 / s, p.y as f32 / s);
            if y >= TITLE_H {
                return Some(LRESULT(HTCLIENT as isize));
            }
            Some(LRESULT(with(|app| app.pane_hit(h, x, y)).unwrap_or(HTCAPTION) as isize))
        }
        // (The caption buttons are ours: Windows would wait here for the button to come up, and
        // draw its own.)
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_NCLBUTTONUP if Caption::of(w.0).is_some() => {
            with(|app| app.pane_message(h, m, w, l));
            Some(LRESULT(0))
        }
        _ => None,
    }
}

impl App {
    fn pane_message(&mut self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if self.quick.as_ref().is_some_and(|q| q.win.hwnd == h) {
            return self.quick_message(m, w, l);
        }
        if self.peek.as_ref().is_some_and(|p| p.win.hwnd == h) {
            return self.peek_message(m, w, l);
        }
        None
    }

    /// What of a title bar is at (`x`, `y`), as Windows names it.
    fn pane_hit(&self, h: HWND, x: f32, y: f32) -> u32 {
        match self.peek_button_at(x, y).filter(|_| self.peek.as_ref().is_some_and(|p| p.win.hwnd == h)) {
            Some(crate::peek::Btn::Caption(c)) => c.hit(),
            Some(_) => HTCLIENT,
            None => HTCAPTION,
        }
    }

    /// The graphics device is gone: these windows were drawn with it.
    pub fn panes_forget_device(&mut self) {
        self.quick = None;
        self.peek = None;
        self.tip_win = None;
    }

    /// Something in one of these windows began to glide: frames until it is there.
    pub(crate) fn panes_glide(&self) {
        let quick = self.quick.as_ref().filter(|q| q.moving()).map(|q| q.win.hwnd);
        let peek = self.peek.as_ref().filter(|p| p.moving()).map(|p| p.win.hwnd);
        let tip = self.tip_moving().then(|| self.tip_hwnd());
        crate::anim::pane_frames(quick.or(peek).or(tip).map_or(0, crate::anim::monitor_of));
    }

    /// A frame while something in one of these windows glides.
    pub(crate) fn panes_frame(&mut self) {
        // (Asked before drawing: the last one is drawn where it stands still.)
        self.panes_glide();
        if self.quick.is_some() {
            self.quick_draw();
        }
        if self.peek.is_some() {
            self.peek_draw();
        }
        self.tip_draw();
        if let Some(p) = self.peek.as_mut() {
            p.settle();
        }
    }
}

/// A mouse message's point, DIPs.
pub fn point(l: LPARAM, scale: f32) -> (f32, f32) {
    ((l.0 & 0xFFFF) as i16 as f32 / scale, ((l.0 >> 16) & 0xFFFF) as i16 as f32 / scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_buttons_fill_the_title_bar_to_its_corner() {
        let all = Caption::all(900.0);
        assert!(all.iter().all(|(c, r)| r.y == 0.0 && r.h == TITLE_H && Caption::of(c.hit() as usize) == Some(*c)));
        assert!(all.windows(2).all(|p| p[0].1.right() == p[1].1.x) && all[2].1.right() == 900.0);
        assert_eq!(Caption::of(HTCAPTION as usize), None);
    }

    #[test]
    fn windows_stay_on_the_screen() {
        let work = RECT { left: 100, top: 0, right: 1100, bottom: 800 };
        let at = |r: RECT| (r.left, r.top, r.right, r.bottom);
        assert_eq!(at(fitted(work, 300, 200, 400, 300)), (300, 200, 700, 500));
        assert_eq!(at(fitted(work, 1050, 790, 400, 300)), (700, 500, 1100, 800));
        assert_eq!(at(fitted(work, 0, -50, 400, 300)), (100, 0, 500, 300));
        assert_eq!(at(fitted(work, 0, 0, 5000, 5000)), (100, 0, 1100, 800));
    }
}
