//! Per-day foreground app totals, sampled only while a screen-time widget exists.

use super::{
    data::{self, post_widget, Got},
    gfx::Face,
    size_of, Look,
};
use crate::app::App;
use deskboxes_core::{cal, persist, Rect, Widget};
use deskboxes_render::{self as r, Dc};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, RemoteDesktop::*, SystemInformation::GetTickCount64, Threading::*};
use windows::Win32::UI::{
    Accessibility::*,
    Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    WindowsAndMessaging::*,
};

const IDLE_MS: u64 = 120_000;
const DAY_MS: u64 = 86_400_000;
/// How often the times are written (and once more as it stops): each time is a flush to the disk.
const SAVE_S: u64 = 30;

#[derive(Clone, Copy)]
struct Sample {
    tick: u64,
    input: u64,
    day: i64,
    day_ms: u64,
    active: bool,
}

impl Sample {
    fn now(active: bool) -> Self {
        let local = data::now_in("");
        let mut input = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let ok = unsafe { GetLastInputInfo(&mut input) }.as_bool();
        let tick = unsafe { GetTickCount64() };
        let idle = (tick as u32).wrapping_sub(input.dwTime);
        Self {
            tick,
            input: tick.saturating_sub(u64::from(idle)),
            day: local.day(),
            day_ms: u64::from((local.h * 3600 + local.mi * 60 + local.s) * 1000 + local.ms),
            active: active && ok,
        }
    }
}

/// Split the elapsed active periods at the idle deadline and at local midnight.
fn elapsed(from: Sample, to: Sample) -> [(i64, u64); 2] {
    let empty = [(from.day, 0), (to.day, 0)];
    let span = to.tick.saturating_sub(from.tick);
    if !from.active || !to.active || span == 0 || span > 3_000 {
        return empty;
    }
    let split = if to.day == from.day {
        to.tick
    } else if to.day == from.day + 1 && from.day_ms + span >= DAY_MS && to.day_ms <= span {
        to.tick - to.day_ms
    } else {
        return empty;
    };
    let active = |lo: u64, hi: u64| {
        let old_end = from.input.saturating_add(IDLE_MS).min(hi);
        let old = old_end.saturating_sub(lo);
        let resumed = if to.input > from.tick { hi.saturating_sub(lo.max(old_end).max(to.input)) } else { 0 };
        old + resumed
    };
    [(from.day, active(from.tick, split)), (to.day, active(split, to.tick))]
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct AppTotal {
    name: String,
    millis: u64,
}

type Apps = BTreeMap<String, AppTotal>;
type History = BTreeMap<String, Apps>;

#[derive(Default, PartialEq)]
pub(crate) struct Snapshot {
    today: u64,
    top: Vec<AppTotal>,
    days: [u64; 7],
    message: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct State {
    gen: u64,
    stop: Option<mpsc::Sender<()>>,
    // The old worker writes its final tally before a restarted worker reads the file again.
    writer: Option<Arc<Mutex<()>>>,
    snapshot: Option<Snapshot>,
}

impl State {
    pub(super) fn watch(&mut self, present: bool, path: &Path) {
        if present && self.stop.is_none() {
            self.gen += 1;
            let gen = self.gen;
            let path = path.with_file_name("screentime.json");
            let writer = self.writer.get_or_insert_with(Default::default).clone();
            let (send, receive) = mpsc::channel();
            self.stop = Some(send);
            std::thread::spawn(move || {
                let _guard = writer.lock().unwrap_or_else(|e| e.into_inner());
                if !matches!(receive.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
                    track(gen, &path, receive);
                }
            });
        } else if !present && self.stop.take().is_some() {
            self.gen += 1;
            self.snapshot = None;
        }
    }

    /// At exit, after `watch(false, ..)`: wait (at most `limit`) for the worker's last write, so
    /// the time since its last save is kept. (It holds `writer` while it runs, and sees the stop
    /// within a quarter second.)
    pub(super) fn wait_written(&self, limit: Duration) {
        let Some(writer) = &self.writer else { return };
        let until = Instant::now() + limit;
        while Instant::now() < until {
            if writer.try_lock().is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        log::warn!("screen time: its last write did not finish in {} ms", limit.as_millis());
    }

    pub(super) fn got(&mut self, gen: u64, snapshot: Snapshot) -> bool {
        if gen != self.gen || self.snapshot.as_ref() == Some(&snapshot) { return false; }
        self.snapshot = Some(snapshot);
        true
    }
}

fn date(day: i64) -> String {
    let (y, m, d) = cal::date(day);
    cal::fmt_date(y, m, d)
}

fn prune(history: &mut History, today: i64) {
    let (first, last) = (date(today - 6), date(today));
    history.retain(|day, _| day >= &first && day <= &last);
}

/// A time as exactly as it is shown (`duration`): the widget is drawn again only when that changes.
fn as_shown(ms: u64) -> u64 {
    let unit = if ms < 60_000 { 1000 } else { 60_000 };
    ms / unit * unit
}

fn snapshot(history: &History, today: i64, message: Option<&'static str>) -> Snapshot {
    let days = std::array::from_fn(|i| {
        as_shown(history.get(&date(today - 6 + i as i64)).map_or(0, |apps| apps.values().fold(0u64, |sum, a| sum.saturating_add(a.millis))))
    });
    let mut top: Vec<_> = history.get(&date(today)).into_iter().flat_map(|apps| apps.values().cloned()).collect();
    top.sort_by(|a, b| b.millis.cmp(&a.millis).then_with(|| a.name.cmp(&b.name)));
    top.truncate(8);
    top.iter_mut().for_each(|a| a.millis = as_shown(a.millis));
    Snapshot { today: days[6], top, days, message }
}

fn process_path(pid: u32) -> Option<String> {
    let mut path = vec![0u16; 32_768];
    let mut size = path.len() as u32;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut size);
        let _ = CloseHandle(process);
        result.ok()?;
    }
    Some(String::from_utf16_lossy(&path[..size as usize]))
}

fn friendly_name(path: &str) -> Option<String> {
    let file = HSTRING::from(path);
    let len = unsafe { GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None) };
    if len == 0 || len > 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u32; (len as usize).div_ceil(4)];
    let buffer = buf.as_mut_ptr().cast();
    let mut ptr = std::ptr::null_mut();
    let mut size = 0;
    unsafe {
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, len, buffer).ok()?;
        let mut translations = vec![(0x0409, 0x04b0), (0x0409, 0x04e4)];
        if VerQueryValueW(buffer, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut size).as_bool() && !ptr.is_null() {
            let entries = std::slice::from_raw_parts(ptr.cast::<u16>(), (size / 2) as usize);
            translations.splice(..0, entries.chunks_exact(2).map(|p| (p[0], p[1])));
        }
        for (language, page) in translations {
            for field in ["FileDescription", "ProductName"] {
                let block = HSTRING::from(format!("\\StringFileInfo\\{language:04x}{page:04x}\\{field}"));
                if VerQueryValueW(buffer, PCWSTR(block.as_ptr()), &mut ptr, &mut size).as_bool() && !ptr.is_null() && size > 1 {
                    let text = std::slice::from_raw_parts(ptr.cast::<u16>(), (size - 1) as usize);
                    let text = String::from_utf16_lossy(text);
                    if !text.trim().is_empty() {
                        return Some(text.trim().to_owned());
                    }
                }
            }
        }
    }
    None
}

fn unlocked() -> bool {
    unsafe {
        let mut ptr = PWSTR::null();
        let mut size = 0;
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut ptr, &mut size).is_err() || ptr.is_null() {
            return false;
        }
        let active = size as usize >= std::mem::size_of::<WTSINFOEXW>() && {
            let info = &*ptr.0.cast::<WTSINFOEXW>();
            info.Level == 1
                && info.Data.WTSInfoExLevel1.SessionState == WTSActive
                && info.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK as i32
        };
        WTSFreeMemory(ptr.0.cast());
        active
    }
}

thread_local! {
    static FOREGROUND: Cell<Option<HWND>> = const { Cell::new(None) };
    static SESSION_CHANGED: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn foreground(_: HWINEVENTHOOK, _: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    FOREGROUND.set(Some(hwnd));
}

const SESSION_CLASS: PCWSTR = w!("DeskboxesScreenTime");

unsafe extern "system" fn session_message(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if message == WM_WTSSESSION_CHANGE {
        SESSION_CHANGED.set(true);
        LRESULT(0)
    } else {
        unsafe { DefWindowProcW(hwnd, message, wp, lp) }
    }
}

struct SessionWindow(HWND, HINSTANCE);

impl SessionWindow {
    fn create() -> Option<Self> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None).ok()?.0);
            let class = WNDCLASSW { hInstance: instance, lpszClassName: SESSION_CLASS, lpfnWndProc: Some(session_message), ..Default::default() };
            if RegisterClassW(&class) == 0 {
                return None;
            }
            match CreateWindowExW(WINDOW_EX_STYLE(0), SESSION_CLASS, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None) {
                Ok(hwnd) => Some(Self(hwnd, instance)),
                Err(_) => {
                    let _ = UnregisterClassW(SESSION_CLASS, Some(instance));
                    None
                }
            }
        }
    }
}

impl Drop for SessionWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = WTSUnRegisterSessionNotification(self.0);
            let _ = DestroyWindow(self.0);
            let _ = UnregisterClassW(SESSION_CLASS, Some(self.1));
        }
    }
}

fn track(gen: u64, path: &Path, stop: mpsc::Receiver<()>) {
    let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
    if hook.is_invalid() {
        post_widget(Got::Screentime(gen, Snapshot { message: Some("wScreenUnavailable"), ..Snapshot::default() }));
        return;
    }
    let window = SessionWindow::create();
    let use_notifications = window.as_ref().is_some_and(|w| unsafe { WTSRegisterSessionNotification(w.0, NOTIFY_FOR_THIS_SESSION).is_ok() });
    let mut active = unlocked();
    let mut hwnd = unsafe { GetForegroundWindow() };
    let mut history: History = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut apps = BTreeMap::new();
    let mut previous = Sample::now(active);
    let mut previous_window = HWND::default();
    let mut previous_pid = 0;
    let mut previous_app: Option<(String, String)> = None;
    let before = history.len();
    prune(&mut history, previous.day);
    let mut dirty = before != history.len();
    let mut message = None;
    post_widget(Got::Screentime(gen, snapshot(&history, previous.day, message)));
    let (mut shown, mut saved) = (Instant::now(), Instant::now());
    let mut msg = MSG::default();

    while matches!(stop.recv_timeout(Duration::from_millis(250)), Err(mpsc::RecvTimeoutError::Timeout)) {
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
        }
        let session_changed = SESSION_CHANGED.replace(false);
        if session_changed || !use_notifications {
            active = unlocked();
            hwnd = unsafe { GetForegroundWindow() };
        } else if let Some(next) = FOREGROUND.take() {
            hwnd = next;
        }
        let sample = Sample::now(active);
        if !session_changed {
            if let Some((path, name)) = &previous_app {
                for (day, millis) in elapsed(previous, sample).into_iter().filter(|(_, millis)| *millis != 0) {
                    let total =
                        history.entry(date(day)).or_default().entry(path.clone()).or_insert_with(|| AppTotal { name: name.clone(), millis: 0 });
                    total.millis = total.millis.saturating_add(millis);
                    dirty = true;
                }
            }
        } else {
            FOREGROUND.set(None);
        }
        if sample.day != previous.day {
            prune(&mut history, sample.day);
            dirty = true;
        }
        previous = sample;
        let mut pid = 0;
        if sample.active {
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        }
        if previous_window != hwnd || previous_pid != pid {
            previous_app = app_identity(pid, &mut apps);
            previous_window = hwnd;
            previous_pid = pid;
        }
        if saved.elapsed() >= Duration::from_secs(SAVE_S) {
            if dirty {
                dirty = !store(path, &history);
                message = dirty.then_some("wScreenSaveFailed");
            }
            saved = Instant::now();
        }
        if shown.elapsed() >= Duration::from_secs(2) {
            post_widget(Got::Screentime(gen, snapshot(&history, sample.day, message)));
            shown = Instant::now();
        }
    }
    unsafe {
        let _ = UnhookWinEvent(hook);
    }
    if dirty {
        store(path, &history);
    }
}

fn app_identity(pid: u32, names: &mut BTreeMap<String, String>) -> Option<(String, String)> {
    if pid == 0 {
        return None;
    }
    let path = process_path(pid)?;
    let name = names
        .entry(path.clone())
        .or_insert_with(|| friendly_name(&path).unwrap_or_else(|| Path::new(&path).file_stem().unwrap_or_default().to_string_lossy().into_owned()));
    Some((path, name.clone()))
}

fn store(path: &Path, history: &History) -> bool {
    serde_json::to_vec(history).ok().is_some_and(|bytes| persist::write_atomic(path, &bytes).is_ok())
}

fn duration(ms: u64) -> String {
    let mins = ms / 60_000;
    match mins {
        0 => format!("{} s", ms / 1000),
        1..=59 => format!("{mins} min"),
        _ => format!("{} h {:02} min", mins / 60, mins % 60),
    }
}

impl App {
    pub(super) fn paint_screentime(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let small = size_of(w) == "s";
        let medium = size_of(w) == "m";
        let width = rc.w - 24.0;
        let heading = if small { "wScreenToday" } else { "wScreentime" };
        self.widget_heading(dc, heading, "\u{E917}", if medium { rc.w / 2.0 } else { rc.w - 12.0 }, look)?;
        let Some(snapshot) = &self.wid.screentime.snapshot else {
            return self.widget_empty(dc, "\u{E917}", "wLoading", rc, look);
        };
        if snapshot.message == Some("wScreenUnavailable") {
            return self.widget_empty(dc, "\u{E917}", "wScreenUnavailable", rc, look);
        }

        // Medium puts the week beside today's total. Large has room for a full-width plot.
        let total_width = if medium { rc.w / 2.0 - 20.0 } else { width };
        let total = duration(snapshot.today);
        let size = if small { 21.0 } else { 26.0 };
        let size = size * (total_width / self.text_width(&total, Face::Display, size, 600)).min(1.0);
        let baseline = if small { 55.0 } else { 62.0 };
        self.text(dc, &total, Face::Display, size, 600, 12.0, baseline, 0.0, total_width, look.fg)?;
        if !small {
            let today = self.widget_label("wScreenToday");
            if medium {
                self.text(dc, today, Face::Text, 12.0, 500, 12.0, 81.0, 0.0, total_width, look.fg2)?;
            } else {
                self.text(dc, today, Face::Text, 13.0, 500, rc.w - 12.0, baseline, 1.0, width * 0.4, look.fg2)?;
            }
            let at = if medium {
                Rect::new(rc.w / 2.0 + 5.0, 13.0, rc.w / 2.0 - 17.0, 69.0)
            } else {
                Rect::new(12.0, rc.h - 84.0, width, 72.0)
            };
            self.screen_week(dc, at, &snapshot.days, look)?;
        }
        let mut start = if small { 63.0 } else if medium { 94.0 } else { 75.0 };
        let end = if small || medium { rc.h - 8.0 } else { rc.h - 94.0 };
        if let Some(key) = snapshot.message.or(snapshot.top.is_empty().then_some("wScreenEmpty")) {
            self.widget_copy_lines(dc, key, Rect::new(12.0, start, width, 30.0), look)?;
            start += 32.0;
        }
        let entries = if small { 2 } else if medium { 3 } else { 6 };
        let step = ((end - start) / entries as f32).clamp(25.0, 37.0);
        for (i, app) in snapshot.top.iter().take(entries).enumerate() {
            let y = start + i as f32 * step;
            if y + 22.0 > end {
                break;
            }
            let spent = duration(app.millis);
            let spent_width = self.text_width(&spent, Face::Text, 11.5, 500).ceil() + 1.0;
            self.text(dc, &app.name, Face::Text, if small { 12.0 } else { 13.0 }, 500, 12.0, y + 12.0, 0.0, width - spent_width - 8.0, look.fg)?;
            self.text(dc, &spent, Face::Text, 11.5, 500, rc.w - 12.0, y + 12.0, 1.0, spent_width, look.fg2)?;
            super::widget_bar(dc, Rect::new(12.0, y + 17.0, width, 5.0), app.millis as f32 / snapshot.today.max(1) as f32, look.accent, look)?;
        }
        Ok(())
    }

    fn screen_week(&self, dc: &Dc, at: Rect, days: &[u64; 7], look: &Look) -> r::R<()> {
        self.text(dc, self.widget_label("wScreenWeek"), Face::Text, 11.5, 500, at.x, at.y + 11.0, 0.0, at.w, look.fg2)?;
        let peak = days.iter().copied().max().unwrap_or(0).max(1);
        let slot = at.w / 7.0;
        let width = (slot * 0.58).min(23.0);
        let day = data::now_in("").day();
        for (i, &ms) in days.iter().enumerate() {
            let x = at.x + (i as f32 + 0.5) * slot;
            let bar = Rect::new(x - width / 2.0, at.y + 18.0, width, at.h - 34.0);
            let height = bar.h * (ms as f32 / peak as f32);
            let color = if i == 6 { look.accent } else { super::gfx::alpha(look.accent, 0.58) };
            r::fill_round(dc, super::rf(bar), 4.0, super::gfx::alpha(look.line, 0.55))?;
            if height > 0.5 {
                r::fill_round(dc, r::rect(bar.x, bar.bottom() - height, width, height), 4.0f32.min(height / 2.0), color)?;
            }
            let (y, m, d) = cal::date(day - 6 + i as i64);
            let name = data::day_name(cal::weekday(y, m, d), true);
            self.text(dc, &name, Face::Small, 10.0, 500, x, at.bottom(), 0.5, slot, if i == 6 { look.accent } else { look.fg2 })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_midnight_and_keeps_seven_dates() {
        let today = cal::days(2026, 1, 1);
        let from = Sample { tick: 1000, input: 900, day: today, day_ms: DAY_MS - 100, active: true };
        let to = Sample { tick: 1250, day: today + 1, day_ms: 150, ..from };
        assert_eq!(elapsed(from, to), [(today, 100), (today + 1, 150)]);
        let mut history: History = (today - 8..=today + 1).map(|d| (date(d), Apps::new())).collect();
        prune(&mut history, today + 1);
        assert_eq!(history.len(), 7);
        assert_eq!(history.first_key_value().unwrap().0, &date(today - 5));
    }

    #[test]
    fn drawn_again_only_when_a_time_shown_changes() {
        let (mut state, mut frames) = (State::default(), 0);
        for s in 0..30 * 30 {
            // (Ten minutes in, then half an hour, told every two seconds: two programs by turns.)
            let apps = [("a", 600_000 + s * 2_000 / 2), ("b", 540_000 + s * 2_000 / 2)].map(|(n, ms)| (n.to_string(), AppTotal { name: n.into(), millis: ms }));
            let history = History::from([(date(50), Apps::from(apps))]);
            let told = snapshot(&history, 50, None);
            assert_eq!((duration(told.today), told.top[0].name.as_str()), (duration(1_140_000 + s * 2_000), "a"));
            frames += state.got(0, told) as u32;
        }
        assert!(frames <= 62, "{frames} frames in half an hour");
    }

    #[test]
    fn caps_at_idle_cutoff_and_resumes_after_input() {
        let from = Sample { tick: 120_950, input: 1000, day: 50, day_ms: 1000, active: true };
        let to = Sample { tick: 121_200, day_ms: 1250, ..from };
        let total = |sample| elapsed(from, sample).iter().map(|(_, ms)| ms).sum::<u64>();
        assert_eq!(total(to), 50);
        assert_eq!(total(Sample { input: 121_100, ..to }), 150);
        assert_eq!(total(Sample { active: false, ..to }), 0);
        assert_eq!(total(Sample { tick: 200_000, ..to }), 0);
    }

    #[test]
    fn fuzz_history_file() {
        let today = 20_800;
        let seed = format!(r#"{{"{}":{{"c:\\a.exe":{{"name":"A","millis":5000}}}},"{}":{{"b":{{"name":"B","millis":1}}}}}}"#, date(today), date(today - 3));
        deskboxes_fuzz::Fuzz::json("history_file").seed(seed).words(&["millis", "name"]).run(|b| {
            let Ok(mut h) = serde_json::from_slice::<History>(b) else { return };
            prune(&mut h, today);
            assert!(h.len() <= 7, "{} days kept", h.len());
            let s = snapshot(&h, today, None);
            assert!(s.top.len() <= 8);
            duration(s.today);
        });
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/screentime.rs"));
