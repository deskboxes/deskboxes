//! Live wallpapers (Wallpaper Engine, Lively Wallpaper and the like). Such a program puts a window of
//! its own between Explorer's wallpaper and Explorer's icons: it shows through our windows as
//! Explorer's wallpaper does, and only two things are to be done about it. The glass over it is
//! blurred by the compositor as it moves (`App::glass_live`), not from a copy of Windows' wallpaper;
//! and our windows stay over it and over Explorer's icon view, wherever that goes (asked for a place
//! for such a window, Explorer before Windows 11 24H2 moves its icon view into another one).
//!
//! Found by looking, when something says it may have changed: a window given another parent or shown
//! there (how they come: Wallpaper Engine gives its window to Explorer hidden, and shows it later), the windows of a program found (how they go), another window in front, and a few
//! times after the start. Nothing is looked at while nothing happens.

use crate::app::{App, T_LIVE};
use crate::events::WM_APP_LIVE;
use deskboxes_shell::hide;
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::Instant;
use windows::core::{w, BOOL};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

/// A window drawing a live wallpaper.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Found {
    hwnd: isize,
    pid: u32,
    rect: RECT,
}

#[derive(Default)]
pub struct Live {
    found: Vec<Found>,
    /// Global parent-change hook.
    parent_hook: HWINEVENTHOOK,
    /// Global hook for windows shown (one under Explorer's wallpaper window).
    show_hook: HWINEVENTHOOK,
    /// Each program's windows are watched.
    hooks: Vec<(u32, HWINEVENTHOOK)>,
    /// Looked at last.
    at: Option<Instant>,
    /// To look again this much after the last of them (ms), by themselves.
    later: Vec<u32>,
    /// When the next scheduled startup retry (`later`) is due.
    later_at: Option<Instant>,
    /// The compositor's glass could not be had.
    pub no_glass: bool,
    /// Looks still to come, a second apart, after a window there changed (it may be sized after).
    pub again: u8,
    /// Those Explorer's icon view was told of (`live_unveil`).
    unveiled: Vec<isize>,
}

impl Live {
    /// Our windows are new ones (Explorer took the old ones with it, or the graphics device is
    /// another): that the compositor's glass could not be had on the old ones, as while Explorer's
    /// desktop was gone, says nothing about these.
    pub fn windows_anew(&mut self, software: bool) {
        if !software {
            self.no_glass = false;
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        for h in [&mut self.parent_hook, &mut self.show_hook] {
            if !h.is_invalid() {
                let _ = unsafe { UnhookWinEvent(*h) };
                *h = HWINEVENTHOOK::default();
            }
        }
        for (_, h) in self.hooks.drain(..) {
            let _ = unsafe { UnhookWinEvent(h) };
        }
    }
}

/// Part of a monitor (in hundredths) a window has to cover to be its wallpaper.
const COVERS: i64 = 50;

/// How many hundredths of `m` `r` covers.
fn covers(r: &RECT, m: &RECT) -> i64 {
    let w = (r.right.min(m.right) - r.left.max(m.left)).max(0) as i64;
    let h = (r.bottom.min(m.bottom) - r.top.max(m.top)).max(0) as i64;
    let all = ((m.right - m.left) as i64 * (m.bottom - m.top) as i64).max(1);
    w * h * 100 / all
}

unsafe fn class(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = GetClassNameW(h, &mut b).max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

/// `h` is a window of a Deskboxes (this one, a test's, the one being replaced), or is in one: WinUI's
/// in the layer that draws widgets is as large as the screen, and the widget host's.
unsafe fn ours(h: HWND) -> bool {
    let mut at = h;
    while !at.is_invalid() {
        if class(at).starts_with("Deskboxes") {
            return true;
        }
        at = GetAncestor(at, GA_PARENT);
    }
    false
}

unsafe fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    pid
}

/// The windows Explorer's wallpaper and icon view are in.
unsafe fn hosts() -> Vec<HWND> {
    let mut v = vec![];
    let p = hide::progman();
    if !p.is_invalid() {
        v.push(p);
    }
    let mut h = FindWindowExW(None, None, w!("WorkerW"), None).unwrap_or_default();
    while !h.is_invalid() && v.len() < 32 {
        v.push(h);
        h = FindWindowExW(None, Some(h), w!("WorkerW"), None).unwrap_or_default();
    }
    v
}

/// Other programs' windows that cover a monitor of `ms` there. (No window is sent a message.)
fn find(ms: &[RECT]) -> Vec<Found> {
    struct Look<'a> {
        ms: &'a [RECT],
        explorer: u32,
        found: Vec<Found>,
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let k = &mut *(l.0 as *mut Look);
        let mut rect = RECT::default();
        if IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut rect).is_ok() && k.ms.iter().any(|m| covers(&rect, m) >= COVERS) {
            let pid = pid_of(h);
            if pid != k.explorer && pid != std::process::id() && !ours(h) {
                k.found.push(Found { hwnd: h.0 as isize, pid, rect });
            }
        }
        TRUE
    }
    unsafe {
        let explorer = pid_of(hide::progman());
        if explorer == 0 {
            return vec![];
        }
        let mut k = Look { ms, explorer, found: vec![] };
        for h in hosts() {
            let _ = EnumChildWindows(Some(h), Some(each), LPARAM(&mut k as *mut _ as isize));
        }
        k.found
    }
}

/// The monitors (before the App has any).
fn monitors() -> Vec<RECT> {
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<RECT>)).push(*r) };
        TRUE
    }
    let mut v: Vec<RECT> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

// ------------------------------------------------------------------ being told

static TARGET: AtomicIsize = AtomicIsize::new(0);
static KNOWN: Mutex<Vec<isize>> = Mutex::new(vec![]);

fn known(h: HWND) -> bool {
    KNOWN.lock().unwrap_or_else(|p| p.into_inner()).contains(&(h.0 as isize))
}

unsafe fn tell() {
    let _ = PostMessageW(Some(HWND(TARGET.load(SeqCst) as _)), WM_APP_LIVE, WPARAM(0), LPARAM(0));
}

/// A window (of any program) has another parent, or was shown: one in Explorer's wallpaper window.
unsafe extern "system" fn on_parent(_: HWINEVENTHOOK, _: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || h.is_invalid() {
        return;
    }
    let root = GetAncestor(h, GA_ROOT);
    if known(h) || ((root == hide::progman() || (root != h && class(root) == "WorkerW")) && !ours(h)) {
        tell();
    }
}

/// A live wallpaper's program: a window of it was shown, hidden, is gone or was put in front.
unsafe extern "system" fn on_theirs(_: HWINEVENTHOOK, e: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && (e == EVENT_OBJECT_SHOW || known(h)) {
        tell();
    }
}

impl App {
    /// At the start, the first frame not drawn yet.
    pub fn live_start(&mut self) {
        if !self.over_wallpaper || !self.desktop_mode {
            return;
        }
        TARGET.store(self.msg_hwnd.0 as isize, SeqCst);
        unsafe {
            let h = SetWinEventHook(EVENT_OBJECT_PARENTCHANGE, EVENT_OBJECT_PARENTCHANGE, None, Some(on_parent), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            if h.is_invalid() {
                log::warn!("live wallpaper: no hook");
            } else {
                self.live.parent_hook = h;
            }
            // (A window given to Explorer hidden is not one yet: when it is shown it is. Looked at
            // only for windows there, as above.)
            let h = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_parent), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            if !h.is_invalid() {
                self.live.show_hook = h;
            }
        }
        // (They start at sign-in too, and can take their time.)
        // (Looked at about 1, 3, 7, 15, 35 and 95 s after the start: closer early on, when most start.)
        self.live.later = vec![60_000, 20_000, 8000, 4000, 2000];
        self.live.later_at = Some(Instant::now() + std::time::Duration::from_millis(1000));
        self.live_look(&monitors());
        self.live_soon(1000);
    }

    pub fn live_stop(&mut self) {
        TARGET.store(0, SeqCst);
        KNOWN.lock().unwrap_or_else(|p| p.into_inner()).clear();
        for h in [&mut self.live.parent_hook, &mut self.live.show_hook] {
            if !h.is_invalid() {
                let _ = unsafe { UnhookWinEvent(*h) };
                *h = HWINEVENTHOOK::default();
            }
        }
        for (_, h) in self.live.hooks.drain(..) {
            let _ = unsafe { UnhookWinEvent(h) };
        }
    }

    /// Whether a live wallpaper was found on the monitor at `m`.
    pub fn live_at(&self, m: &RECT) -> bool {
        self.live.found.iter().any(|f| covers(&f.rect, m) >= COVERS)
    }

    /// Look in `ms`.
    pub fn live_soon(&self, ms: u32) {
        if self.over_wallpaper && self.desktop_mode && !self.quitting {
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_LIVE, ms, None);
            }
        }
    }

    /// Another window is in front: a live wallpaper may have been started, or stopped (looked at
    /// every few seconds at most).
    pub fn live_foreground(&self) {
        if self.live.at.is_none_or(|t| t.elapsed().as_secs() >= 3) {
            self.live_soon(400);
        }
    }

    pub fn live_check(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_LIVE);
        }
        if !self.over_wallpaper || !self.desktop_mode || self.quitting {
            return;
        }
        let ms: Vec<RECT> = (0..self.screens.len()).map(|k| self.screen_rect(k)).collect();
        let changed = self.live_look(&ms);
        // (After: one just found may be over ours.)
        self.live_follow();
        if changed {
            // (Glass made anew where one is: on screen when the compositor says so.)
            self.glass_up = false;
            // (A question still out about the glass before: asked anew for this one.)
            self.glass_asked = false;
            self.glass_late_n = 0;
            // The glass's blurred copies of the wallpaper: dropped while a live wallpaper is there
            // (the compositor blurs it), needed again when it is gone, or the glass shows the
            // wallpaper through its tint, not blurred.
            if self.multi_screen() {
                self.for_each_screen(|a| a.ensure_backdrops());
            } else {
                self.ensure_backdrops();
            }
            self.invalidate();
        }
        self.hide_if_shown();
        let now = Instant::now();
        if let Some(due) = self.live.later_at {
            if now + std::time::Duration::from_millis(50) >= due {
                if let Some(ms) = self.live.later.pop() {
                    self.live.later_at = Some(now + std::time::Duration::from_millis(ms as u64));
                    self.live_soon(ms);
                } else {
                    self.live.later_at = None;
                }
            } else {
                let rem = (due - now).as_millis().clamp(50, u32::MAX as u128) as u32;
                self.live_soon(rem);
            }
        }
        // (Sooner than the startup's next look: that one is kept by `later_at`.)
        if self.live.again > 0 {
            self.live.again -= 1;
            self.live_soon(1000);
        }
    }

    /// Find the live wallpapers on the monitors `ms`; true when a screen has one now, or none any
    /// more.
    fn live_look(&mut self, ms: &[RECT]) -> bool {
        self.live.at = Some(Instant::now());
        let found = find(ms);
        if found != self.live.found {
            let what: Vec<String> = found.iter().map(|f| format!("{} of {} at {:?}", unsafe { class(HWND(f.hwnd as _)) }, f.pid, (f.rect.left, f.rect.top, f.rect.right, f.rect.bottom))).collect();
            log::info!("live wallpaper: {}", if what.is_empty() { "none".into() } else { what.join("; ") });
            self.live_watch(&found);
            self.live.found = found;
        }
        self.live_unveil();
        let mine = self.live_at(&self.mon);
        let mut changed = std::mem::replace(&mut self.wall_live, mine) != mine;
        for k in (0..self.screens.len()).filter(|k| *k != self.cur) {
            let on = self.live_at(&self.screens[k].mon_rect);
            changed |= std::mem::replace(&mut self.screens[k].wall_live, on) != on;
        }
        changed
    }

    /// Be told of the windows of the programs found.
    fn live_watch(&mut self, found: &[Found]) {
        *KNOWN.lock().unwrap_or_else(|p| p.into_inner()) = found.iter().map(|f| f.hwnd).collect();
        self.live.hooks.retain(|(pid, h)| {
            let keep = found.iter().any(|f| f.pid == *pid);
            if !keep {
                let _ = unsafe { UnhookWinEvent(*h) };
            }
            keep
        });
        for f in found {
            if self.live.hooks.iter().any(|(pid, _)| *pid == f.pid) {
                continue;
            }
            let h = unsafe { SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER, None, Some(on_theirs), f.pid, 0, WINEVENT_OUTOFCONTEXT) };
            if !h.is_invalid() {
                self.live.hooks.push((f.pid, h));
            }
        }
    }

    /// A live wallpaper just put under Explorer's icon view, with its icons hidden (ours): their view
    /// goes on drawing the still wallpaper, over it (build 26300: when the icons were hidden before
    /// the live wallpaper asked Explorer for its window, as at sign-in). Showing and hiding them
    /// again lets it through, as "Show desktop icons" on and off does: once for each such window.
    /// (Explorer's icons can be seen for a frame.)
    fn live_unveil(&mut self) {
        let found: Vec<isize> = self.live.found.iter().map(|f| f.hwnd).collect();
        self.live.unveiled.retain(|h| found.contains(h));
        let (host, view) = (hide::host(), hide::defview());
        let new: Vec<isize> = found.into_iter().filter(|h| !self.live.unveiled.contains(h) && unsafe { under_view(host, view, HWND(*h as _)) }).collect();
        // (Not hidden by us yet: looked at again later.)
        let ours = self.desktop_mode && !self.args.no_hide && !self.quitting && !self.hide_after_scan && self.hide_tries == 0 && self.scanned_once;
        if new.is_empty() || !ours {
            return;
        }
        self.live.unveiled.extend(&new);
        // (On screen: hidden later, after the live wallpaper came, which is as it should be.)
        if unsafe { IsWindowVisible(hide::listview()).as_bool() } {
            return;
        }
        let t = Instant::now();
        hide::set_hidden(false);
        let s = hide::set_hidden(true);
        self.hide_again_if(&s);
        log::info!("live wallpaper under Explorer's icon view: its icons shown and hidden again, so that it shows ({:.0} ms)", t.elapsed().as_secs_f64() * 1000.0);
    }

    /// The compositor did not say the live glass shows (`T_GLASS`). Asked again twice; then it is
    /// taken as shown: its commit has long been made, and the wallpaper's blurred still copy drawn
    /// over it until then would otherwise stay, a patch that does not move with the wallpaper.
    pub fn glass_late(&mut self) {
        // (Nothing asked yet, or the glass is there: nothing to wait for.)
        if self.glass_up || !self.glass_asked {
            return;
        }
        self.glass_late_n += 1;
        if self.glass_late_n < 3 {
            log::info!("live glass: the compositor has not said it shows; asked again");
            self.glass_asked = false;
            self.invalidate();
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), crate::app::T_GLASS, 1500, None);
            }
            return;
        }
        log::warn!("live glass: the compositor never said it shows; taken as shown");
        self.glass_asked = false;
        self.glass_up = true;
        if self.multi_screen() {
            self.for_each_screen(|a| a.ensure_backdrops());
        } else {
            self.ensure_backdrops();
        }
        self.invalidate();
    }

    /// Our windows in the window Explorer's icon view is in, over it and over live wallpapers.
    fn live_follow(&mut self) {
        let host = hide::host();
        if host.is_invalid() {
            return;
        }
        let (view, cur) = (hide::defview(), self.cur);
        // (Above the windows, the desktop's own window is kept aside.)
        let mine = self.above.map_or(self.hwnd, |a| a.1);
        let mut wins = vec![(mine, self.mon)];
        wins.extend(self.screens.iter().enumerate().filter(|(k, _)| *k != cur).map(|(_, s)| (s.hwnd, s.mon_rect)));
        for (h, m) in wins.into_iter().filter(|(h, _)| !h.is_invalid()) {
            unsafe {
                if !IsWindow(Some(h)).as_bool() {
                    continue;
                }
                if GetParent(h).unwrap_or_default() != host {
                    let mut p = POINT { x: m.left, y: m.top };
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(host, &mut p);
                    log::info!("Explorer's icon view is in another window: the desktop goes there");
                    if let Err(e) = SetParent(h, Some(host)) {
                        log::warn!("the desktop could not go there: {e}");
                        continue;
                    }
                    let _ = SetWindowPos(h, Some(HWND_TOP), p.x, p.y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                    self.wui_raise();
                } else if self.live_over(host, view, h) {
                    log::info!("a live wallpaper or Explorer's icon view came over the desktop: back under it");
                    let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    self.wui_raise();
                }
            }
        }
    }

    fn screen_rect(&self, k: usize) -> RECT {
        if k == self.cur {
            self.mon
        } else {
            self.screens[k].mon_rect
        }
    }

    /// Whether Explorer's icon view or a live wallpaper is over our window `h`.
    unsafe fn live_over(&self, host: HWND, view: HWND, h: HWND) -> bool {
        let mut at = GetWindow(host, GW_CHILD).unwrap_or_default();
        // (A hundred windows there are more than any desktop has.)
        for _ in 0..100 {
            if at.is_invalid() || at == h {
                return false;
            }
            if at == view || self.live.found.iter().any(|f| f.hwnd == at.0 as isize) {
                return true;
            }
            at = GetWindow(at, GW_HWNDNEXT).unwrap_or_default();
        }
        false
    }
}

/// Whether `h` is a child of `host` sitting below Explorer's icon view `view` (the 24H2+ layout
/// where Explorer's hidden view keeps drawing the static wallpaper over it).
unsafe fn under_view(host: HWND, view: HWND, h: HWND) -> bool {
    if host.is_invalid() || view.is_invalid() || GetParent(h).unwrap_or_default() != host {
        return false;
    }
    let mut seen_view = false;
    let mut at = GetWindow(host, GW_CHILD).unwrap_or_default();
    for _ in 0..100 {
        if at.is_invalid() {
            return false;
        }
        if at == view {
            seen_view = true;
        } else if at == h {
            return seen_view;
        }
        at = GetWindow(at, GW_HWNDNEXT).unwrap_or_default();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_windows_try_the_live_glass_again() {
        let mut live = Live::default();
        live.no_glass = true;
        live.windows_anew(false);
        assert!(!live.no_glass);
    }

    #[test]
    fn windows_drawn_by_the_software_device_keep_the_still_copy() {
        let mut live = Live::default();
        live.no_glass = true;
        live.windows_anew(true);
        assert!(live.no_glass);
    }

    #[test]
    fn a_wallpaper_covers_most_of_a_monitor() {
        let m = RECT { left: 2560, top: 0, right: 4480, bottom: 1080 };
        assert_eq!(covers(&m, &m), 100);
        // All of both monitors, and one beside it only.
        assert_eq!(covers(&RECT { left: 0, top: 0, right: 4480, bottom: 1440 }, &m), 100);
        assert_eq!(covers(&RECT { left: 0, top: 0, right: 2560, bottom: 1440 }, &m), 0);
        // A widget on it.
        assert!(covers(&RECT { left: 3000, top: 100, right: 3400, bottom: 400 }, &m) < COVERS);
        assert_eq!(covers(&RECT { left: 2560, top: 0, right: 3520, bottom: 1080 }, &m), 50);
    }
}
