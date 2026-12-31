//! Several screens (monitors): a surface window of its own on each, each with its own pages
//! (the model side is `deskboxes_core::screens`).
//!
//! The `App` keeps the screen in use in its own fields (`hwnd`, `surf`, `grid`, the wallpaper,
//! ...), as it did with one screen, and the others' in `screens`; using another screen swaps
//! them (`use_screen`) and switches the layout to the page that screen shows. So everything that
//! works on "the surface" works on whichever screen the pointer is on, unchanged. Each frame
//! draws every screen in turn.
//!
//! The screens are found at the start and again when Windows reports a display change (a
//! monitor plugged in or out, another resolution or scale): `rebuild_screens`.

use crate::app::{create_surface_window, App, Drag};
use deskboxes_core::screens as scr;
use deskboxes_core::*;
use deskboxes_i18n::{t, S};
use deskboxes_render::{Bitmap, Surface};
use std::collections::HashMap;
use std::time::Instant;
use windows::core::BOOL;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// A monitor as Windows has it now.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// Stable id: the monitor's device path (the same monitor on the same port).
    pub id: String,
    /// Its own name ("DELL U2720Q"), "" if none.
    pub name: String,
    /// Its number in Windows' display settings ("\\.\DISPLAY2" = 2).
    pub n: u32,
    pub rect: RECT,
    pub work: RECT,
    pub dpi: u32,
}

/// The monitors, the main one first, then in Windows' order.
pub fn monitors() -> Vec<Monitor> {
    let names = display_names();
    let mut hs: Vec<HMONITOR> = vec![];
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<HMONITOR>)).push(h) };
        TRUE
    }
    let mut v: Vec<(bool, Monitor)> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut hs as *mut _ as isize));
        for h in hs {
            let mut mi = MONITORINFOEXW::default();
            mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if !GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
                continue;
            }
            let dev = wide(&mi.szDevice);
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let n = dev.trim_start_matches(r"\\.\DISPLAY").parse().unwrap_or(0);
            let (id, name) = names.get(&dev.to_ascii_lowercase()).cloned().unwrap_or_else(|| (dev.to_ascii_lowercase(), String::new()));
            let primary = mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
            v.push((primary, Monitor { id, name, n, rect: mi.monitorInfo.rcMonitor, work: mi.monitorInfo.rcWork, dpi: dx.max(96) }));
        }
    }
    v.sort_by_key(|(p, m)| (!*p, m.n));
    // Two monitors showing the same thing (duplicated) are one screen.
    let mut out: Vec<Monitor> = vec![];
    for (_, m) in v {
        if !out.iter().any(|o| o.id == m.id || o.rect == m.rect) {
            out.push(m);
        }
    }
    out
}

/// Fixture screens (`--screens 1200x800,900x700`): test windows side by side, standing in for
/// monitors, at the main monitor's scale.
pub fn fixture_monitors(spec: &str, main: &Monitor) -> Vec<Monitor> {
    let mut x = main.rect.left + 40;
    let y = main.rect.top + 40;
    let mut v = vec![];
    for (i, s) in spec.split(',').map(str::trim).filter(|s| !s.is_empty()).enumerate() {
        let (w, h) = s.split_once('x').and_then(|(w, h)| Some((w.trim().parse::<i32>().ok()?, h.trim().parse::<i32>().ok()?))).unwrap_or((1200, 800));
        let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };
        v.push(Monitor { id: format!("fixture-{}", i + 1), name: String::new(), n: i as u32 + 1, rect, work: rect, dpi: main.dpi });
        x += w + 16;
    }
    v
}

fn wide(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

/// Each active display's GDI name (lowercase "\\.\display2") -> (device path, own name), from
/// Windows' display configuration.
fn display_names() -> HashMap<String, (String, String)> {
    use windows::Win32::Devices::Display::*;
    let mut out = HashMap::new();
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return out;
        }
        for p in &paths[..np as usize] {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId;
            src.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                continue;
            }
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId;
            tgt.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 {
                continue;
            }
            let gdi = wide(&src.viewGdiDeviceName).to_ascii_lowercase();
            let path = wide(&tgt.monitorDevicePath).to_ascii_lowercase();
            let name = wide(&tgt.monitorFriendlyDeviceName);
            if !path.is_empty() {
                out.entry(gdi).or_insert((path, name));
            }
        }
    }
    out
}

/// What the screens are now, for noticing a change (ids, places, scales, work areas).
pub fn signature(ms: &[Monitor]) -> String {
    ms.iter().map(|m| format!("{}@{},{},{},{}/{},{},{},{}:{}", m.id, m.rect.left, m.rect.top, m.rect.right, m.rect.bottom, m.work.left, m.work.top, m.work.right, m.work.bottom, m.dpi)).collect::<Vec<_>>().join(";")
}

/// Monitor `m`'s work area in DIPs from its top-left corner.
fn work_dip(m: &Monitor, scale: f32) -> Rect {
    Rect::new((m.work.left - m.rect.left) as f32 / scale, (m.work.top - m.rect.top) as f32 / scale, (m.work.right - m.work.left) as f32 / scale, (m.work.bottom - m.work.top) as f32 / scale)
}

/// What one screen has of its own, while another screen is in use (see the module doc). The
/// screen in use has its values in the `App`'s own fields; its slot here holds leftovers.
pub struct ScreenRt {
    pub mon: Monitor,
    pub hwnd: HWND,
    pub surf: Option<Surface>,
    pub scale: f32,
    pub mon_rect: RECT,
    pub origin_px: POINT,
    pub size_dip: (f32, f32),
    pub work: Rect,
    pub grid: Grid,
    pub cell_px: (u32, u32),
    pub wall: Option<Bitmap>,
    pub backdrops: HashMap<crate::app::Behind, Bitmap>,
    pub backdrop_down: u32,
    pub liquid: crate::liquid::Liquid,
    pub wall_kept: u32,
    pub wall_src: crate::app::WallSrc,
    pub front: Option<crate::front::Front>,
    pub wall_sig: String,
    pub wall_used: (String, i32, u32),
    pub wall_grid: std::cell::RefCell<Option<crate::app::WallGrid>>,
    pub wall_unread: bool,
    pub wall_live: bool,
    pub label_bmps: crate::draw::ShadowCache,
    pub items_drawn: std::cell::RefCell<crate::draw::ItemsDrawn>,
    pub frame_ok: bool,
    pub moved: crate::app::Motion,
    // Stepping rolls on one screen removes stale boxes from its map.
    open_t: HashMap<u32, crate::pace::Spring>,
    anim_last: Option<Instant>,
    anim_roll: bool,
    pub page_anim: Option<crate::pages::Slide>,
    pub page_other: Option<u32>,
    pub page_pill: Option<crate::pages::Pill>,
    pub page_shown: Option<u32>,
    pub page_gesture: Option<crate::pages::Gesture>,
    pub page_edge: Option<(f32, Instant)>,
}

impl ScreenRt {
    pub fn empty(mon: Monitor) -> Self {
        ScreenRt {
            mon,
            hwnd: HWND::default(),
            surf: None,
            scale: 1.0,
            mon_rect: RECT::default(),
            origin_px: POINT::default(),
            size_dip: (1.0, 1.0),
            work: Rect::default(),
            grid: Grid::new(Rect::new(0.0, 0.0, 1.0, 1.0), 1.0, 1.0),
            cell_px: (1, 1),
            wall: None,
            backdrops: HashMap::new(),
            backdrop_down: 1,
            liquid: Default::default(),
            wall_kept: 1,
            wall_src: None,
            front: None,
            wall_sig: String::new(),
            wall_used: Default::default(),
            wall_grid: std::cell::RefCell::new(None),
            wall_unread: false,
            wall_live: false,
            label_bmps: Default::default(),
            items_drawn: Default::default(),
            frame_ok: false,
            moved: Default::default(),
            open_t: Default::default(),
            anim_last: None,
            anim_roll: false,
            page_anim: None,
            page_other: None,
            page_pill: None,
            page_shown: None,
            page_gesture: None,
            page_edge: None,
        }
    }
}

impl App {
    /// The active slot lives on App; all the other surfaces/frames live in their own slots.
    pub fn all_frames_ready(&self) -> bool {
        !self.screens_sig.is_empty() && self.current_frames_ready()
    }
    fn current_frames_ready(&self) -> bool {
        presented(self.expected_screens, self.surf.is_some() && self.frame_ok, self.screens.iter().enumerate()
            .filter(|(k, _)| *k != self.cur).map(|(_, s)| s.surf.is_some() && s.frame_ok))
    }

    /// More than one screen.
    pub fn multi_screen(&self) -> bool {
        self.screens.len() > 1
    }

    /// Swap the `App`'s screen fields with slot `i`.
    fn swap_rt(&mut self, i: usize) {
        let s = &mut self.screens[i];
        std::mem::swap(&mut self.hwnd, &mut s.hwnd);
        std::mem::swap(&mut self.surf, &mut s.surf);
        std::mem::swap(&mut self.scale, &mut s.scale);
        std::mem::swap(&mut self.mon, &mut s.mon_rect);
        std::mem::swap(&mut self.origin_px, &mut s.origin_px);
        std::mem::swap(&mut self.size_dip, &mut s.size_dip);
        std::mem::swap(&mut self.work, &mut s.work);
        std::mem::swap(&mut self.grid, &mut s.grid);
        std::mem::swap(&mut self.cell_px, &mut s.cell_px);
        std::mem::swap(&mut self.wall, &mut s.wall);
        std::mem::swap(&mut self.backdrops, &mut s.backdrops);
        std::mem::swap(&mut self.backdrop_down, &mut s.backdrop_down);
        std::mem::swap(&mut self.liquid, &mut s.liquid);
        std::mem::swap(&mut self.wall_kept, &mut s.wall_kept);
        std::mem::swap(&mut self.wall_src, &mut s.wall_src);
        std::mem::swap(&mut self.front, &mut s.front);
        std::mem::swap(&mut self.wall_sig, &mut s.wall_sig);
        std::mem::swap(&mut self.wall_used, &mut s.wall_used);
        std::mem::swap(self.wall_grid.get_mut(), s.wall_grid.get_mut());
        std::mem::swap(&mut self.wall_unread, &mut s.wall_unread);
        std::mem::swap(&mut self.wall_live, &mut s.wall_live);
        std::mem::swap(&mut self.label_bmps, &mut s.label_bmps);
        std::mem::swap(self.items_drawn.get_mut(), s.items_drawn.get_mut());
        std::mem::swap(&mut self.frame_ok, &mut s.frame_ok);
        std::mem::swap(&mut self.moved, &mut s.moved);
        std::mem::swap(&mut self.open_t, &mut s.open_t);
        std::mem::swap(&mut self.anim_last, &mut s.anim_last);
        std::mem::swap(&mut self.anim_roll, &mut s.anim_roll);
        std::mem::swap(&mut self.pages.anim, &mut s.page_anim);
        std::mem::swap(&mut self.pages.other, &mut s.page_other);
        std::mem::swap(&mut self.pages.pill, &mut s.page_pill);
        std::mem::swap(&mut self.pages.shown, &mut s.page_shown);
        std::mem::swap(&mut self.pages.gesture, &mut s.page_gesture);
        std::mem::swap(&mut self.pages.edge, &mut s.page_edge);
        *self.pages.title_layout.borrow_mut() = None;
    }

    /// Make screen `k` the one in use (its fields the `App`'s, its page the layout's own).
    /// Nothing else changes: see `enter_screen` for the pointer moving there.
    pub fn use_screen(&mut self, k: usize) {
        if k == self.cur || k >= self.screens.len() {
            return;
        }
        let cur = self.cur;
        self.swap_rt(cur);
        self.swap_rt(k);
        self.cur = k;
        if !scr::activate(&mut self.layout, &self.screens[k].mon.id) {
            log::warn!("screen {}: no page to show", self.screens[k].mon.id);
        }
        self.sync_roll();
    }

    /// The pointer (or a drag) moved onto screen `k`: use it. What was going on on the other one
    /// (hover, tooltips, a rename) ends; icons being dragged keep where they were (for the
    /// group's shape where they are dropped).
    pub fn enter_screen(&mut self, k: usize) {
        if k == self.cur || k >= self.screens.len() {
            return;
        }
        let keys = match &self.drag {
            Drag::Items { keys, .. } => Some(keys.clone()),
            _ => self.own_drag.as_ref().map(|(k, _)| k.clone()),
        };
        if let Some(keys) = keys {
            for (k, r, _) in self.visible_cells() {
                if keys.contains(&k) {
                    self.pages.carried.entry(k).or_insert(r);
                }
            }
        }
        self.end_rename(true);
        // (While its widget is still in the layout in use.)
        self.widget_edit_close(true);
        self.hide_tip();
        // (Boxes above windows are those of one screen.)
        if self.is_above() {
            self.set_above(false);
        }
        self.hover = None;
        self.set_hover_hdr(None);
        self.pending_tab = None;
        self.revealed.clear();
        self.room = None;
        self.box_want = None;
        self.box_room = None;
        self.preview_loose = None;
        // A held edge ("hold here for the next page") stays with the screen it is on, and only the
        // screen in use runs its timer: let go of it, or that screen animated for good (2026-11-24).
        self.pages.edge = None;
        self.use_screen(k);
        self.invalidate();
    }

    /// A box being moved went onto another screen: it goes there with the pointer, onto the page
    /// that screen shows (as when carried to another page: one undo puts it back, Esc too).
    pub fn carry_box_across(&mut self) {
        let Drag::MoveBox { id, .. } = self.drag else { return };
        let Some(k) = self.screen_under_cursor().filter(|k| *k != self.cur) else { return };
        let mut c = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut c);
        }
        let here = self.to_dip(c.x - self.origin_px.x, c.y - self.origin_px.y);
        let Some(r) = self.box_by_id(id).map(|b| b.rect) else { return };
        // Where the pointer holds it, as a share of its size (it may have to get smaller there).
        let (fx, fy) = (((here.x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0), ((here.y - r.y) / r.h.max(1.0)).clamp(0.0, 1.0));
        self.page_keep_before();
        let Some(mut b) = pages::take_box(&mut self.layout, id) else { return };
        self.enter_screen(k);
        let there = self.to_dip(c.x - self.origin_px.x, c.y - self.origin_px.y);
        let (w, h) = (b.rect.w.min(self.work.w), b.rect.h.min(self.work.h));
        b.rect = Rect::new(there.x - fx * w, there.y - fy * h, w, h);
        let rect = b.rect;
        self.layout.boxes.push(b);
        self.drag = Drag::MoveBox { id, start: there, orig: rect, cur: there };
        // (That screen's lines, not this one's.)
        self.move_start(crate::moving::Moved::Box(id));
        // The pointer's messages come to this screen's window from now on.
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.hwnd);
        }
        log::info!("box {id} carried to screen {}", self.screens[k].mon.id);
        self.update_preview();
        self.layout_changed();
    }

    /// The screen whose surface window is `h`.
    pub fn screen_of_hwnd(&self, h: HWND) -> Option<usize> {
        if h == self.hwnd {
            return Some(self.cur);
        }
        self.screens.iter().position(|s| s.hwnd == h).filter(|i| *i != self.cur)
    }

    /// The screen a point (screen px) is on.
    pub fn screen_at(&self, x: i32, y: i32) -> Option<usize> {
        let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        (0..self.screens.len()).find(|&i| {
            let (o, sz, sc) = if i == self.cur { (self.origin_px, self.size_dip, self.scale) } else { (self.screens[i].origin_px, self.screens[i].size_dip, self.screens[i].scale) };
            inside(&RECT { left: o.x, top: o.y, right: o.x + (sz.0 * sc).round() as i32, bottom: o.y + (sz.1 * sc).round() as i32 })
        })
    }

    /// The screen the pointer is on.
    pub fn screen_under_cursor(&self) -> Option<usize> {
        let mut c = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut c);
        }
        self.screen_at(c.x, c.y)
    }

    /// Run `f` on every screen in turn (each in use meanwhile); the screen in use stays.
    pub fn for_each_screen(&mut self, mut f: impl FnMut(&mut App)) {
        let cur = self.cur;
        for k in 0..self.screens.len() {
            self.use_screen(k);
            f(self);
        }
        self.use_screen(cur);
    }

    /// Every other screen's frame (the one in use is drawn last, with what the pointer is doing):
    /// all of it, or (`full` false) what moved on it by itself. True while something on one of
    /// them is animating.
    pub fn draw_other_screens(&mut self, full: bool, damage: &std::collections::BTreeSet<u32>) -> bool {
        if !self.multi_screen() {
            return false;
        }
        let (mut anim, mut other, mut on) = (false, false, vec![]);
        let cur = self.cur;
        // (Only the screen in use shows what is being moved or previewed there.)
        let preview = self.preview_loose.take();
        for k in (0..self.screens.len()).filter(|k| *k != cur) {
            self.use_screen(k);
            // (Only the screen in use holds an edge: its timer would never run here.)
            self.pages.edge = None;
            self.paint_inactive = true;
            if self.draw_screen_only(full, damage) {
                anim = true;
                on.push(crate::anim::monitor_of(self.hwnd));
            }
            other |= self.moved.other || self.moved.marks;
            self.paint_inactive = false;
            // (A frame that could not be drawn is drawn again next time.)
            if !self.frame_ok {
                self.others_dirty = true;
            }
        }
        self.use_screen(cur);
        self.preview_loose = preview;
        self.others_other = other;
        self.others_on = on;
        anim
    }

    /// What the screens show may be gone (the display was off, the PC slept): the next frame draws
    /// all of every screen.
    pub fn draw_all_again(&mut self) {
        for s in self.surf.iter().chain(self.screens.iter().filter_map(|s| s.surf.as_ref())) {
            s.forget();
        }
        self.others_dirty = true;
        self.invalidate();
    }

    /// The layout's page shown moved to another screen's page (a search result, an undo): use
    /// that screen, each screen keeping its page.
    pub fn screen_sync(&mut self) {
        if !self.multi_screen() {
            return;
        }
        let now = scr::current(&self.layout).to_string();
        let cur_id = self.screens[self.cur].mon.id.clone();
        if now == cur_id {
            return;
        }
        let Some(k) = self.screens.iter().position(|s| s.mon.id == now) else {
            // (A page of no screen here: back to this screen's own.)
            scr::activate(&mut self.layout, &cur_id);
            return;
        };
        // What the screen in use showed until now stays shown there.
        let was_page = self.pages.shown.unwrap_or(self.layout.page);
        scr::note_switch(&mut self.layout, &cur_id, was_page);
        // Swap the screens' own fields without switching pages again.
        let cur = self.cur;
        self.swap_rt(cur);
        self.swap_rt(k);
        self.cur = k;
    }

    /// The name a screen goes by: its own name, or "Screen N".
    pub fn screen_title(&self, id: &str) -> String {
        let info = self.screens.iter().map(|s| &s.mon).find(|m| m.id == id).map(|m| (m.name.clone(), m.n)).or_else(|| self.layout.screens.get(id).map(|s| (s.name.clone(), s.n)));
        match info {
            Some((name, _)) if !name.is_empty() => name,
            Some((_, n)) if n > 0 => t(self.lang, S::ScreenN).replace("{n}", &n.to_string()),
            _ => t(self.lang, S::ScreenN).replace("{n}", "2"),
        }
    }

    /// The model's view of the screens there now.
    fn present(&self) -> Vec<scr::Present> {
        (0..self.screens.len())
            .map(|i| {
                let s = &self.screens[i];
                let (size, work, grid, scale) = if i == self.cur { (self.size_dip, self.work, self.grid, self.scale) } else { (s.size_dip, s.work, s.grid, s.scale) };
                let _ = scale;
                scr::Present {
                    id: s.mon.id.clone(),
                    info: ScreenInfo { w: size.0, h: size.1, work, cols: grid.cols, rows: grid.rows, name: s.mon.name.clone(), n: s.mon.n },
                    grid,
                }
            })
            .collect()
    }

    /// Fit the layout to the screens there now; pages of an unplugged screen moved onto the main
    /// screen are explained in a dialog.
    pub fn arrange_screens(&mut self) {
        let present = self.present();
        let main = self.screens.first().map(|s| s.mon.id.clone()).unwrap_or_default();
        // The model works from the main screen's page.
        if self.multi_screen() || !scr::current(&self.layout).is_empty() {
            self.use_screen(0);
            scr::activate(&mut self.layout, &main);
        }
        let before = self.layout.clone();
        let out = scr::arrange(&mut self.layout, &present);
        // (A layout from before titles got higher.)
        self.layout.make_room_for_titles(&self.grid, self.work);
        if self.layout != before {
            log::info!("screens: {} there; pages gone to the main screen {:?}, back {:?}", present.len(), out.gone, out.back);
            self.pages.shown = Some(self.layout.page);
            self.save_soon();
        }
        for (screen, pages) in &out.gone {
            self.screen_gone_dialog(screen, pages);
        }
    }

    /// A screen was unplugged and its pages are on the main screen now: say so, once per time.
    fn screen_gone_dialog(&mut self, screen: &str, pages: &[u32]) {
        if !self.settings.pages.screen_notice {
            return;
        }
        let name = self.screen_title(screen);
        let first = pages.first().map(|p| self.page_title(*p)).unwrap_or_default();
        self.screen_notice(&name, &first, pages.len(), pages.first().copied());
    }

    /// Make the runtime part of a screen for monitor `m` (its window, surface, grid, wallpaper).
    pub fn make_screen(&mut self, m: Monitor) -> Option<ScreenRt> {
        let mut s = ScreenRt::empty(m.clone());
        let test_rect = (!self.desktop_mode).then_some(m.rect);
        let (hwnd, origin) = match unsafe { create_surface_window(self.desktop_mode, m.rect, test_rect) } {
            Ok(x) => x,
            Err(e) => {
                log::warn!("screen {}: no window: {e}", m.id);
                return None;
            }
        };
        let scale = m.dpi as f32 / 96.0;
        let mut cr = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut cr);
        }
        let (wpx, hpx) = ((cr.right - cr.left).max(1) as u32, (cr.bottom - cr.top).max(1) as u32);
        s.surf = Surface::new(&self.gpu, hwnd, wpx, hpx, self.over_wallpaper).map_err(|e| log::warn!("screen {}: surface: {e}", m.id)).ok();
        if s.surf.is_none() {
            unsafe { let _ = DestroyWindow(hwnd); }
            return None;
        }
        s.hwnd = hwnd;
        s.origin_px = origin;
        s.scale = scale;
        // A fixture window crops the wallpaper like the main test window: from the real primary monitor.
        s.mon_rect = if self.desktop_mode { m.rect } else { unsafe { crate::app::primary_monitor().0 } };
        s.size_dip = (wpx as f32 / scale, hpx as f32 / scale);
        s.work = if self.desktop_mode {
            work_dip(&m, scale)
        } else {
            Rect::new(0.0, 0.0, s.size_dip.0, s.size_dip.1)
        };
        // The same icon spacing (in DIPs) as on the main screen.
        let (cw, ch) = (self.grid.cell_w, self.grid.cell_h);
        s.grid = Grid::new(s.work, cw, ch);
        s.cell_px = ((cw * scale).round() as u32, (ch * scale).round() as u32);
        s.backdrop_down = self.backdrop_down;
        s.wall_live = self.live_at(&m.rect);
        unsafe {
            let _ = windows::Win32::System::Ole::RegisterDragDrop(hwnd, &crate::droptarget::DropTarget::create(hwnd));
        }
        log::info!("screen {} '{}' #{}: {}x{} px at ({}, {}), scale {scale}", m.id, m.name, m.n, wpx, hpx, origin.x, origin.y);
        Some(s)
    }

    /// The other screens, made after the main one is on screen (start).
    pub fn add_other_screens(&mut self, ms: Vec<Monitor>) {
        for m in ms.into_iter().skip(1) {
            if let Some(s) = self.make_screen(m) {
                self.screens.push(s);
            }
        }
        if self.surf.is_none() || !complete_set(self.expected_screens, self.screens.len()) {
            self.screens_sig.clear(); // a missing worker window is not a disconnected monitor
            self.screens_again();
            return;
        }
        if !self.multi_screen() && scr::current(&self.layout).is_empty() && self.layout.screens.len() <= 1 {
            // One screen, as before: only noted.
            self.arrange_screens();
            return;
        }
        self.arrange_screens();
        let n = self.screens.len();
        for k in 1..n {
            self.use_screen(k);
            self.load_wallpaper();
        }
        self.use_screen(0);
        self.others_dirty = true;
        self.draw();
        for s in &self.screens[1..] {
            unsafe {
                let _ = ShowWindow(s.hwnd, if self.desktop_mode { SW_SHOWNA } else { SW_SHOW });
            }
        }
    }

    /// The monitors as found now (fixture screens in window mode).
    pub fn find_monitors(&self) -> Vec<Monitor> {
        let mut real = monitors();
        if self.args.one_screen {
            real.truncate(1);
        }
        if !self.desktop_mode {
            let main = real.first().cloned().unwrap_or(Monitor { id: "fixture".into(), name: String::new(), n: 1, rect: self.mon, work: self.mon, dpi: 96 });
            let spec = self.fixture_screens.clone();
            return fixture_monitors(&spec, &main);
        }
        if real.is_empty() {
            log::warn!("no monitors found; using the main one as before");
        }
        real
    }

    /// Windows reported a display change: once it has settled, the screens are found again and,
    /// if they are not the same (plugged in or out, another size or scale), made anew.
    pub fn on_display_change(&mut self) {
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_SCREENS, 1200, None);
        }
    }

    pub fn screens_due(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_SCREENS);
        }
        // (A live wallpaper's windows follow the monitors, too.)
        self.live_soon(1000);
        let ms = self.find_monitors();
        if ms.is_empty() {
            return;
        }
        self.expected_screens = ms.len();
        self.device_better();
        let sig = signature(&ms);
        if sig == self.screens_sig {
            return;
        }
        log::info!("display change: screens now {sig}");
        let same_screens = ms.len() == self.screens.len() && ms.iter().zip(&self.screens).all(|(m, s)| m.id == s.mon.id && m.rect == s.mon.rect && m.dpi == s.mon.dpi);
        let surfaces = self.surf.is_some() && self.screens.iter().enumerate().all(|(k, s)| k == self.cur || s.surf.is_some());
        if same_screens && surfaces {
            self.work_areas_changed(ms, sig, None);
            self.grid_metrics_soon(180);
        } else {
            self.rebuild_screens(ms);
        }
    }

    pub fn primary_cell_px(&self) -> (u32, u32) {
        if self.cur == 0 { self.cell_px } else { self.screens[0].cell_px }
    }

    /// Catch generic work-area notifications and also docks that change shell spacing later or
    /// send no notification. The slow fallback coalesces with other Windows timers, is stopped
    /// with the display off and never queues a second shell request behind the first.
    pub fn grid_metrics_soon(&self, ms: u32) {
        if self.desktop_mode && !self.grid_metrics_pending && !crate::seen::display_off() {
            unsafe { SetCoalescableTimer(Some(self.msg_hwnd), T_GRID_METRICS, ms, None, if ms >= 4000 { 600 } else { 40 }); }
        }
    }

    pub fn grid_metrics_due(&mut self) {
        if self.desktop_mode && !self.grid_metrics_pending && !crate::seen::display_off() {
            // The shell enumeration STA may be waiting on an unavailable folder. This bounded,
            // pointer-free Win32 read needs no COM and uses the existing Windows thread pool,
            // not a dedicated polling thread or a UI-thread wait on Explorer.
            use windows::Win32::System::Threading::{TrySubmitThreadpoolCallback, PTP_CALLBACK_INSTANCE};
            unsafe extern "system" fn read(_: PTP_CALLBACK_INSTANCE, _: *mut std::ffi::c_void) {
                crate::events::post(crate::events::Ev::GridMetrics(deskboxes_shell::view::icon_spacing()));
            }
            self.grid_metrics_pending = unsafe { TrySubmitThreadpoolCallback(Some(read), None, None) }.is_ok();
            if !self.grid_metrics_pending { self.grid_metrics_soon(5000); }
        }
    }

    pub fn grid_metrics_ready(&mut self, pitch: Option<(u32, u32)>) {
        self.grid_metrics_pending = false;
        if !crate::seen::display_off() {
            // A work-area change may precede the new pitch by a few hundred milliseconds.
            let changed = self.refresh_shell_grid(pitch);
            self.grid_metrics_soon(if changed { 650 } else { 5000 });
        }
    }

    /// Read rcWork for the existing screens, not a full GPU/topology/display-name rediscovery.
    /// If one vanished or changed geometry, the display-change handoff owns that transition;
    /// never persist a partially observed monitor set. Only actual changes touch the layout.
    pub fn refresh_shell_grid(&mut self, pitch: Option<(u32, u32)>) -> bool {
        if !self.desktop_mode || self.screens.is_empty() || self.screens.len() != self.expected_screens || self.screens_sig.is_empty() {
            return false;
        }
        let Some((ms, pitch)) = changed_shell_grid(self.screens.iter().map(|s| &s.mon), self.primary_cell_px(), pitch, current_work) else { return false };
        // A pitch-only sample can wait out an in-progress drag. Rescaling its hit grid or
        // cancelling it under the pointer is worse than retrying after the drop.
        let work_changed = ms.iter().zip(&self.screens).any(|(m, s)| m.work != s.mon.work);
        if !work_changed && !matches!(self.drag, Drag::None) { return false; }
        let sig = signature(&ms);
        self.work_areas_changed(ms, sig, pitch);
        true
    }

    /// Only shell geometry changed (the work area, Explorer cell pitch, or both). Keep existing
    /// surfaces and update all affected page grids before regular icon reconciliation.
    fn work_areas_changed(&mut self, ms: Vec<Monitor>, sig: String, pitch: Option<(u32, u32)>) {
        let previous_screen = self.cur;
        let pitch = pitch.map(|px| (px, ms[0].dpi.max(1)));
        if let Some((px, _)) = pitch {
            if self.primary_cell_px() != px {
                log::info!("grid cell from Explorer's view: {px:?} px (was {:?})", self.primary_cell_px());
                self.snapshot_dirty = true;
            }
        }
        // A pure pitch correction changes no surface or work bounds. Preserve any open note,
        // rename or foreground state instead of applying the work-area-change cancellation.
        if ms.iter().zip(&self.screens).any(|(m, s)| m.work != s.mon.work) {
            self.cancel_drag();
            self.end_rename(true);
            self.widget_edit_close(true);
            self.hide_tip();
            self.set_above(false);
        }
        for (k, m) in ms.into_iter().enumerate() {
            self.use_screen(k);
            if self.desktop_mode {
                self.work = work_dip(&m, self.scale);
                let old = (self.grid.cell_w, self.grid.cell_h);
                let cell = cell_dip(pitch, old);
                self.cell_px = ((cell.0 * self.scale).round() as u32, (cell.1 * self.scale).round() as u32);
                self.grid = Grid::new(self.work, cell.0, cell.1);
                self.sync_roll();
            }
            self.screens[k].mon = m;
        }
        self.use_screen(0);
        self.screens_sig = sig;
        self.arrange_screens();
        // (An always-visible sidebar at the edge that moved: what is under it now makes room.)
        self.for_each_screen(|a| {
            a.sync_roll();
            a.side_make_room();
        });
        self.use_screen(previous_screen);
        self.layout_changed();
        self.draw();
        log::info!("shell grid updated: work area {:?}, grid {}x{}", self.work, self.grid.cols, self.grid.rows);
    }

    /// A fixture screen's window was closed: as if that monitor were unplugged.
    pub fn fixture_screen_closed(&mut self, h: HWND) {
        let Some(i) = self.screen_of_hwnd(h).filter(|i| *i > 0) else { return };
        let mut parts: Vec<&str> = self.fixture_screens.split(',').collect();
        if i < parts.len() {
            parts.remove(i);
        }
        self.fixture_screens = parts.join(",");
        let ms = self.find_monitors();
        self.rebuild_screens(ms);
    }

    /// Make every screen anew for monitors `ms` (the main one first): the windows and surfaces,
    /// their grids and wallpapers; the layout fitted to them.
    /// Whether any could be made; one that could not is tried again (`T_SCREENS`, a few times).
    pub fn rebuild_screens(&mut self, ms: Vec<Monitor>) -> bool {
        if ms.is_empty() {
            return false;
        }
        self.cancel_drag();
        self.end_rename(true);
        self.widget_edit_close(true);
        self.hide_tip();
        self.set_above(false);
        // The main screen's page in use while the screens change.
        self.use_screen(0);
        let mut fresh: Vec<ScreenRt> = vec![];
        for m in ms.iter() {
            if let Some(s) = self.make_screen(m.clone()) {
                fresh.push(s);
            }
        }
        self.expected_screens = ms.len();
        if !complete_set(ms.len(), fresh.len()) {
            log::warn!("display change: made {} of {} screens; keeping the old windows", fresh.len(), ms.len());
            discard_windows(fresh);
            self.incomplete_handoff();
            return false;
        }
        // Keep the entire old set (including its presented buffers) alive until *every* new
        // screen commits. Don't rearrange or save pages against an incomplete monitor list.
        let prior_layout = self.layout.clone();
        self.swap_rt(0);
        let old = std::mem::replace(&mut self.screens, fresh);
        self.cur = 0;
        self.swap_rt(0);
        let n = self.screens.len();
        for k in (0..n).rev() {
            self.use_screen(k);
            self.load_wallpaper();
            self.labels_rescaled();
        }
        self.others_dirty = true;
        self.draw();
        if !self.current_frames_ready() {
            self.use_screen(0);
            self.swap_rt(0);
            let rejected = std::mem::replace(&mut self.screens, old);
            self.swap_rt(0);
            self.layout = prior_layout;
            self.others_dirty = true;
            discard_windows(rejected);
            self.incomplete_handoff();
            return false;
        }
        // The new set has a committed frame. Publish the layout for the verified topology.
        self.screens_tries = 0;
        self.screens_sig = signature(&ms);
        self.arrange_screens();
        self.layout_changed();
        self.draw();
        let ok = self.all_frames_ready();
        for k in 0..n {
            let h = if k == self.cur { self.hwnd } else { self.screens[k].hwnd };
            unsafe {
                let _ = ShowWindow(h, if self.desktop_mode { SW_SHOWNA } else { SW_SHOW });
            }
        }
        discard_windows(old);
        if self.desktop_mode && !self.args.no_hide {
            if ok && !self.hide_after_scan && (self.scanned_once || self.stats.snapshot_items > 0) {
                deskboxes_shell::hide::set_hidden(true);
            } else if !ok {
                deskboxes_shell::hide::restore();
            }
        }
        log::info!("screens made anew: {n}, all presented: {ok}");
        ok
    }

    fn incomplete_handoff(&mut self) {
        self.screens_sig.clear();
        if self.desktop_mode && !self.args.no_hide { deskboxes_shell::hide::restore(); }
        self.screens_again();
    }

    /// Look at the screens again in a few seconds, at most five times in a row. Whether it will.
    fn screens_again(&mut self) -> bool {
        self.screens_tries += 1;
        let again = self.screens_tries <= 5;
        if again {
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_SCREENS, 2000 * self.screens_tries, None);
            }
        } else {
            self.screens_tries = 0;
        }
        again
    }

    /// A screen's scale may differ from the last one's: labels drawn as pictures are made again.
    fn labels_rescaled(&mut self) {
        self.label_bmps.clear();
    }

    /// Every screen's label pictures made again (a new font, icon size ...).
    pub fn clear_label_bmps_all(&mut self) {
        self.label_bmps.clear();
        for s in &mut self.screens {
            s.label_bmps.clear();
        }
    }
}

/// The pitch belongs to Explorer's primary desktop view (physical pixels), not the active
/// surface. Every monitor uses the same DIP cell and its own scale to draw it.
fn cell_dip(pitch: Option<((u32, u32), u32)>, old: (f32, f32)) -> (f32, f32) {
    pitch.map_or(old, |((x, y), dpi)| (x as f32 * 96.0 / dpi as f32, y as f32 * 96.0 / dpi as f32))
}

/// Return a new complete geometry only on a real difference. A shell spacing read can fail
/// transiently: still respect a valid new work area, keeping the previous pitch until retry.
fn changed_shell_grid<'a>(
    screens: impl Iterator<Item = &'a Monitor> + Clone, old_pitch: (u32, u32), pitch: Option<(u32, u32)>,
    mut read: impl FnMut(&Monitor, bool) -> Option<(RECT, RECT)>,
) -> Option<(Vec<Monitor>, Option<(u32, u32)>)> {
    let pitch = pitch.filter(|(x, y)| (1..=4096).contains(x) && (1..=4096).contains(y));
    let mut changed = pitch.is_some_and(|p| p != old_pitch);
    let mut areas = vec![];
    for (i, m) in screens.clone().enumerate() {
        let (bounds, work) = read(m, i == 0)?;
        if bounds != m.rect || work.left >= work.right || work.top >= work.bottom
            || work.left < bounds.left || work.top < bounds.top || work.right > bounds.right || work.bottom > bounds.bottom {
            return None;
        }
        changed |= work != m.work;
        areas.push(work);
    }
    if !changed || areas.is_empty() { return None; }
    Some((screens.zip(areas).map(|(m, work)| Monitor { work, ..m.clone() }).collect(), pitch))
}

fn current_work(m: &Monitor, primary: bool) -> Option<(RECT, RECT)> {
    let center = POINT { x: m.rect.left + (m.rect.right - m.rect.left) / 2, y: m.rect.top + (m.rect.bottom - m.rect.top) / 2 };
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let h = MonitorFromPoint(center, MONITOR_DEFAULTTONULL);
        if h.is_invalid() || !GetMonitorInfoW(h, &mut mi).as_bool() || (mi.dwFlags & MONITORINFOF_PRIMARY != 0) != primary { return None; }
        let (mut dx, mut dy) = (0, 0);
        GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).ok()?;
        if dx.max(96) != m.dpi { return None; }
    }
    Some((mi.rcMonitor, mi.rcWork))
}

/// The cheap, display-on desktop-grid check; no new window, draw or full directory scan.
pub const T_GRID_METRICS: usize = 78;

/// The screens are looked at again (`screens_due`).
pub const T_SCREENS: usize = 61;

fn discard_windows(mut screens: Vec<ScreenRt>) {
    for s in &mut screens {
        s.surf = None;
        unsafe {
            if IsWindow(Some(s.hwnd)).as_bool() {
                let _ = windows::Win32::System::Ole::RevokeDragDrop(s.hwnd);
                crate::uia::forget(s.hwnd);
                let _ = DestroyWindow(s.hwnd);
            }
        }
    }
}

fn complete_set(expected: usize, made: usize) -> bool { expected != 0 && made == expected }
fn presented(expected: usize, active: bool, others: impl Iterator<Item=bool>) -> bool {
    if !active { return false; }
    let mut count = 1;
    for ready in others {
        if !ready { return false; }
        count += 1;
    }
    complete_set(expected, count)
}

#[cfg(test)]
mod audit_handoff {
    use super::*;
    #[test]
    fn audit_handoff_requires_every_expected_frame() {
        assert!(!presented(2, true, [false].into_iter()));
        assert!(!presented(2, true, [].into_iter()));
        assert!(presented(2, true, [true].into_iter()));
        assert!(presented(1, true, [].into_iter()));
        assert!(!presented(1, false, [].into_iter()));
    }
    #[test]
    fn audit_partial_rebuild_is_not_a_complete_replacement() {
        assert!(!complete_set(2, 1));
        assert!(complete_set(2, 2));
        assert!(!complete_set(0, 0));
    }
}

#[cfg(test)]
mod dock_geometry {
    use super::*;
    fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT { RECT { left: l, top: t, right: r, bottom: b } }
    fn mon(n: u32, r: RECT, w: RECT, dpi: u32) -> Monitor { Monitor { id: n.to_string(), name: String::new(), n, rect: r, work: w, dpi } }
    fn rows(m: &Monitor, pitch: Option<(u32, u32)>, old_dip: (f32, f32), primary_dpi: u32) -> i32 {
        let cell = cell_dip(pitch.map(|p| (p, primary_dpi)), old_dip);
        Grid::new(work_dip(m, m.dpi as f32 / 96.0), cell.0, cell.1).rows
    }

    #[test]
    fn exact_shell_trace_recovers_fourteenth_row_on_a_spacing_only_update() {
        let full = rect(0, 0, 2560, 1440);
        let work = rect(0, 0, 2560, 1392);
        let initial = [mon(1, full, full, 96)];
        let old = (75, 100);
        let dip = (75.0, 100.0);
        // Notification comes before Explorer's own list view settles, or while it is hung.
        let (transient, pitch) = changed_shell_grid(initial.iter(), old, None, |m, _| Some((m.rect, work))).unwrap();
        assert_eq!(rows(&transient[0], pitch, dip, 96), 13);
        assert!(changed_shell_grid(transient.iter(), old, Some(old), |m, _| Some((m.rect, work))).is_none());
        // No file scan, topology message or restart; the later metric read is itself a change.
        let (updated, pitch) = changed_shell_grid(transient.iter(), old, Some((75, 98)), |m, _| Some((m.rect, work))).unwrap();
        assert_eq!(rows(&updated[0], pitch, dip, 96), 14);
        assert!(changed_shell_grid(updated.iter(), (75, 98), Some((75, 98)), |m, _| Some((m.rect, work))).is_none());
        // Re-enable dock: both metrics may arrive together.
        let (back, pitch) = changed_shell_grid(updated.iter(), (75, 98), Some(old), |m, _| Some((m.rect, full))).unwrap();
        assert_eq!(rows(&back[0], pitch, dip, 96), 14);
    }

    #[test]
    fn partial_topology_invalid_work_and_invalid_pitch_do_not_clobber_last_good_state() {
        let a = rect(0, 0, 2560, 1440);
        let b = rect(-1920, -200, 0, 880);
        let screens = [mon(1, a, a, 144), mon(2, b, b, 96)];
        let changed = rect(0, 0, 2560, 1392);
        for bad in [None, Some((b, rect(-1920, -200, 0, -200))), Some((b, rect(-1930, -200, 0, 880))), Some((rect(-1900, -200, 0, 880), b))] {
            assert!(changed_shell_grid(screens.iter(), (120, 150), Some((120, 147)), |m, _| if m.n == 1 { Some((a, changed)) } else { bad }).is_none());
        }
        assert!(changed_shell_grid(screens.iter(), (120, 150), Some((0, 0)), |m, _| Some((m.rect, m.work))).is_none());
        let left_dock = rect(-1860, -176, 0, 880);
        let (next, pitch) = changed_shell_grid(screens.iter(), (120, 150), Some((120, 147)), |m, _| if m.n == 1 { Some((a, changed)) } else { Some((b, left_dock)) }).unwrap();
        assert_eq!(cell_dip(pitch.map(|p| (p, 144)), (80.0, 100.0)), (80.0, 98.0));
        assert_eq!(work_dip(&next[1], 1.0), Rect::new(60.0, 24.0, 1860.0, 1056.0));
        assert_eq!(rows(&next[1], pitch, (80.0, 100.0), 144), 10);
        let (_, pitch) = changed_shell_grid(screens.iter(), (120, 150), Some((65535, 65535)), |m, _| Some((m.rect, if m.n == 1 { changed } else { b }))).unwrap();
        assert_eq!(pitch, None);
    }
}
