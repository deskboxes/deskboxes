//! Frame clock for animations: while one runs, a thread waits for each vertical blank of the
//! animation's monitor and asks the UI thread for a frame. Idle
//! otherwise; input-driven frames do not need it. While the display is off that wait comes back
//! at once: the thread then keeps its own, slow time (`Paced`).

use crate::events::{WM_APP_DRAW, WM_APP_LIQUID};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, PostMessageW, MSG, PEEK_MESSAGE_REMOVE_TYPE, PM_QS_INPUT, PM_REMOVE, WM_QUIT, WM_TIMER};

static ON: AtomicBool = AtomicBool::new(false);
/// The app is closing: no more frames. (Posted frames would keep the queue from ever being empty,
/// and Windows hands out WM_QUIT only then: a two-screen debug build never quit, 2026-11-24.)
static STOPPED: AtomicBool = AtomicBool::new(false);
/// A frame is posted and not drawn yet (shared with `App::invalidate`).
pub static PENDING: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// The monitor what moves on the desktop is on (0: the primary one).
static MONITOR: AtomicIsize = AtomicIsize::new(0);
/// The refresh rates of the monitors, until the display changes: (monitor, Hz).
static RATES: Mutex<Vec<(isize, u32)>> = Mutex::new(Vec::new());
/// The native editor is a separate window. Wake it on vblank without also
/// requesting a desktop redraw, and keep at most one editor frame queued.
static EDITOR_MONITOR: AtomicIsize = AtomicIsize::new(0);
static EDITOR_PENDING: AtomicBool = AtomicBool::new(false);
/// The same for our small windows (quick paste, the Space preview) while something in one glides.
static PANE_MONITOR: AtomicIsize = AtomicIsize::new(0);
static PANE_PENDING: AtomicBool = AtomicBool::new(false);
/// Whose frame it is (wParam of `WM_APP_DRAW`; 0: the desktop's).
pub const EDITOR: usize = 1;
pub const PANE: usize = 2;
/// Frames asked for so far (queued or not): tells whether handling an input asked for one.
static REQUESTS: AtomicU64 = AtomicU64::new(0);

pub fn requests() -> u64 {
    REQUESTS.load(Ordering::Relaxed)
}
static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();

/// All of the next frame is made again: something other than the widgets that move by themselves
/// changed (`request_frame`, or an animation began). In frames asked for without it
/// (`request_widgets`, the frame clock) only what they moved is (`App::widget_parts`).
static FULL: AtomicBool = AtomicBool::new(true);

pub fn want_full() {
    FULL.store(true, Ordering::Release);
}

/// Whether all of this frame is made again (asked once per frame).
pub fn take_full() -> bool {
    FULL.swap(false, Ordering::AcqRel)
}

/// Post one frame request to the UI thread unless one is already queued: all of it is made again.
pub fn request_frame() {
    want_full();
    post_frame();
}

/// A frame for widgets that changed by themselves (`WidState::damage`, or an animation of one):
/// only they are made again, unless something else asks for all of it too.
pub fn request_widgets() {
    post_frame();
}

fn post_frame() {
    if STOPPED.load(Ordering::Acquire) {
        return;
    }
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    if !PENDING.swap(true, Ordering::AcqRel) {
        let h = HWND(TARGET.load(Ordering::Relaxed) as _);
        // (A full message queue takes none: left pending, no frame would ever be asked for again.)
        if unsafe { PostMessageW(Some(h), WM_APP_DRAW, WPARAM(0), LPARAM(0)) }.is_err() {
            PENDING.store(false, Ordering::Release);
        }
    }
}

/// A frame or wallpaper picture was taken from the queue: the input waiting goes first. (Posted frame
/// requests come ahead of the pointer and keys, so while an animation runs at the refresh rate
/// they would starve them: a drag would only move when the animation ends.) Some: WM_QUIT came.
///
/// Meanwhile frames can be asked for again. What handles the input may run a loop of its own that
/// lasts (Windows' drag and drop, a text box's menu): with this one still counted as waiting, none
/// were drawn until it ended, and the icon last drawn under the pointer stayed there all through
/// the drag (2026-12-23).
pub fn input_first(msg: &MSG, handle: impl Fn(&MSG)) -> Option<MSG> {
    first(msg, || {
        let mut m = MSG::default();
        unsafe { PeekMessageW(&mut m, None, 0, 0, PEEK_MESSAGE_REMOVE_TYPE(PM_REMOVE.0 | PM_QS_INPUT.0)) }.as_bool().then_some(m)
    }, handle)
}

fn first(msg: &MSG, mut input: impl FnMut() -> Option<MSG>, handle: impl Fn(&MSG)) -> Option<MSG> {
    let pending = match (msg.message, msg.wParam.0) {
        (WM_APP_LIQUID, _) => None,
        (_, EDITOR) => Some(&EDITOR_PENDING),
        (_, PANE) => Some(&PANE_PENDING),
        _ => Some(&PENDING),
    };
    if let Some(p) = pending {
        p.store(false, Ordering::Release);
    }
    // A continuous stream of mouse input must let the frame through too.
    for _ in 0..64 {
        let Some(m) = input() else { break };
        if m.message == WM_QUIT {
            return Some(m);
        }
        handle(&m);
    }
    // Windows generates timers only after posted messages. A busy screen can always have
    // the next frame queued. Give one due timer (clock, sidebar, overlay, ...) a turn.
    let mut m = MSG::default();
    if unsafe { PeekMessageW(&mut m, Some(msg.hwnd), WM_TIMER, WM_TIMER, PM_REMOVE) }.as_bool() {
        if m.message == WM_QUIT {
            return Some(m);
        }
        handle(&m);
    }
    // One asked for by that input is this one. Stop there, even if another producer
    // has already posted its next frame. WM_QUIT passes any message filter.
    if pending.is_some_and(|p| p.load(Ordering::Acquire)) {
        for _ in 0..3 {
            if !unsafe { PeekMessageW(&mut m, Some(msg.hwnd), WM_APP_DRAW, WM_APP_DRAW, PM_REMOVE) }.as_bool() {
                break;
            }
            if m.message == WM_QUIT {
                return Some(m);
            }
            if m.wParam == msg.wParam {
                break;
            }
            handle(&m);
        }
    }
    None
}

/// Between two frames while nothing paces them.
const UNPACED: std::time::Duration = std::time::Duration::from_millis(16);

/// Whether waiting for the display waits: it comes back at once, every time, while the display is
/// off (2026-12-01: the thread went round 1.5 million times a second then, and the app took most
/// of a core for as long as anything moved).
#[derive(Default)]
struct Paced {
    /// Waits in a row that were none.
    none: u32,
}

impl Paced {
    /// A wait took `d`; whether the waits pace the frames. (One in mid-refresh can be short. Two
    /// on end are not, up to 1000 Hz.)
    fn waited(&mut self, d: std::time::Duration) -> bool {
        self.none = if d < std::time::Duration::from_micros(500) { self.none.saturating_add(1) } else { 0 };
        self.none < 3
    }
}

pub fn editor_frames(monitor: isize) {
    frames_for(&EDITOR_MONITOR, monitor);
}

/// Frames for our small windows, at the pace of `monitor` (0: no more).
pub fn pane_frames(monitor: isize) {
    frames_for(&PANE_MONITOR, monitor);
}

fn frames_for(what: &AtomicIsize, monitor: isize) {
    let old = what.swap(monitor, Ordering::AcqRel);
    if monitor != 0 && old == 0 {
        if let Some(t) = THREAD.get() {
            t.unpark();
        }
    }
}

pub fn take_pane_frame() -> bool {
    PANE_PENDING.store(false, Ordering::Release);
    PANE_MONITOR.load(Ordering::Acquire) != 0
}

pub fn take_editor_frame() -> bool {
    EDITOR_PENDING.store(false, Ordering::Release);
    EDITOR_MONITOR.load(Ordering::Acquire) != 0
}

fn clock_needed() -> bool {
    ON.load(Ordering::Acquire) || EDITOR_MONITOR.load(Ordering::Acquire) != 0 || PANE_MONITOR.load(Ordering::Acquire) != 0
}

/// Screens with a dynamic refresh rate (Windows 11, laptops mostly) go at their slower one until asked:
/// their faster one for as long as something moves. (Not in Windows 10, so not linked to.)
fn boost(is: &mut bool, on: bool) {
    use windows::core::{s, w, BOOL, HRESULT};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    type Boost = unsafe extern "system" fn(BOOL) -> HRESULT;
    static BOOST: OnceLock<Option<Boost>> = OnceLock::new();
    if *is == on {
        return;
    }
    *is = on;
    let f = BOOST.get_or_init(|| unsafe {
        let p = GetProcAddress(LoadLibraryW(w!("dcomp.dll")).ok()?, s!("DCompositionBoostCompositorClock"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Boost>(p))
    });
    if let Some(f) = f {
        let _ = unsafe { f(on.into()) };
    }
}

pub fn start(target: HWND) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    let t = std::thread::Builder::new()
        .name("frame-clock".into())
        .spawn(|| {
            let mut monitor = 0;
            let mut out = output(monitor);
            let mut boosted = false;
            let mut paced = Paced::default();
            let mut looked = std::time::Instant::now();
            loop {
                while !clock_needed() || crate::seen::display_off() {
                    boost(&mut boosted, false);
                    std::thread::park();
                }
                boost(&mut boosted, true);
                // (Something can move on several at once: the pace of the fastest.)
                let on = |m: &AtomicIsize| Some(m.load(Ordering::Acquire)).filter(|m| *m != 0);
                let desktop = ON.load(Ordering::Acquire).then(|| MONITOR.load(Ordering::Relaxed));
                let wanted = fastest([on(&EDITOR_MONITOR), on(&PANE_MONITOR), desktop].into_iter().flatten()).unwrap_or(0);
                if monitor != wanted {
                    // The primary display may also be named by its handle. Reuse its DXGI
                    // output when a widget starts or stops on that same display.
                    if output_monitor(monitor) != output_monitor(wanted) {
                        out = output(wanted);
                    }
                    monitor = wanted;
                }
                let t = std::time::Instant::now();
                let ok = out.as_ref().map(|o| unsafe { o.WaitForVBlank().is_ok() }).unwrap_or(false);
                if !ok && unsafe { windows::Win32::Graphics::Dwm::DwmFlush().is_err() } {
                    std::thread::sleep(std::time::Duration::from_millis(7));
                }
                let unpaced = !paced.waited(t.elapsed());
                if unpaced {
                    std::thread::sleep(UNPACED);
                } else {
                    crate::beat::tick(rate_of(monitor));
                }
                if (!ok || unpaced) && looked.elapsed().as_secs() >= 2 {
                    looked = std::time::Instant::now();
                    out = output(monitor);
                }
                for (monitor, pending, whose) in [(&EDITOR_MONITOR, &EDITOR_PENDING, EDITOR), (&PANE_MONITOR, &PANE_PENDING, PANE)] {
                    if monitor.load(Ordering::Acquire) != 0 && !pending.swap(true, Ordering::AcqRel) {
                        let h = HWND(TARGET.load(Ordering::Relaxed) as _);
                        if unsafe { PostMessageW(Some(h), WM_APP_DRAW, WPARAM(whose), LPARAM(0)) }.is_err() {
                            pending.store(false, Ordering::Release);
                        }
                    }
                }
                // (Every one: nothing that moves is drawn less often than the screen shows it.)
                if ON.load(Ordering::Acquire) {
                    post_frame();
                }
            }
        })
        .expect("frame clock thread");
    let _ = THREAD.set(t.thread().clone());
}

/// An animation begins: frames at the refresh rate, the next one drawing everything.
pub fn set(on: bool) {
    if on {
        want_full();
    }
    switch(on);
}

/// Notify the frame clock when the display turns off or on again.
pub fn on_display_power(off: bool) {
    if !off && clock_needed() {
        if let Some(t) = THREAD.get() {
            t.unpark();
        }
    }
}

/// The display changed: its refresh rates are asked for again.
pub fn refresh_display() {
    RATES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Frames at the refresh rate of `monitor` for as long as anything moves there, whatever it is.
pub fn run(on: bool, monitor: isize) {
    MONITOR.store(monitor, Ordering::Relaxed);
    switch(on);
}

fn switch(on: bool) {
    let on = on && !STOPPED.load(Ordering::Acquire);
    let was = ON.swap(on, Ordering::AcqRel);
    if on && !was {
        if let Some(t) = THREAD.get() {
            t.unpark();
        }
    }
}

/// No more frames, for good (the app is closing).
pub fn stop() {
    STOPPED.store(true, Ordering::Release);
    editor_frames(0);
    pane_frames(0);
    ON.store(false, Ordering::Release);
}

fn monitor_hz(mon: HMONITOR) -> u32 {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of_val(&info) as u32;
        let mut mode = DEVMODEW::default();
        mode.dmSize = std::mem::size_of_val(&mode) as u16;
        if GetMonitorInfoW(mon, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            let _ = EnumDisplaySettingsW(windows::core::PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode);
        }
        mode.dmDisplayFrequency
    }
}

fn rate_of(monitor: isize) -> u32 {
    let mut rates = RATES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, hz)) = rates.iter().find(|r| r.0 == monitor) {
        return *hz;
    }
    let hz = monitor_hz(output_monitor(monitor));
    rates.push((monitor, hz));
    hz
}

/// The one of `monitors` with the highest refresh rate, the first of equals.
pub fn fastest(monitors: impl Iterator<Item = isize>) -> Option<isize> {
    let mut best: Option<(u32, isize)> = None;
    for m in monitors {
        let hz = rate_of(m);
        if best.is_none_or(|b| hz > b.0) {
            best = Some((hz, m));
        }
    }
    best.map(|b| b.1)
}

pub fn monitor_of(hwnd: HWND) -> isize {
    unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST).0 as isize }
}

fn output_monitor(monitor: isize) -> HMONITOR {
    if monitor == 0 { unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) } } else { HMONITOR(monitor as _) }
}

fn output(monitor: isize) -> Option<IDXGIOutput> {
    unsafe {
        let mon = output_monitor(monitor);
        let f: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut ai = 0;
        while let Ok(a) = f.EnumAdapters1(ai) {
            let mut oi = 0;
            while let Ok(o) = a.EnumOutputs(oi) {
                if o.GetDesc().map(|d| d.Monitor == mon).unwrap_or(false) {
                    return Some(o);
                }
                oi += 1;
            }
            ai += 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn frames_are_drawn_while_input_runs_a_loop_of_its_own() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        unsafe {
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), None, WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
            TARGET.store(h.0 as isize, Ordering::Relaxed);
            let draws = || {
                let (mut m, mut n) = (MSG::default(), 0);
                while PeekMessageW(&mut m, None, WM_APP_DRAW, WM_APP_DRAW, PM_REMOVE).as_bool() {
                    n += 1;
                }
                n
            };
            request_frame();
            let mut msg = MSG::default();
            assert!(PeekMessageW(&mut msg, None, WM_APP_DRAW, WM_APP_DRAW, PM_REMOVE).as_bool());
            // The input waiting starts a drag, which handles messages itself until it ends.
            let mut input = Some(MSG { hwnd: h, message: WM_MOUSEMOVE, ..Default::default() });
            let seen = std::cell::Cell::new(0);
            let drag = |m: &MSG| {
                if m.message == WM_MOUSEMOVE {
                    for _ in 0..3 {
                        request_frame();
                        seen.set(seen.get() + draws());
                        PENDING.store(false, Ordering::Release);
                    }
                    // The last thing it does asks for one more.
                    request_frame();
                }
            };
            assert!(first(&msg, || input.take(), drag).is_none());
            assert_eq!(seen.get(), 3, "frames drawn during the drag");
            assert_eq!(draws(), 0, "the one asked for last is drawn once");
            let _ = DestroyWindow(h);
        }
    }

    #[test]
    fn a_stream_of_input_still_allows_the_next_picture() {
        let frame = MSG { message: WM_APP_LIQUID, ..Default::default() };
        let mut mouse = (0..1000).map(|_| MSG { message: windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE, ..Default::default() });
        assert!(first(&frame, || mouse.next(), |_| {}).is_none());
        assert!((1..1000).contains(&mouse.len()));
    }

    #[test]
    fn a_stream_of_frames_cannot_starve_the_desktop_timers() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        unsafe {
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), None, WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
            assert_ne!(SetTimer(Some(h), 42, 10, None), 0);
            std::thread::sleep(Duration::from_millis(50));
            let seen = std::cell::Cell::new(false);
            // A new picture is already queued every time we finish painting the previous one.
            for _ in 0..10 {
                PostMessageW(Some(h), crate::events::WM_APP_LIQUID, WPARAM(0), LPARAM(0)).unwrap();
                let mut m = MSG::default();
                assert!(PeekMessageW(&mut m, Some(h), 0, 0, PM_REMOVE).as_bool());
                assert_eq!(m.message, crate::events::WM_APP_LIQUID);
                assert!(input_first(&m, |m| {
                    if m.message == WM_TIMER && m.wParam.0 == 42 {
                        seen.set(true);
                    }
                }).is_none());
                if seen.get() { break; }
            }
            KillTimer(Some(h), 42).unwrap();
            DestroyWindow(h).unwrap();
            assert!(seen.get(), "the clock and the overlay's focus check are both timers");
        }
    }

    #[test]
    fn the_fastest_screen_sets_the_pace() {
        *RATES.lock().unwrap() = vec![(11, 60), (12, 144), (13, 144)];
        assert_eq!(fastest([11, 12, 13].into_iter()), Some(12));
        assert_eq!(fastest([11].into_iter()), Some(11));
        assert_eq!(fastest([].into_iter()), None);
        refresh_display();
    }

    #[test]
    fn waits_that_are_none() {
        let mut p = Paced::default();
        // 144 Hz, begun in mid-refresh; a late frame; 1000 Hz.
        for us in [40, 6_944, 6_940, 300, 13_000, 120, 6_944, 1_000, 990, 1_010] {
            assert!(p.waited(Duration::from_micros(us)));
        }
        // The display is off: noticed at the third, until a wait waits again.
        assert_eq!([1, 1, 1, 2, 1].map(|us| p.waited(Duration::from_micros(us))), [true, true, false, false, false]);
        assert!(p.waited(Duration::from_micros(3_000)));
        assert!(p.waited(Duration::from_micros(1)));
    }
}
