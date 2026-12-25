//! Widgets dragged out of the widget gallery (round 35).
//!
//! The gallery is the shell host's window. A tile pressed and moved there sends
//! "dbx.gdrag:<kind>", and the core follows the pointer from then on: it is over the gallery or
//! another window, so no mouse messages reach the desktop. Where it would land is drawn on the
//! desktop; letting go there adds the widget (on the sidebar if it is over it), Esc or letting go
//! anywhere else drops nothing.

use crate::app::{accent, App};
use crate::widgets::{dims, KINDS};
use crate::moving::Moved;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, Dc};
use std::time::Instant;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetClassNameW, GetCursorPos, GetSystemMetrics, KillTimer, SetTimer, WindowFromPoint, GA_ROOT, SM_SWAPBUTTON};

pub const T_GALLERY: usize = 70;

/// A tile being carried: its kind, and where its widget would go (None: not over the desktop).
pub struct GalleryDrag {
    pub kind: String,
    pub at: Option<Rect>,
    pub side: bool,
    pub started: Instant,
}

impl App {
    pub fn gallery_drag_start(&mut self, kind: &str) {
        if !KINDS.contains(&kind) {
            return;
        }
        log::info!("gallery: {kind} carried out");
        self.gallery_drag = Some(GalleryDrag { kind: kind.to_string(), at: None, side: false, started: Instant::now() });
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_GALLERY, 16, None);
        }
    }

    /// The pointer as it is now (every 16 ms while a tile is carried).
    pub fn gallery_timer(&mut self) {
        let Some(kind) = self.gallery_drag.as_ref().map(|d| d.kind.clone()) else {
            unsafe {
                let _ = KillTimer(Some(self.msg_hwnd), T_GALLERY);
            }
            return;
        };
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        // (GetAsyncKeyState reads the physical buttons: the left one is the right one when swapped.)
        let button = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 { VK_RBUTTON } else { VK_LBUTTON };
        let down = unsafe { GetAsyncKeyState(button.0 as i32) } as u16 & 0x8000 != 0;
        let esc = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16 & 0x8000 != 0;
        // Over another screen: that one is used from now on (its window, size and sidebar), its
        // outline gone from the one left.
        if let Some(k) = self.screen_at(pt.x, pt.y).filter(|k| *k != self.cur) {
            if let Some(d) = self.gallery_drag.as_mut() {
                if d.at.take().is_some() {
                    self.invalidate_local();
                }
            }
            self.use_screen(k);
        }
        let p = self.screen_to_dip(pt.x, pt.y);
        let on_desk = self.desktop_at(pt) && Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1).contains(p);
        let side = on_desk && self.side_covers(p);
        let (w, h) = dims(&Widget { kind: kind.clone(), ..Default::default() });
        let at = on_desk.then(|| {
            let room = self.room();
            let x = (p.x - w / 2.0).clamp(room.x, (room.right() - w).max(room.x));
            let y = (p.y - 18.0).clamp(room.y, (room.bottom() - h).max(room.y));
            let raw = Rect::new(x, y, w, h);
            // (Lined up as a widget on the desktop is.)
            if side { self.move_freely(Moved::Tile, raw) } else { self.move_to(Moved::Tile, raw) }
        });
        if at.is_none() {
            self.moving.settle();
        }
        let timed_out = self.gallery_drag.as_ref().is_some_and(|d| d.started.elapsed().as_secs() > 120);
        if let Some(d) = self.gallery_drag.as_mut() {
            if d.at != at || d.side != side {
                d.at = at;
                d.side = side;
                self.invalidate_local();
            }
        }
        if down && !esc && !timed_out {
            // (The timer is killed before each tick: armed again while the tile is carried.)
            if unsafe { SetTimer(Some(self.msg_hwnd), T_GALLERY, 16, None) } == 0 {
                self.gallery_drag = None;
                self.invalidate_local();
            }
            return;
        }
        let d = self.gallery_drag.take();
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_GALLERY);
        }
        self.invalidate_local();
        let Some(d) = d else { return };
        match d.at {
            Some(_) if esc || timed_out => log::info!("gallery: carrying {kind} given up"),
            Some(_) if d.side => self.side_command(&format!("dbx.side.add.{kind}")),
            Some(r) => self.drop_widget(&kind, r),
            None => log::info!("gallery: {kind} let go off the desktop"),
        }
    }

    /// The desktop (our window, or Explorer's desktop under it) is what the pointer is over.
    fn desktop_at(&self, pt: POINT) -> bool {
        unsafe {
            let w = WindowFromPoint(pt);
            if w.is_invalid() {
                return false;
            }
            let root = GetAncestor(w, GA_ROOT);
            if root == self.hwnd {
                return true;
            }
            let mut buf = [0u16; 64];
            let n = GetClassNameW(root, &mut buf) as usize;
            let class = String::from_utf16_lossy(&buf[..n]);
            class == "Progman" || class == "WorkerW"
        }
    }

    /// The carried widget over the page (not over the sidebar), where its outline is drawn.
    pub fn gallery_tile(&self) -> Option<Rect> {
        let o = self.moving.offset(Moved::Tile);
        self.gallery_drag.as_ref().filter(|d| !d.side).and_then(|d| d.at).map(|r| r.offset(o.x, o.y))
    }

    /// Where the carried widget would land: its outline, filled lightly with the accent.
    pub fn paint_gallery_drop(&self, dc: &Dc) -> r::R<()> {
        let Some(at) = self.gallery_drag.as_ref().and_then(|d| d.at) else { return Ok(()) };
        let o = self.moving.offset(Moved::Tile);
        let at = at.offset(o.x, o.y);
        let (ar, ag, ab) = accent();
        let rf = r::rect(at.x, at.y, at.w, at.h);
        r::fill_round(dc, rf, 12.0, r::rgba(ar, ag, ab, 0.18))?;
        r::stroke_round(dc, rf, 12.0, r::rgba(ar, ag, ab, 0.9), 2.0)
    }
}
