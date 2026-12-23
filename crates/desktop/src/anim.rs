//! Frame clock for animations: while one runs, a thread waits for each vertical blank of the
//! animation's monitor and asks the UI thread for a frame. Idle
//! otherwise; input-driven frames do not need it. While the display is off that wait comes back
//! at once: the thread then keeps its own, slow time (`Paced`).

use crate::events::WM_APP_DRAW;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, PostMessageW, MSG, PEEK_MESSAGE_REMOVE_TYPE, PM_QS_INPUT, PM_REMOVE, WM_QUIT};

static ON: AtomicBool = AtomicBool::new(false);
/// The app is closing: no more frames. (Posted frames would keep the queue from ever being empty,
/// and Windows hands out WM_QUIT only then: a two-screen debug build never quit, 2026-11-24.)
static STOPPED: AtomicBool = AtomicBool::new(false);
/// A frame is posted and not drawn yet (shared with `App::invalidate`).
pub static PENDING: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// Cached refresh rate (Hz) of the primary monitor (refreshed on `WM_DISPLAYCHANGE`).
static PRIMARY_HZ: AtomicU32 = AtomicU32::new(0);
/// Fastest monitor with visible weather, or zero to use the primary monitor.
static WEATHER_MONITOR: AtomicIsize = AtomicIsize::new(0);
/// Refresh rate (Hz) of `WEATHER_MONITOR`.
static WEATHER_HZ: AtomicU32 = AtomicU32::new(0);
/// Interactive/non-widget animations are running (never throttle to a slower weather monitor).
static INTERACTIVE: AtomicBool = AtomicBool::new(false);
/// Interactive widget transitions follow the display where the user started them.
static WIDGET_MONITOR: AtomicIsize = AtomicIsize::new(0);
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
/// Only widgets moving each by itself run: 60 to 100 frames a second will do.
static EASY: AtomicBool = AtomicBool::new(false);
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

/// A frame's message `msg` was taken from the queue: the input waiting goes first. (Posted frame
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
    let pending = match msg.wParam.0 {
        EDITOR => &EDITOR_PENDING,
        PANE => &PANE_PENDING,
        _ => &PENDING,
    };
    pending.store(false, Ordering::Release);
    while let Some(m) = input() {
        if m.message == WM_QUIT {
            return Some(m);
        }
        handle(&m);
    }
    // One asked for by that input is this one: not drawn twice.
    if pending.load(Ordering::Acquire) {
        let mut m = MSG::default();
        while unsafe { PeekMessageW(&mut m, None, WM_APP_DRAW, WM_APP_DRAW, PM_REMOVE) }.as_bool() {
            if m.wParam != msg.wParam {
                handle(&m);
            }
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

pub fn start(target: HWND) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    let t = std::thread::Builder::new()
        .name("frame-clock".into())
        .spawn(|| {
            let mut monitor = 0;
            let mut out = output(monitor);
            let mut last = std::time::Instant::now();
            let mut paced = Paced::default();
            let mut looked = last;
            loop {
                while !clock_needed() || crate::seen::display_off() {
                    std::thread::park();
                }
                let wanted = {
                    let widget = WIDGET_MONITOR.load(Ordering::Relaxed);
                    let wm = WEATHER_MONITOR.load(Ordering::Relaxed);
                    let editor = EDITOR_MONITOR.load(Ordering::Acquire);
                    let pane = PANE_MONITOR.load(Ordering::Acquire);
                    if editor != 0 {
                        editor
                    } else if pane != 0 {
                        pane
                    } else if widget != 0 {
                        widget
                    } else if wm == 0 || (INTERACTIVE.load(Ordering::Relaxed) && WEATHER_HZ.load(Ordering::Relaxed) < primary_hz()) {
                        0
                    } else {
                        wm
                    }
                };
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
                // (Easy: every other one at 120 or 144 Hz, every third at 240.)
                if ON.load(Ordering::Acquire) && !(EASY.load(Ordering::Relaxed) && last.elapsed() < EASY_FRAME) {
                    last = std::time::Instant::now();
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
    run(on, Pace::Interactive);
}

/// The least time between two frames of nothing but widgets moving by themselves (every other
/// one at 120 or 144 Hz; 15.5 ms was tried and made slow zooms step at 48 Hz on 144 Hz screens).
const EASY_FRAME: std::time::Duration = std::time::Duration::from_micros(9_500);

/// Notify the frame clock when the display turns off or on again.
pub fn on_display_power(off: bool) {
    if !off && clock_needed() {
        if let Some(t) = THREAD.get() {
            t.unpark();
        }
    }
}

/// Invalidate cached monitor refresh rate after display mode changes.
pub fn refresh_display() {
    PRIMARY_HZ.store(0, Ordering::Relaxed);
}

#[derive(Debug, PartialEq)]
pub enum Pace {
    Interactive,
    Background,
    Weather,
    Widget(isize),
}

impl Pace {
    pub fn widgets(weather: bool, widget: Option<isize>) -> Self {
        match widget {
            Some(monitor) => Self::Widget(monitor),
            None if weather => Self::Weather,
            None => Self::Background,
        }
    }

    fn throttled(&self) -> bool {
        matches!(self, Self::Background)
    }
}

/// Keep frames coming while anything moves. Only background widgets may skip refreshes.
pub fn run(on: bool, pace: Pace) {
    EASY.store(pace.throttled(), Ordering::Relaxed);
    INTERACTIVE.store(pace == Pace::Interactive, Ordering::Relaxed);
    WIDGET_MONITOR.store(if let Pace::Widget(monitor) = pace { monitor } else { 0 }, Ordering::Relaxed);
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

fn primary_hz() -> u32 {
    let cached = PRIMARY_HZ.load(Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    let hz = monitor_hz(output_monitor(0)).max(60);
    PRIMARY_HZ.store(hz, Ordering::Relaxed);
    hz
}

pub fn monitor_of(hwnd: HWND) -> isize {
    unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST).0 as isize }
}

/// Sampled when widget visibility is checked, never on the drawing hot path.
pub fn display_clock(hwnd: HWND) -> (u32, isize) {
    let mon = monitor_of(hwnd);
    (monitor_hz(HMONITOR(mon as _)), mon)
}

pub fn weather_monitor(clock: (u32, isize)) {
    WEATHER_HZ.store(clock.0, Ordering::Relaxed);
    WEATHER_MONITOR.store(clock.1, Ordering::Relaxed);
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
    fn interactive_widget_follows_its_display_even_with_weather() {
        for weather in [false, true] {
            let pace = Pace::widgets(weather, Some(2));
            assert_eq!(pace, Pace::Widget(2));
            assert!(!pace.throttled());
        }
        assert!(Pace::widgets(false, None).throttled());
        assert_eq!(Pace::widgets(true, None), Pace::Weather);
        assert!(!Pace::widgets(true, None).throttled());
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
