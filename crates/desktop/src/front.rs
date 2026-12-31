//! Glass over a live wallpaper, drawn as over a still one: from a picture of the wallpaper, which a live one has new
//! many times a second.
//!
//! Windows makes no picture of the wallpaper's own window (a child of Explorer's desktop window), only of Explorer's
//! with all that is in it, Deskboxes too. So what Deskboxes shows is in a window of its own meanwhile, the front: it
//! belongs to Explorer's desktop window (is always over that and under every other, and goes where that goes) but is not
//! in it, and not in its picture either. The pointer goes through it to our window on the desktop, which has nothing to
//! show and all to do as before.
//!
//! Each new picture is put in the place of the one before. The pieces of glass and the blurred copies of the wallpaper
//! are drawn again into theirs, and the frame is shown again where it has them. Nothing else knows that it moves.

use crate::app::{App, Behind, T_FRONT, T_WATCH};
use crate::beat::Gone;
use deskboxes_render as r;
use deskboxes_shell::hide;
use r::Bitmap;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXCLUDED_FROM_PEEK};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

/// A screen whose glass is drawn from the live wallpaper.
#[derive(Default)]
pub struct Front {
    /// What it shows is there. (None: the live wallpaper is in another window than ours, as before Windows 11 24H2.)
    window: Option<Window>,
    /// Since when nothing of ours is in the window looked at.
    clear: Option<Instant>,
    /// The compositor still has blurred panes there, and says when they are gone (`front_clear`).
    panes: bool,
    /// What the wallpaper shows, in pixels of our window.
    pub wall: Option<Bitmap>,
}

pub struct Window {
    hwnd: HWND,
    at: RECT,
    /// Explorer moved a window over or under others (`on_order`).
    order: HWINEVENTHOOK,
}

impl Drop for Window {
    fn drop(&mut self) {
        if !self.order.is_invalid() {
            ORDERS.with_borrow_mut(|o| o.retain(|(hook, _)| *hook != self.order));
            let _ = unsafe { UnhookWinEvent(self.order) };
        }
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

thread_local! {
    /// The windows there are, each with its hook.
    static ORDERS: RefCell<Vec<(HWINEVENTHOOK, HWND)>> = const { RefCell::new(vec![]) };
}

/// Explorer changed the order of the windows on the screen. For Win+D it puts the desktop over the others, and under
/// them again for the next one; the front does not always go along.
unsafe extern "system" fn on_order(hook: HWINEVENTHOOK, _: u32, of: HWND, _: i32, _: i32, _: u32, _: u32) {
    if of == GetDesktopWindow() {
        if let Some(front) = ORDERS.with_borrow(|o| o.iter().find(|(h, _)| *h == hook).map(|(_, f)| *f)) {
            stay_low(front);
        }
    }
}

impl Window {
    /// Over our window `mine`, in front of the desktop it is in.
    fn over(mine: HWND, desk: HWND, test: bool) -> windows::core::Result<Window> {
        unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            match m {
                WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
                WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
                _ => unsafe { DefWindowProcW(h, m, w, l) },
            }
        }
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance.into(), lpszClassName: w!("DeskboxesFront"), ..Default::default() };
            // (There from the second time on.)
            RegisterClassW(&class);
            let at = place(mine);
            let mut p = POINT { x: at.left, y: at.top };
            if test {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(desk, &mut p);
            }
            let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let hwnd = CreateWindowExW(ex, class.lpszClassName, w!("Deskboxes"), if test { WS_CHILD | WS_CLIPSIBLINGS } else { WS_POPUP }, p.x, p.y, at.right - at.left, at.bottom - at.top, Some(desk), None, Some(instance.into()), None)?;
            let mut window = Window { hwnd, at, order: HWINEVENTHOOK::default() };
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            // (As large as the screen: the taskbar would take it for a full-screen app's and go away.)
            let _ = SetPropW(hwnd, w!("NonRudeHWND"), Some(HANDLE(1 as _)));
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_EXCLUDED_FROM_PEEK, &windows::core::BOOL(1) as *const _ as *const _, 4);
            // (Under the others until it has its place.)
            SetWindowPos(hwnd, Some(if test { HWND_TOP } else { HWND_BOTTOM }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW)?;
            if !test {
                stay_low(hwnd);
                let mut explorer = 0u32;
                GetWindowThreadProcessId(desk, Some(&mut explorer));
                window.order = SetWinEventHook(EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, None, Some(on_order), explorer, 0, WINEVENT_OUTOFCONTEXT);
                if window.order.is_invalid() {
                    log::warn!("glass over the live wallpaper: not told when the desktop is moved over other windows");
                } else {
                    ORDERS.with_borrow_mut(|o| o.push((window.order, hwnd)));
                }
            }
            Ok(window)
        }
    }
}

/// How many times on end the live wallpaper is asked for, a second apart, before it is taken as not to be had.
const TRIES: u32 = 20;

/// How long the first picture of a live wallpaper is waited for at most.
const FIRST: Duration = Duration::from_millis(200);

/// `front` goes just over the desktop, wherever that is: under every window over the desktop that can be seen, and never
/// behind the wallpaper. (A program can also put its window at the bottom, or show it again without bringing it to the
/// front: that would be under the boxes.)
fn stay_low(front: HWND) {
    unsafe {
        let desk = GetWindow(front, GW_OWNER).unwrap_or_default();
        if desk.is_invalid() {
            return;
        }
        let mut at = front;
        // (A thousand windows are more than anybody has.)
        for _ in 0..1000 {
            at = GetWindow(at, GW_HWNDNEXT).unwrap_or_default();
            if at == desk {
                return;
            }
            if at.is_invalid() {
                break;
            }
            // (The front of another screen is as good a neighbor.)
            if !IsWindowVisible(at).as_bool() || IsIconic(at).as_bool() || GetWindow(at, GW_OWNER).is_ok_and(|o| o == desk) {
                continue;
            }
            let (r, mut cloaked) = (place(at), 0u32);
            let _ = DwmGetWindowAttribute(at, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            if cloaked == 0 && r.right - r.left >= 32 && r.bottom - r.top >= 32 {
                break;
            }
        }
        // (Never `HWND_BOTTOM`: while Win+D shows the desktop, that is behind it.)
        let over = GetWindow(desk, GW_HWNDPREV).unwrap_or_default();
        let after = if over.is_invalid() || GetWindowLongW(over, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 { HWND_TOP } else { over };
        if over != front {
            // (Without `NOOWNERZORDER` Windows does nothing: the desktop, whose window this is, would have to go along.)
            let _ = SetWindowPos(front, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
}

/// Where a window is on the screen.
fn place(h: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(h, &mut r) };
    r
}

/// The window `h` is in, itself not in another.
fn root_of(h: HWND) -> HWND {
    unsafe { GetAncestor(h, GA_ROOT) }
}

/// The live wallpaper, looked at while there is glass over it on any screen.
#[derive(Default)]
pub struct Watching {
    watch: Option<r::Watch>,
    /// The window looked at.
    root: isize,
    /// It can't be had (Windows 10): there is Acrylic in place of Glass.
    never: bool,
    /// So many times on end it could not be looked at.
    failed: u32,
    /// A new picture is there and the message about it still out.
    told: Arc<AtomicBool>,
    /// When it was looked at last whether anybody sees the desktop.
    seen: Option<Instant>,
    /// When the colors behind boxes and widgets were read from it last. (None: they are those of Windows' wallpaper.)
    colored: Option<Instant>,
}

impl Watching {
    fn refused(&mut self, e: &windows::core::Error) {
        self.watch = None;
        self.failed = self.failed.saturating_add(1);
        self.never = e.code() == E_ACCESSDENIED || self.failed >= TRIES;
    }

    fn picture<T>(&mut self, result: r::R<Option<T>>) -> r::R<Option<T>> {
        match &result {
            Ok(Some(_)) => self.failed = 0, // A usable picture, not merely a newly opened pool.
            Err(e) => self.refused(e),
            Ok(None) => {}
        }
        result
    }
}

impl App {
    /// What a live wallpaper is behind on the screen in use, or a picture we can't read (a video, say).
    fn wall_moves(&self) -> bool {
        self.wall_live || self.wall_unread
    }

    /// The window the live wallpaper is in: Explorer's desktop window, or one behind it (before Windows 11 24H2).
    fn wall_root(&self) -> HWND {
        self.live_root().unwrap_or_else(|| root_of(self.above.map_or(self.hwnd, |a| a.1)))
    }

    /// Before a frame of the screen in use (`surf`): there is Glass over a live wallpaper now, or no longer.
    pub fn front_follow(&mut self, surf: &mut r::Surface) {
        // (Above the windows it is all another window's, and the glass has the windows behind it.)
        if self.is_above() {
            return;
        }
        let tested = crate::app::test_desktop().is_some();
        let wanted = self.wall_moves() && (self.desktop_mode || tested) && !self.watching.never && !self.quitting && !self.gpu.software && self.liquid_materials().next().is_some();
        if !wanted {
            if self.front.is_some() {
                self.front_leave(surf);
            }
            return;
        }
        if let Some(m) = &self.front {
            // (Our window went elsewhere, or is as large as another screen now.)
            let fits = m.window.as_ref().is_none_or(|f| f.at == place(self.hwnd) && unsafe { IsWindow(Some(f.hwnd)) }.as_bool());
            if fits && (m.window.is_some() || self.wall_root() != root_of(self.hwnd)) {
                return;
            }
        }
        let window = if self.wall_root() == root_of(self.hwnd) {
            let desk = if tested { root_of(self.hwnd) } else { hide::host() };
            let made = Window::over(self.hwnd, desk, tested).and_then(|f| {
                if let Err(e) = surf.move_to(&self.gpu, f.hwnd) {
                    // A commit can fail after the visual has moved. Restore it before the
                    // temporary window goes away, including on the very first move.
                    let _ = surf.retarget(&self.gpu, None, (0, 0), None);
                    return Err(e);
                }
                Ok(f)
            });
            match made {
                Ok(f) => Some(f),
                Err(e) => {
                    log::warn!("glass over the live wallpaper: no window for it ({e}); Acrylic in its place");
                    self.watching.never = true;
                    self.front_leave(surf);
                    return;
                }
            }
        } else {
            None
        };
        log::info!("glass over the live wallpaper: drawn{}", if window.is_some() { " in front of the desktop" } else { "" });
        // (The wallpaper as it was does until there is a new picture.)
        let wall = self.front.take().and_then(|m| m.wall);
        let panes = surf.has_glass() && {
            let _ = surf.glass(&self.gpu, false);
            let to = self.msg_hwnd.0 as isize;
            r::after_commit(move || unsafe {
                let _ = PostMessageW(Some(HWND(to as _)), crate::events::WM_APP_LIQUID, WPARAM(1), LPARAM(0));
            })
            .is_ok()
        };
        let need_first = !panes && wall.is_none();
        self.front = Some(Front { window, clear: None, panes, wall });
        self.whole_again(surf);
        // Returning from Boxes above windows already has the last wallpaper. Use it
        // until the next capture arrives instead of waiting up to 200 ms on input.
        if need_first {
            self.first_picture(surf);
        }
    }

    /// What is on screen goes on being there, in front now, until there is a picture of the wallpaper: the glass showed
    /// Windows' own for a moment. (30 to 60 ms, once.)
    fn first_picture(&mut self, surf: &mut r::Surface) {
        let began = Instant::now();
        self.front_shown();
        if self.watching.watch.is_none() {
            return;
        }
        while began.elapsed() < FIRST {
            if self.watching.told.load(SeqCst) {
                self.watching.told.store(false, SeqCst);
                let desk = self.next_wall_frame();
                if self.watching.watch.is_none() { break; }
                let root = place(HWND(self.watching.root as _));
                if let Some(Err(e)) = desk.map(|d| self.wall_moved_here(&d, root, true, surf)) {
                    log::warn!("glass over the live wallpaper: {e}");
                }
                if self.front.as_ref().is_some_and(|m| m.wall.is_some()) {
                    self.watching.colored = Some(crate::beat::now());
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        log::info!("glass over the live wallpaper: its first picture after {:.0} ms", began.elapsed().as_secs_f32() * 1000.0);
    }

    /// What this screen shows is in our own window again, and its glass not from the live wallpaper.
    fn front_leave(&mut self, surf: &mut r::Surface) {
        self.front_let_go(surf);
        self.front = None;
        self.liquid.forget();
        self.backdrops.clear();
        *self.wall_grid.get_mut() = None;
        self.ensure_backdrops();
        (self.glass_up, self.glass_asked) = (false, false);
        self.whole_again(surf);
    }

    /// What it shows goes back to our own window, and the one in front a moment later.
    fn front_let_go(&mut self, surf: &mut r::Surface) {
        let Some(window) = self.front.as_mut().and_then(|f| f.window.take()) else { return };
        match surf.come_back(&self.gpu) {
            Ok(copy) => self.front_gone = Some((copy, window)),
            Err(e) => log::warn!("glass over the live wallpaper: back: {e}"),
        }
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_FRONT, 80, None);
        }
    }

    /// Before the boxes come above other windows: that is a window of its own, too.
    pub fn front_back(&mut self) {
        let Some(mut surf) = self.surf.take() else { return };
        self.front_let_go(&mut surf);
        self.surf = Some(surf);
        if let Some(f) = &mut self.front {
            f.clear = None;
        }
    }

    fn whole_again(&mut self, surf: &r::Surface) {
        surf.forget();
        self.invalidate();
    }

    /// A frame of the screen in use is on its way: from when on the desktop's window has nothing of ours in it.
    pub fn front_shown(&mut self) {
        // The overlay's desktop is showing a still copy. Keep it out of the capture,
        // including when another monitor continues to use the live wallpaper.
        if !self.is_above() && self.front.as_ref().is_some_and(|m| m.clear.is_none() && !m.panes) {
            if let Err(e) = self.gpu.commit_and_wait() {
                log::warn!("glass over the live wallpaper: {e}");
                return;
            }
            if let Some(m) = self.front.as_mut().filter(|m| m.clear.is_none() && !m.panes) {
                m.clear = Some(Instant::now());
                self.watching.seen = None;
            }
        }
        self.watch_wallpaper();
    }

    /// The compositor's panes are gone from the desktop.
    pub fn front_clear(&mut self) {
        let overlay = self.above.map(|a| a.0);
        let each = |h, f: &mut Option<Front>| {
            if let Some(f) = f.as_mut().filter(|f| f.panes) {
                f.panes = false;
                if Some(h) != overlay {
                    f.clear = Some(Instant::now());
                }
            }
        };
        each(self.hwnd, &mut self.front);
        self.screens.iter_mut().for_each(|s| each(s.hwnd, &mut s.front));
        self.watch_again();
    }

    /// Another window is in front: the desktop may be covered now, or no longer.
    pub fn watch_again(&mut self) {
        self.watching.seen = None;
        // (Not to be had for twenty seconds, but it is not that Windows can't.)
        if self.watching.never && self.watching.failed >= TRIES {
            (self.watching.never, self.watching.failed) = (false, TRIES - 1);
            self.invalidate();
        }
        self.watch_wallpaper();
    }

    /// Look at the live wallpaper while there is glass over it and somebody sees that (asked after each frame, when
    /// another window is in front, and each second).
    pub fn watch_wallpaper(&mut self) {
        let ready = |m: &Option<Front>| m.as_ref().is_some_and(|m| m.clear.is_some());
        let wanted = !self.quitting && !self.watching.never && (ready(&self.front) || self.screens.iter().any(|s| ready(&s.front)));
        if !wanted {
            self.watching.seen = None;
            if self.watching.watch.take().is_some() {
                log::info!("glass over the live wallpaper: not looked at any more");
            }
            return;
        }
        if self.watching.seen.is_some_and(|t| t.elapsed() < Duration::from_millis(900)) {
            return;
        }
        self.watching.seen = Some(crate::beat::now());
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_WATCH, 1000, None);
        }
        if self.desktop_mode {
            self.front.iter().chain(self.screens.iter().flat_map(|s| &s.front)).flat_map(|f| &f.window).for_each(|w| stay_low(w.hwnd));
        }
        let hwnds: Vec<HWND> = (0..self.screens.len().max(1)).map(|k| if k == self.cur { self.hwnd } else { self.screens[k].hwnd }).collect();
        if !self.args.watched && hwnds.iter().all(|h| crate::seen::unseen(*h)) {
            self.watching.watch = None;
            return;
        }
        let root = self.wall_root();
        if self.watching.watch.is_some() && self.watching.root == root.0 as isize {
            return;
        }
        let (told, to) = (self.watching.told.clone(), self.msg_hwnd.0 as isize);
        told.store(false, SeqCst);
        let made = r::Watch::new(&self.gpu, root, crate::app::test_desktop().is_some(), move || {
            if !told.swap(true, SeqCst) && unsafe { PostMessageW(Some(HWND(to as _)), crate::events::WM_APP_LIQUID, WPARAM(0), LPARAM(0)) }.is_err() {
                told.store(false, SeqCst);
            }
        });
        match made {
            Ok(w) => {
                log::info!("glass over the live wallpaper: looking at it");
                self.watching.watch = Some(w);
                self.watching.root = root.0 as isize;
            }
            Err(e) => {
                // (Explorer's window is another one for a moment, now and then: asked again each second. Until then there
                // is the wallpaper as it was.)
                self.watching.refused(&e);
                self.report_watch_error(&e);
            }
        }
    }

    fn report_watch_error(&mut self, e: &windows::core::Error) {
        log::warn!("glass over the live wallpaper: it can't be looked at ({e}){}", if self.watching.never { "; Acrylic in its place" } else { "; again in a second" });
        if self.watching.never { self.invalidate(); }
    }

    fn next_wall_frame(&mut self) -> Option<r::Desk> {
        let result = self.watching.watch.as_ref()?.look(&self.gpu);
        match self.watching.picture(result) {
            Ok(frame) => frame,
            Err(e) => { self.report_watch_error(&e); None }
        }
    }

    /// The live wallpaper goes on (`WM_APP_LIQUID`).
    pub fn wall_moved(&mut self) {
        let began = Instant::now();
        self.watching.told.store(false, SeqCst);
        let Some(desk) = self.next_wall_frame() else { return };
        let root = place(HWND(self.watching.root as _));
        let colors = self.watching.colored.is_none_or(|t| t.gone() >= 1.0);
        let mut drawn = false;
        let mut each = |a: &mut App| {
            let Some(surf) = a.surf.take() else { return };
            let r = a.wall_moved_here(&desk, root, colors, &surf);
            a.surf = Some(surf);
            match r {
                Ok(d) => drawn |= d,
                Err(e) => {
                    log::warn!("glass over the live wallpaper: {e}");
                    a.draw_failed(&e);
                }
            }
        };
        if self.multi_screen() {
            self.for_each_screen(&mut each);
        } else {
            each(self);
        }
        if colors {
            self.watching.colored = Some(crate::beat::now());
        }
        if drawn {
            if let Err(e) = self.gpu.commit() {
                log::warn!("glass over the live wallpaper: {e}");
            }
        }
        self.note_time(began, "glass");
    }

    /// The same on the screen in use, which shows `surf`. Whether something is drawn.
    fn wall_moved_here(&mut self, desk: &r::Desk, root: RECT, colors: bool, surf: &r::Surface) -> r::R<bool> {
        let (Some(m), size) = (&self.front, (surf.w, surf.h)) else { return Ok(false) };
        // (A picture from before: we are in it.)
        if m.clear.is_none_or(|t| desk.taken.is_some_and(|d| d <= t)) {
            return Ok(false);
        }
        let mut p = POINT::default();
        let _ = unsafe { ClientToScreen(self.hwnd, &mut p) };
        let at = (p.x - root.left, p.y - root.top);
        let fresh = m.wall.as_ref().is_none_or(|w| { let s = unsafe { w.GetPixelSize() }; (s.width, s.height) != size }) || self.liquid.behind.is_none();
        if fresh {
            let wall = self.gpu.moving(size)?;
            self.liquid.forget();
            self.liquid.behind = Some((self.gpu.behind_picture(&wall, self.scale)?, 1.0));
            if let Some(m) = &mut self.front {
                m.wall = Some(wall);
            }
            self.backdrops.clear();
        }
        let Some((behind, _)) = &self.liquid.behind else { return Ok(false) };
        self.gpu.moved(behind, desk, at)?;
        if colors || fresh {
            self.wall_colors()?;
        }
        if fresh {
            self.ensure_backdrops();
            self.invalidate();
            return Ok(false);
        }
        let Some((behind, _)) = &self.liquid.behind else { return Ok(false) };
        let mut changed = self.liquid_again()?;
        for (k, b) in &self.backdrops {
            self.backdrop_again(b, behind, *k)?;
            changed.push(b.clone());
        }
        Ok(!changed.is_empty() && surf.again(&self.gpu, &changed)? != r::Drawn::Nothing)
    }

    /// The blurred copy `k` of the live wallpaper, drawn (again) into `to`.
    fn backdrop_again(&self, to: &Bitmap, behind: &r::Behind, k: Behind) -> r::R<()> {
        let (sigma, m) = match k {
            Behind::Blur(b) => (b as f32, None),
            Behind::Made(m) => (m.blur(), Some(m)),
        };
        self.gpu.copy_again(to, behind, self.behind_down(k), sigma, m.as_ref())
    }

    /// The same for the first time. None: there is no live wallpaper to take it from.
    pub fn live_backdrop(&self, k: Behind) -> Option<r::R<Bitmap>> {
        self.front.as_ref()?.wall.as_ref()?;
        let (behind, _) = self.liquid.behind.as_ref()?;
        Some(self.gpu.copy_for(behind, self.behind_down(k)).and_then(|b| self.backdrop_again(&b, behind, k).map(|_| b)))
    }

    /// What the glass, its blurred copies and the colors of letters go by: the live wallpaper where it is looked at, else
    /// Windows' own. (A picture and its size, the color around it, how it is laid out, the size of the screen.)
    pub fn wall_from(&self) -> crate::app::WallSrc {
        match self.front.as_ref().and_then(|m| m.wall.as_ref()) {
            Some(b) => {
                let s = unsafe { b.GetPixelSize() };
                // (2: over all of it.)
                Some((Some((b.clone(), (s.width, s.height))), r::rgba(0, 0, 0, 1.0), 2, s.width, s.height))
            }
            None => self.wall_src.clone(),
        }
    }

    /// The colors behind boxes and widgets, whose letters go by them. (Little changes are none: a light that flickers
    /// must not turn letters to and fro.)
    fn wall_colors(&mut self) -> r::R<()> {
        let Some((behind, _)) = &self.liquid.behind else { return Ok(()) };
        let (w, h, px) = self.gpu.colors(behind)?;
        let px = softened(w as usize, h as usize, &px);
        let off = |g: &(u32, u32, Vec<u8>, f32)| self.watching.colored.is_none() || g.2.len() != px.len() || g.2.iter().zip(&px).any(|(a, b)| a.abs_diff(*b) > 14);
        if self.wall_grid.borrow().as_ref().and_then(|g| g.as_ref()).is_none_or(off) {
            *self.wall_grid.get_mut() = Some(Some((w, h, px, r::COLORS as f32)));
            self.invalidate();
        }
        Ok(())
    }

    /// Another live wallpaper, or none any more: what there is of the one before goes. (Its window is let go of with the
    /// next frame, if it has to be.)
    pub fn front_changed(&mut self) {
        self.watching = Default::default();
        let each = |a: &mut App| {
            if let Some(m) = &mut a.front {
                m.wall = None;
                a.liquid.forget();
                *a.wall_grid.get_mut() = None;
            }
        };
        if self.multi_screen() { self.for_each_screen(each) } else { each(self) }
    }

    /// The windows or the graphics device are gone: all of it from the start.
    pub fn front_forget(&mut self) {
        let was = std::mem::take(&mut self.watching);
        self.watching.never = was.never && self.wall_moves();
        (self.front, self.front_gone) = (None, None);
        self.screens.iter_mut().for_each(|s| s.front = None);
        if was.colored.is_some() {
            *self.wall_grid.get_mut() = None;
            self.screens.iter_mut().for_each(|s| *s.wall_grid.get_mut() = None);
        }
    }

    /// Whether the colors of the wallpaper are known (a live one has to be looked at first).
    pub fn wall_colored(&self) -> bool {
        !self.wall_moves() || self.front.as_ref().is_some_and(|m| m.wall.is_some())
    }
}

/// A small picture blurred (as wide as Windows' wallpaper is for this, `make_wall_grid`).
fn softened(w: usize, h: usize, px: &[u8]) -> Vec<u8> {
    let mut v: Vec<[f32; 3]> = px.chunks_exact(4).map(|p| [p[0], p[1], p[2]].map(f32::from)).collect();
    for (step, n, lines, across) in [(1, w, h, w), (w, h, w, 1)] {
        for _ in 0..2 {
            for l in 0..lines {
                let line: Vec<[f32; 3]> = (0..n).map(|i| v[l * across + i * step]).collect();
                for i in 0..n {
                    let near = &line[i.saturating_sub(2)..(i + 3).min(n)];
                    v[l * across + i * step] = std::array::from_fn(|k| near.iter().map(|c| c[k]).sum::<f32>() / near.len() as f32);
                }
            }
        }
    }
    v.iter().flat_map(|c| [c[0] as u8, c[1] as u8, c[2] as u8, 255]).collect()
}

#[cfg(test)]
mod capture_policy_tests {
    use super::*;

    #[test]
    fn idle_polls_do_not_spend_retries_and_a_picture_recovers() {
        let mut w = Watching { failed: TRIES - 2, ..Watching::default() };
        for _ in 0..TRIES { w.picture::<u8>(Ok(None)).unwrap(); }
        assert_eq!(w.failed, TRIES - 2);
        assert!(!w.never);
        assert_eq!(w.picture(Ok(Some(7))).unwrap(), Some(7));
        assert_eq!(w.failed, 0);
    }

    #[test]
    fn repeated_failed_sessions_have_the_same_limit_as_failed_opens() {
        let mut w = Watching::default();
        for n in 1..=TRIES {
            assert!(w.picture::<u8>(Err(E_FAIL.into())).is_err());
            assert_eq!(w.never, n == TRIES);
        }
        assert_eq!(w.failed, TRIES);
        let mut denied = Watching::default();
        assert!(denied.picture::<u8>(Err(E_ACCESSDENIED.into())).is_err());
        assert!(denied.never);
    }
}
