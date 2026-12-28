//! Tooltips. A window of their own, as Windows' are: only so does their Acrylic show all that lies under
//! them, a widget too. (In the desktop's window it could show the wallpaper only: over a widget that was a
//! hole, which could not fade and had rough corners.) The glass, the shadow and the words fade as one.

use crate::app::{App, TIP_FADE_S, TIP_OUT_S};
use crate::panes::{Kind, PaneWin};
use crate::widgets::{gfx, win};
use deskboxes_core::{Pt, Rect};
use deskboxes_render as r;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

/// How wide its text may get, and the room around it.
const WIDEST: f32 = 380.0;
const PAD: (f32, f32) = (9.0, 7.0);
const RADIUS: f32 = 4.0;
/// The room for its shadow, around it in its window.
const ROOM: f32 = 9.0;
/// Between it and what it is about.
const GAP: f32 = 8.0;

/// Where a tooltip belongs, in the desktop's DIPs: at the pointer, and clear of what it is about. (None: an
/// icon with its file's details, under the pointer as Explorer's.)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub at: Pt,
    pub of: Option<Rect>,
}

impl Spot {
    /// Where a tooltip this large is: its middle over the pointer, above what it is about (below where there is
    /// no room), all of it in `work`.
    fn place(self, (w, h): (f32, f32), work: Rect) -> Rect {
        let (x, y) = match self.of {
            Some(of) => {
                // (By the pointer over something tall: its top can be far away.)
                let (top, bottom) = if of.h > 60.0 { (self.at.y - GAP, self.at.y + 24.0) } else { (of.y, of.bottom()) };
                let above = top - GAP - h;
                (self.at.x - w / 2.0, if above >= work.y + 4.0 { above } else { bottom + GAP })
            }
            None => {
                let under = self.at.y + 22.0;
                (self.at.x + 2.0, if under + h > work.bottom() - 4.0 { self.at.y - h - 6.0 } else { under })
            }
        };
        Rect::new(x.min(work.right() - 4.0 - w).max(work.x + 4.0).round(), y.max(work.y).round(), w, h)
    }
}

/// The window, kept once made: hidden while there is no tooltip.
pub struct TipWin {
    win: PaneWin,
    /// (What it was made for.)
    made: (bool, bool),
    at: RECT,
    shown: bool,
}

impl App {
    /// The tooltip there is now: its texts, its place, how much of it shows.
    fn tip_now(&self) -> Option<(&str, &str, Spot, f32)> {
        let shown = |t0: Instant| (t0.elapsed().as_secs_f32() / TIP_FADE_S).min(1.0);
        if let Some((text, at, t0)) = &self.btn_tip {
            return Some((text, "", *at, shown(*t0)));
        }
        if let Some((_, name, text, at, t0)) = &self.tip {
            return Some((name, text, *at, shown(*t0)));
        }
        // (The last one, on its way out.)
        let (name, text, at, a, t0) = self.tip_out.as_ref()?;
        let left = a * (1.0 - t0.elapsed().as_secs_f32() / TIP_OUT_S);
        (left > 0.0).then_some((name, text, *at, left))
    }

    /// One fades in or out.
    pub(crate) fn tip_moving(&self) -> bool {
        let busy = |t0: Instant, s: f32| t0.elapsed().as_secs_f32() < s;
        match (&self.btn_tip, &self.tip) {
            (Some(t), _) => busy(t.2, TIP_FADE_S),
            (_, Some(t)) => busy(t.4, TIP_FADE_S),
            _ => self.tip_out.as_ref().is_some_and(|t| busy(t.4, TIP_OUT_S)),
        }
    }

    pub(crate) fn tip_hwnd(&self) -> HWND {
        self.tip_win.as_ref().map_or(self.hwnd, |t| t.win.hwnd)
    }

    /// One came or goes: frames until it is there.
    pub(crate) fn tip_changed(&mut self) {
        self.panes_glide();
        self.tip_draw();
    }

    pub(crate) fn tip_draw(&mut self) {
        let mut kept = self.tip_win.take();
        let res = self.tip_drawn(&mut kept);
        if let Err(e) = res {
            log::warn!("tooltip: {e}");
            kept = None;
        }
        self.tip_win = kept;
    }

    fn tip_drawn(&self, kept: &mut Option<TipWin>) -> r::R<()> {
        let Some((name, text, spot, a)) = self.tip_now() else {
            if let Some(t) = kept.as_mut().filter(|t| t.shown) {
                t.shown = false;
                unsafe {
                    let _ = ShowWindow(t.win.hwnd, SW_HIDE);
                }
            }
            return Ok(());
        };
        let n = self.gpu.label(&self.tip_tf, name, WIDEST, 16.0, 0, false)?;
        let body = (!text.is_empty()).then(|| self.gpu.label(&self.tip_tf, text, WIDEST, 16.0, 0, false)).transpose()?;
        let w = r::text_width(&n).max(body.as_ref().map(r::text_width).unwrap_or(0.0)).ceil() + 2.0 * PAD.0;
        let h = (r::text_height(&n) + body.as_ref().map(|b| r::text_height(b) + 3.0).unwrap_or(0.0)).ceil() + 2.0 * PAD.1;
        let (light, s) = (self.light, self.scale);
        let card = spot.place((w, h), self.work);
        let (left, top) = self.to_screen(Pt { x: card.x - ROOM, y: card.y - ROOM });
        let px = |v: f32| ((v + 2.0 * ROOM) * s).ceil() as i32;
        let at = RECT { left, top, right: left + px(w), bottom: top + px(h) };
        if kept.as_ref().is_none_or(|t| t.made != (light, self.glass_plain)) {
            *kept = Some(TipWin { win: PaneWin::open(&self.gpu, Kind::Tip, "", at, light, self.glass_plain)?, made: (light, self.glass_plain), at, shown: false });
        }
        let Some(t) = kept.as_mut() else { return Ok(()) };
        if t.at != at || !t.shown {
            t.at = at;
            unsafe {
                SetWindowPos(t.win.hwnd, Some(HWND_TOPMOST), at.left, at.top, at.right - at.left, at.bottom - at.top, SWP_NOACTIVATE)?;
            }
        }
        let made = crate::undobar::made(light);
        let ink = self.material_color(made, Pt { x: card.x + card.w / 2.0, y: card.y + card.h / 2.0 });
        let card = Rect::new(ROOM, ROOM, w, h);
        let glass = t.win.glass();
        t.win.draw_card(&self.gpu, s, gfx::rf(card), RADIUS, a, |dc| {
            // (No shadow under the glass: it would darken it.)
            gfx::soft_shadow(dc, card, RADIUS, 5, 1.0)?;
            if glass {
                dc.material(gfx::rf(card), RADIUS, made)?;
            } else {
                r::fill_round(dc, gfx::rf(card), RADIUS, made.plain())?;
            }
            let look = win::flyout_look(dc, card, RADIUS, light, ink)?;
            r::draw_text(dc, &n, card.x + PAD.0, card.y + PAD.1 - 1.0, look.fg)?;
            match &body {
                Some(b) => r::draw_text(dc, b, card.x + PAD.0, card.y + PAD.1 + 2.0 + r::text_height(&n), look.fg2),
                None => Ok(()),
            }
        })?;
        if !t.shown {
            t.shown = true;
            unsafe {
                let _ = ShowWindow(t.win.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { x: 0.0, y: 0.0, w: 1000.0, h: 700.0 };

    #[test]
    fn a_tooltip_never_covers_the_button_it_names() {
        for (x, y) in [(500.0, 400.0), (4.0, 2.0), (970.0, 670.0), (500.0, 20.0)] {
            let of = Rect::new(x, y, 28.0, 28.0);
            let at = Pt { x: x + 20.0, y: y + 10.0 };
            let card = Spot { at, of: Some(of) }.place((90.0, 30.0), WORK);
            assert!(!card.intersects(&of), "{of:?}: {card:?}");
            assert!(card.x >= 4.0 && card.right() <= 996.0 && card.y >= 0.0 && card.bottom() <= 700.0, "{card:?}");
        }
        // Its middle is over the pointer, wherever on the button that is.
        let of = Rect::new(500.0, 400.0, 28.0, 28.0);
        let card = Spot { at: Pt { x: 520.0, y: 410.0 }, of: Some(of) }.place((90.0, 30.0), WORK);
        assert_eq!((card.x + card.w / 2.0, card.bottom()), (520.0, 400.0 - GAP));
    }

    #[test]
    fn over_something_tall_it_is_near_the_pointer() {
        let strip = Rect::new(0.0, 100.0, 60.0, 400.0);
        let card = Spot { at: Pt { x: 100.0, y: 400.0 }, of: Some(strip) }.place((90.0, 30.0), WORK);
        assert!(card.bottom() < 400.0 && card.bottom() > 370.0, "{card:?}");
    }

    /// On this PC's own screen, for a second, in its top left corner: only there is the Acrylic the real one.
    /// Its pictures: %TEMP%\\deskboxes-widgets\\tip-screen-*.raw (each as wide and high as the window, 32 bits).
    #[test]
    #[ignore = "shows a tooltip on the screen"]
    fn a_tooltip_on_the_screen_fades_as_one() {
        use windows::Win32::Graphics::Gdi::*;
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let gpu = r::Gpu::new().unwrap();
        let (w, h) = (110, 48);
        let at = RECT { left: 40, top: 40, right: 40 + w, bottom: 40 + h };
        let mut win = PaneWin::open(&gpu, Kind::Tip, "", at, false, false).unwrap();
        let dir = std::env::temp_dir().join("deskboxes-widgets");
        let grab = |name: &str| unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, bmp.into());
            BitBlt(dc, 0, 0, w, h, Some(screen), at.left, at.top, SRCCOPY).unwrap();
            let _ = GdiFlush();
            std::fs::write(dir.join(format!("tip-screen-{name}.raw")), std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize)).unwrap();
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
        };
        grab("none");
        let card = Rect::new(ROOM, ROOM, w as f32 - 2.0 * ROOM, h as f32 - 2.0 * ROOM);
        assert!(win.glass());
        for (i, a) in [0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 0.5, 0.0].into_iter().enumerate() {
            win.draw_card(&gpu, 1.0, gfx::rf(card), RADIUS, a, |dc| {
                gfx::soft_shadow(dc, card, RADIUS, 5, 1.0)?;
                dc.material(gfx::rf(card), RADIUS, crate::undobar::made(false))?;
                win::flyout_look(dc, card, RADIUS, false, r::rgba(0x2C, 0x2C, 0x2C, 1.0)).map(|_| ())
            })
            .unwrap();
            if i == 0 {
                unsafe {
                    let _ = ShowWindow(win.hwnd, SW_SHOWNOACTIVATE);
                }
            }
            // (The glass is put there as the thread's messages are handled.)
            let t0 = Instant::now();
            while t0.elapsed().as_millis() < 130 {
                unsafe {
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            grab(&format!("{i}-{}", (a * 100.0) as i32));
        }
    }
}
