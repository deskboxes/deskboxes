//! Per-day foreground app totals, sampled only while a screen-time widget exists.

use super::{
    data::{self, post_widget, Got},
    icons, size_of,
    win::{self, Type, EDGE, HEADER},
    Look,
};
use crate::app::App;
use deskboxes_core::{cal, persist, Rect, Widget};
use super::gfx::{alpha, Face};
use deskboxes_render::{self as r, rgba, Dc};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, PROPERTYKEY, WPARAM};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, RemoteDesktop::*, SystemInformation::GetTickCount64, Threading::*};
use windows::Win32::UI::{
    Accessibility::*,
    Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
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
    /// Its icon (only of those that are shown).
    #[serde(skip)]
    app: Option<Shown>,
}

/// (Two are the same as long as the names and times are.)
#[derive(Clone)]
struct Shown(Arc<super::clip::AppInfo>);

impl PartialEq for Shown {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Shown")
    }
}

type Apps = BTreeMap<String, AppTotal>;
type History = BTreeMap<String, Apps>;

#[derive(Default, PartialEq)]
pub(crate) struct Snapshot {
    today: u64,
    top: Vec<AppTotal>,
    days: [u64; 7],
    /// Of each of those days: today's first three apps, and all others.
    parts: [[u64; 4]; 7],
    message: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct State {
    gen: u64,
    stop: Option<mpsc::Sender<()>>,
    // The old worker writes its final tally before a restarted worker reads the file again.
    writer: Option<Arc<Mutex<()>>>,
    snapshot: Option<Snapshot>,
    /// In color, and in gray.
    icons: std::cell::RefCell<std::collections::HashMap<(String, bool), r::Bitmap>>,
}

impl State {
    pub(super) fn forget_device(&mut self) { self.icons.get_mut().clear(); }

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

fn snapshot(history: &History, today: i64, message: Option<&'static str>, icons: bool) -> Snapshot {
    let days = std::array::from_fn(|i| {
        as_shown(history.get(&date(today - 6 + i as i64)).map_or(0, |apps| apps.values().fold(0u64, |sum, a| sum.saturating_add(a.millis))))
    });
    let mut top: Vec<_> = history.get(&date(today)).into_iter().flatten().map(|(path, a)| (path, a.clone())).collect();
    top.sort_by(|(_, a), (_, b)| b.millis.cmp(&a.millis).then_with(|| a.name.cmp(&b.name)));
    top.truncate(8);
    let parts = std::array::from_fn(|i| {
        let mut of = [0; 4];
        for (path, a) in history.get(&date(today - 6 + i as i64)).into_iter().flatten() {
            let k = top.iter().take(3).position(|t| t.0 == path).unwrap_or(3);
            of[k] = as_shown(a.millis).saturating_add(of[k]);
        }
        of
    });
    let top = top.into_iter().map(|(path, a)| AppTotal { millis: as_shown(a.millis), app: icons.then(|| Shown(super::clip::app_info_at(path, Some(&a.name), 48))), name: a.name }).collect();
    Snapshot { today: days[6], top, days, parts, message }
}

pub(super) fn process_path(pid: u32) -> Option<String> {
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

pub(super) fn friendly_name(path: &str) -> Option<String> {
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

/// Until the first successful read, history holds only this worker's new time. Never publish
/// that partial tally over a file we haven't read; recover and merge it at a later checkpoint.
struct Totals {
    history: History,
    dirty: bool,
    base_unknown: bool,
}

fn read_history(path: &Path) -> std::io::Result<History> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(History::new()),
        Err(e) => return Err(e),
    };
    serde_json::from_slice(&bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

impl Totals {
    fn open(path: &Path, today: i64) -> Self {
        let (mut history, base_unknown) = match read_history(path) {
            Ok(history) => (history, false),
            Err(_) => (History::new(), true),
        };
        let before = history.len();
        prune(&mut history, today);
        let dirty = before != history.len();
        Self { history, dirty, base_unknown }
    }

    fn add(&mut self, app: &(String, String), previous: Sample, sample: Sample) {
        self.dirty |= record(&mut self.history, app, previous, sample);
    }

    fn next_day(&mut self, today: i64) {
        prune(&mut self.history, today);
        self.dirty = true;
    }

    fn flush(&mut self, path: &Path, today: i64) -> bool {
        if self.base_unknown {
            let Ok(saved) = read_history(path) else { return false };
            for (day, apps) in saved {
                let into = self.history.entry(day).or_default();
                for (id, earlier) in apps {
                    into.entry(id).and_modify(|new| {
                        new.millis = new.millis.saturating_add(earlier.millis);
                    }).or_insert(earlier);
                }
            }
            let before = self.history.len();
            prune(&mut self.history, today);
            self.dirty |= before != self.history.len();
            // The complete history is now in memory, even if the write below fails. A retry
            // must publish that same history, not add the stored times a second time.
            self.base_unknown = false;
        }
        if self.dirty {
            self.dirty = !store(path, &self.history);
        }
        !self.dirty
    }
}

fn acquire_hook<T>(
    mut install: impl FnMut() -> Option<T>,
    unavailable: impl FnOnce(),
    mut wait: impl FnMut(Duration) -> bool,
) -> Option<T> {
    if let Some(hook) = install() { return Some(hook); }
    unavailable();
    // A temporary registration failure must not disable tracking until the widget is re-added.
    // Wait on the worker's stop channel: disabling the last widget cancels even a long backoff.
    let mut delay = Duration::from_secs(2);
    while wait(delay) {
        if let Some(hook) = install() { return Some(hook); }
        delay = (delay * 2).min(Duration::from_secs(60));
    }
    None
}

fn track(gen: u64, path: &Path, stop: mpsc::Receiver<()>) {
    // (For the icons of the apps.)
    let _com = deskboxes_shell::com_mta();
    let Some(hook) = acquire_hook(
        || {
            let h = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
            (!h.is_invalid()).then_some(h)
        },
        || post_widget(Got::Screentime(gen, Snapshot { message: Some("wScreenUnavailable"), ..Snapshot::default() })),
        |delay| matches!(stop.recv_timeout(delay), Err(mpsc::RecvTimeoutError::Timeout)),
    ) else { return };
    let window = SessionWindow::create();
    let use_notifications = window.as_ref().is_some_and(|w| unsafe { WTSRegisterSessionNotification(w.0, NOTIFY_FOR_THIS_SESSION).is_ok() });
    let mut active = unlocked();
    let mut hwnd = unsafe { GetForegroundWindow() };
    let mut apps = BTreeMap::new();
    let mut previous = Sample::now(active);
    let mut previous_window = HWND::default();
    let mut previous_pid = 0;
    let mut retry = false;
    let mut previous_app: Option<(String, String)> = None;
    let mut totals = Totals::open(path, previous.day);
    let mut message = totals.base_unknown.then_some("wScreenUnavailable");
    post_widget(Got::Screentime(gen, snapshot(&totals.history, previous.day, message, true)));
    let (mut shown, mut saved) = (Instant::now(), crate::beat::now());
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
        let mut pid = 0;
        if sample.active {
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        }
        let changed = previous_window != hwnd || previous_pid != pid;
        if session_changed {
            FOREGROUND.set(None);
        } else {
            if retry && !changed {
                if let Some(app) = web_app(hwnd, &mut apps) {
                    previous_app = Some(app);
                }
                retry = false;
            }
            if let Some(app) = &previous_app {
                totals.add(app, previous, sample);
            }
        }
        if sample.day != previous.day {
            totals.next_day(sample.day);
        }
        previous = sample;
        if changed {
            previous_app = app_identity(hwnd, pid, &mut apps);
            // Chromium can set the taskbar ID just after showing a window. Check again before
            // charging the first interval to the browser. No continuous polling of the shell.
            retry = pid != 0 && !previous_app.as_ref().is_some_and(|(key, _)| key.starts_with(WEB_APP_PREFIX));
            previous_window = hwnd;
            previous_pid = pid;
        }
        if saved.elapsed() >= Duration::from_secs(SAVE_S) {
            let ok = totals.flush(path, sample.day);
            message = (!ok).then_some(if totals.base_unknown { "wScreenUnavailable" } else { "wScreenSaveFailed" });
            saved = Instant::now();
        }
        if shown.elapsed() >= Duration::from_secs(2) {
            post_widget(Got::Screentime(gen, snapshot(&totals.history, sample.day, message, true)));
            shown = Instant::now();
        }
    }
    unsafe {
        let _ = UnhookWinEvent(hook);
    }
    if !totals.flush(path, previous.day) && totals.dirty {
        log::warn!("screen time: the last checkpoint could not be saved; existing history was not replaced");
    }
}

fn record(history: &mut History, (key, name): &(String, String), from: Sample, to: Sample) -> bool {
    let mut dirty = false;
    for (day, millis) in elapsed(from, to).into_iter().filter(|(_, millis)| *millis != 0) {
        let total = history.entry(date(day)).or_default().entry(key.clone()).or_insert_with(|| AppTotal { name: name.clone(), millis: 0, app: None });
        total.millis = total.millis.saturating_add(millis);
        dirty = true;
    }
    dirty
}

const WEB_APP_PREFIX: &str = r"shell:AppsFolder\";

// System.AppUserModel.ID and System.AppUserModel.RelaunchDisplayNameResource.
const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5,
};
const APP_NAME: PROPERTYKEY = PROPERTYKEY { pid: 4, ..APP_ID };

/// Chromium shares a process between the browser and its installed apps. The window's taskbar
/// ID matches its Start menu entry, even when the relaunch command is missing. Keep it intact:
/// Chromium can shorten the app component to make room for a profile suffix.
fn web_app(hwnd: HWND, names: &mut BTreeMap<String, String>) -> Option<(String, String)> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd) }.ok()?;
    let id = unsafe { store.GetValue(&APP_ID) }.ok()?.to_string();
    let app = id.split_once("._crx_")?.1.split('.').next()?;
    if app.is_empty() || !app.bytes().all(|b| matches!(b, b'a'..=b'p')) || id.contains(['\\', '/', ':']) {
        return None;
    }
    // A shell parsing name doubles as the history key and the icon source, including after a restart.
    let path = format!("{WEB_APP_PREFIX}{id}");
    if let Some(name) = names.get(&path) {
        return Some((path, name.clone()));
    }
    let name = super::media::start_menu_name(&id).or_else(|| {
        let text = unsafe { store.GetValue(&APP_NAME) }.ok()?.to_string();
        let text = text.trim();
        (!text.is_empty() && !text.starts_with('@')).then(|| text.to_owned())
    })?;
    names.insert(path.clone(), name.clone());
    Some((path, name))
}

fn app_identity(hwnd: HWND, pid: u32, names: &mut BTreeMap<String, String>) -> Option<(String, String)> {
    if pid == 0 {
        return None;
    }
    if let Some(app) = web_app(hwnd, names) {
        return Some(app);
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

/// The same where there is little room: "1 h 58 m".
fn brief(ms: u64) -> String {
    match ms / 60_000 {
        0 => format!("{} s", ms / 1000),
        m @ 1..=59 => format!("{m} m"),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{} h {} m", m / 60, m % 60),
    }
}

/// The color of the app in place `i` of today's (3: all others).
fn app_color(i: usize, look: &Look) -> r::Color {
    use super::glass::{color, BLUE, ORANGE, TEAL};
    if look.mono {
        return alpha(look.fg, [0.95, 0.68, 0.46, 0.26][i] * look.fg.a);
    }
    match i {
        0 => color(BLUE, look.light),
        1 => color(TEAL, look.light),
        2 => color(ORANGE, look.light),
        _ => alpha(look.fg, 0.26 * look.fg.a),
    }
}

impl App {
    pub(super) fn paint_screentime(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let (small, medium) = (size_of(w) == "s", size_of(w) == "m");
        if let Some(s) = self.wid.screentime.snapshot.as_ref().filter(|s| look.glass && s.message != Some("wScreenUnavailable")) {
            return self.glass_screentime(dc, w, rc, s, look);
        }
        // (The week beside today's time on the medium one, with its name in the header.)
        let half = rc.w / 2.0 + 8.0;
        self.win_header(dc, &icons::CLOCK, self.widget_label("wScreentime"), if medium { half - 8.0 } else { rc.w - EDGE }, look)?;
        let Some(snapshot) = &self.wid.screentime.snapshot else {
            return self.widget_empty(dc, &icons::CLOCK, "wLoading", rc, look);
        };
        if snapshot.message == Some("wScreenUnavailable") {
            return self.widget_empty(dc, &icons::CLOCK, "wScreenUnavailable", rc, look);
        }

        let at = win::content(rc);
        let total = duration(snapshot.today);
        let room = if medium { half - at.x - 8.0 } else { at.w };
        let big = if !small && !medium && self.win_width(&total, Type::Title) <= room { Type::Title } else { Type::Subtitle };
        let cy = at.y + 16.0;
        let wide = self.win_text(dc, &total, big, at.x, cy, 0.0, room, look.fg)?;
        let today = self.widget_label("wScreenToday");
        // The programs from here on, down to there.
        let (top, end, rows) = if small {
            let left = at.w - wide - 6.0;
            if self.win_width(today, Type::Caption) <= left {
                self.win_text(dc, today, Type::Caption, at.right(), cy + 2.0, 1.0, left, look.fg2)?;
            }
            (at.y + 36.0, at.bottom(), 2)
        } else if medium {
            let left = room - wide - 8.0;
            if self.win_width(today, Type::Caption) <= left {
                self.win_text(dc, today, Type::Caption, at.x + wide + 8.0, cy + 2.0, 0.0, left, look.fg2)?;
            }
            self.win_text(dc, self.widget_label("wScreenWeek"), Type::Caption, half, HEADER / 2.0, 0.0, rc.w - EDGE - half, look.fg2)?;
            self.screen_week(dc, Rect::new(half, at.y, rc.w - EDGE - half, at.h), &snapshot.days, look)?;
            (at.y + 36.0, at.bottom(), 3)
        } else {
            self.win_text(dc, today, Type::Caption, at.x + wide + 8.0, cy + 4.0, 0.0, at.w - wide - 8.0, look.fg2)?;
            self.win_text(dc, self.widget_label("wScreenWeek"), Type::Caption, at.x, at.bottom() - 88.0, 0.0, at.w, look.fg2)?;
            self.screen_week(dc, Rect::new(at.x, at.bottom() - 74.0, at.w, 74.0), &snapshot.days, look)?;
            (at.y + 40.0, at.bottom() - 104.0, 5)
        };
        let step = (end - top) / rows as f32;
        let mut y = top;
        if let Some(key) = snapshot.message.or(snapshot.top.is_empty().then_some("wScreenEmpty")) {
            self.win_lines(dc, self.widget_label(key), at.x, y + 16.0, at.w, 2, look.fg2)?;
            y += 36.0;
        }
        for app in snapshot.top.iter().take(rows) {
            if y + step > end + 1.0 {
                break;
            }
            let spent = duration(app.millis);
            let spent_w = self.win_width(&spent, Type::Caption).ceil() + 1.0;
            let (cy, part) = (y + step / 2.0, app.millis as f32 / snapshot.today.max(1) as f32);
            if medium {
                // (Beside the week there is room for the name and the time.)
                self.win_text(dc, &app.name, Type::Caption, at.x, cy, 0.0, room - spent_w - 8.0, look.fg)?;
                self.win_text(dc, &spent, Type::Caption, at.x + room, cy, 1.0, spent_w, look.fg2)?;
            } else if small {
                self.win_text(dc, &app.name, Type::Caption, at.x, cy - 4.0, 0.0, at.w - spent_w - 8.0, look.fg)?;
                self.win_text(dc, &spent, Type::Caption, at.right(), cy - 4.0, 1.0, spent_w, look.fg2)?;
                self.win_bar(dc, at.x, cy + 9.0, at.w, part, look.accent, look)?;
            } else {
                // The name, its bar and the time beside each other.
                let (x0, x1) = (at.x + 124.0, at.right() - 72.0);
                self.win_text(dc, &app.name, Type::Body, at.x, cy, 0.0, x0 - at.x - 12.0, look.fg)?;
                self.win_bar(dc, x0, cy, x1 - x0, part, look.accent, look)?;
                self.win_text(dc, &spent, Type::Caption, at.right(), cy, 1.0, spent_w, look.fg2)?;
            }
            y += step;
        }
        Ok(())
    }

    /// On glass: the day's time, large and thin, the week's days as bars of the apps used most, and those with their
    /// icons on a lighter strip, at the right (medium) or at the foot (large).
    fn glass_screentime(&self, dc: &Dc, w: &Widget, rc: Rect, s: &Snapshot, look: &Look) -> r::R<()> {
        let size = size_of(w);
        let strip = match size {
            "s" => None,
            "m" => Some(Rect::new(rc.w - 104.0, 0.0, 104.0, rc.h)),
            _ => Some(Rect::new(0.0, rc.h - 148.0, rc.w, 148.0)),
        };
        let (right, foot) = match (size, strip) {
            ("m", Some(p)) => (p.x - 14.0, rc.h),
            (_, Some(p)) => (rc.w - EDGE, p.y),
            _ => (rc.w - EDGE, rc.h),
        };
        let said = duration(s.today);
        let big = 30.0_f32.min(30.0 * (right - EDGE) / self.text_width(&said, Face::Display, 30.0, 400).max(1.0));
        self.text(dc, &said, Face::Display, big, 400, EDGE, 43.0, 0.0, right - EDGE + 2.0, look.fg)?;
        let note = s.message.or(s.top.is_empty().then_some("wScreenEmpty"));
        if let Some(key) = note {
            self.text(dc, self.widget_label(key), Face::Text, 12.0, 400, EDGE, 61.0, 0.0, right - EDGE, look.fg2)?;
        }
        let top = if note.is_some() { 76.0 } else { 62.0 };
        self.screen_bars(dc, Rect::new(EDGE, top, right - EDGE, foot - 14.0 - top), s, look)?;
        let Some(strip) = strip else { return Ok(()) };
        let wash = if look.light { rgba(0, 0, 0, 0.045) } else { rgba(255, 255, 255, 0.085) };
        super::gfx::cut_off(dc, strip, || r::fill_round(dc, super::gfx::rf(rc), super::widget_radius(w), wash))?;
        // Four of them, the first and the last as far from the ends as from each other's middle.
        let (n, step) = (4, if size == "m" { (strip.h - 26.0) / 4.0 } else { (strip.h - 16.0) / 4.0 });
        for (i, a) in s.top.iter().take(n).enumerate() {
            let cy = strip.y + (strip.h - step * n as f32) / 2.0 + (i as f32 + 0.5) * step;
            let x = strip.x + if size == "m" { 12.0 } else { EDGE };
            self.screen_icon(dc, a, x, cy, look)?;
            let spent = brief(a.millis);
            if size == "m" {
                self.text(dc, &spent, Face::Text, 12.0, 400, x + 28.0, cy + 4.3, 0.0, strip.right() - x - 28.0 - 14.0, look.fg2)?;
                continue;
            }
            // (Its share of the day, in the color it has in the bars.)
            let (x0, x1) = (strip.x + 164.0, strip.right() - EDGE - 62.0);
            self.text(dc, &a.name, Face::Text, 13.0, 500, x + 30.0, cy + 4.6, 0.0, x0 - x - 42.0, look.fg)?;
            let part = (a.millis as f32 / s.today.max(1) as f32).clamp(0.0, 1.0);
            r::fill_round(dc, super::gfx::rf(Rect::new(x0, cy - 2.5, x1 - x0, 5.0)), 2.5, alpha(look.fg, 0.13 * look.fg.a))?;
            r::fill_round(dc, super::gfx::rf(Rect::new(x0, cy - 2.5, ((x1 - x0) * part).max(5.0), 5.0)), 2.5, app_color(i.min(3), look))?;
            self.text(dc, &spent, Face::Text, 12.0, 400, strip.right() - EDGE, cy + 4.3, 1.0, 58.0, look.fg2)?;
        }
        Ok(())
    }

    /// An app's icon, 20 large; without one the first letter of its name on a disc.
    fn screen_icon(&self, dc: &Dc, a: &AppTotal, x: f32, cy: f32, look: &Look) -> r::R<()> {
        let at = r::rect(x, r::on_pixel(cy - 10.0, self.scale), 20.0, 20.0);
        if let Some((app, img)) = a.app.as_ref().and_then(|s| Some((&s.0, s.0.icon.as_ref()?))) {
            let known = self.wid.screentime.icons.borrow().get(&(app.path.clone(), look.mono)).cloned();
            let b = match known {
                Some(b) => b,
                None => {
                    let b = if look.mono { self.gpu.bitmap(&super::gfx::grayed(img))? } else { self.gpu.bitmap(img)? };
                    self.wid.screentime.icons.borrow_mut().insert((app.path.clone(), look.mono), b.clone());
                    b
                }
            };
            r::draw_bitmap(dc, &b, at, 1.0);
            return Ok(());
        }
        r::fill_round(dc, at, 10.0, alpha(look.fg, 0.30 * look.fg.a))?;
        let first: String = a.name.chars().take(1).flat_map(char::to_uppercase).collect();
        self.text(dc, &first, Face::Text, 11.0, 600, x + 10.0, cy + 4.0, 0.5, 20.0, look.fg).map(|_| ())
    }

    /// The week's days as bars between three lines that say how long: the apps used most in their colors, on top of
    /// each other, then all others in gray.
    fn screen_bars(&self, dc: &Dc, at: Rect, s: &Snapshot, look: &Look) -> r::R<()> {
        // (Up to a whole number of hours that halves well; under an hour, to minutes.)
        const HOUR: u64 = 3_600_000;
        let most = s.days.iter().copied().max().unwrap_or(0);
        let upto = [HOUR / 2, HOUR, 2 * HOUR, 4 * HOUR, 6 * HOUR, 8 * HOUR, 12 * HOUR, 16 * HOUR, 24 * HOUR].into_iter().find(|h| *h >= most).unwrap_or(24 * HOUR);
        let mark = |ms: u64| if ms == 0 { "0".into() } else if ms % HOUR == 0 { format!("{} h", ms / HOUR) } else { format!("{} m", ms / 60_000) };
        let room = [upto, upto / 2].map(|m| self.text_width(&mark(m), Face::Text, 11.0, 400)).into_iter().fold(0.0, f32::max).ceil() + 6.0;
        let field = Rect::new(at.x, at.y, at.w - room, at.h - 16.0);
        for (k, ms) in [upto, upto / 2, 0].into_iter().enumerate() {
            let y = r::on_pixel(field.y + field.h * k as f32 / 2.0, self.scale);
            r::fill_rect(dc, super::gfx::rf(Rect::new(field.x, y, field.w, 1.0)), alpha(look.fg, 0.16 * look.fg.a))?;
            self.text(dc, &mark(ms), Face::Text, 11.0, 400, at.right(), y + 4.0, 1.0, room, look.fg3)?;
        }
        let slot = field.w / 7.0;
        let width = (slot * 0.52).clamp(5.0, 16.0);
        let day = data::now_in("").day();
        for (i, parts) in s.parts.iter().enumerate() {
            let x = field.x + (i as f32 + 0.5) * slot - width / 2.0;
            let sum = parts.iter().sum::<u64>().max(1);
            let h = field.h * (s.days[i] as f32 / upto as f32).min(1.0);
            if h >= 1.0 {
                // (Round at its top, straight where it stands.)
                let bar = Rect::new(x, field.bottom() - h, width, h);
                let round = (width * 0.28).min(h);
                super::gfx::cut_off(dc, bar, || {
                    let mut y = bar.bottom();
                    for (k, ms) in parts.iter().enumerate().filter(|(_, ms)| **ms > 0) {
                        let part = h * *ms as f32 / sum as f32;
                        y -= part;
                        let last = y <= bar.y + 0.5;
                        let piece = Rect::new(x, y, width, part);
                        let c = app_color(k, look);
                        if last {
                            super::gfx::cut_off(dc, piece, || r::fill_round(dc, super::gfx::rf(Rect { h: part + round, ..piece }), round, c))?;
                        } else {
                            r::fill_rect(dc, super::gfx::rf(piece), c)?;
                        }
                    }
                    Ok(())
                })?;
            }
            let (y, m, d) = cal::date(day - 6 + i as i64);
            let name = data::day_name(cal::weekday(y, m, d), true);
            let letters = if slot < 30.0 { 1 } else { 3 };
            let name: String = name.chars().take(letters).collect();
            self.text(dc, &name, Face::Text, 11.0, if i == 6 { 700 } else { 400 }, x + width / 2.0, at.bottom() - 1.0, 0.5, slot + 4.0, if i == 6 { look.fg } else { look.fg3 })?;
        }
        Ok(())
    }

    /// The last seven days, today's in the accent color.
    fn screen_week(&self, dc: &Dc, at: Rect, days: &[u64; 7], look: &Look) -> r::R<()> {
        let peak = days.iter().copied().max().unwrap_or(0).max(1);
        let slot = at.w / 7.0;
        let width = (slot * 0.6).min(24.0);
        let day = data::now_in("").day();
        // (Two letters of each where three of one do not fit.)
        let short = (0..7).any(|wd| self.win_width(&data::day_name(wd, true), Type::Caption) > slot - 2.0);
        for (i, &ms) in days.iter().enumerate() {
            let x = at.x + (i as f32 + 0.5) * slot;
            // (A day without any still has a line to stand on.)
            let height = ((at.h - 20.0) * (ms as f32 / peak as f32)).max(2.0);
            let color = if i == 6 { look.accent } else { super::gfx::alpha(look.fg, 0.22) };
            r::fill_round(dc, r::rect(x - width / 2.0, at.bottom() - 20.0 - height, width, height), if look.glass { 6.0f32 } else { 3.0 }.min(height / 2.0).min(width / 2.0), color)?;
            let (y, m, d) = cal::date(day - 6 + i as i64);
            let name = data::day_name(cal::weekday(y, m, d), true);
            let name = if short { name.chars().take(2).collect() } else { name };
            self.win_text(dc, &name, Type::Caption, x, at.bottom() - 7.0, 0.5, slot, if i == 6 { look.fg } else { look.fg2 })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod audit;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_process_can_have_browser_and_web_app_windows() {
        let _com = deskboxes_shell::com_mta();
        let pid = std::process::id();
        let mut names = BTreeMap::new();
        let mut identify = |h| app_identity(h, pid, &mut names).unwrap();
        unsafe {
            let window = || CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, None, None).unwrap();
            let browser = window();
            let app = window();
            let plain: IPropertyStore = SHGetPropertyStoreForWindow(browser).unwrap();
            plain.SetValue(&APP_ID, &"Chrome.UserData.Profile2".into()).unwrap();
            let original = identify(browser);
            assert_eq!(original.0, process_path(pid).unwrap());
            assert_eq!(identify(app), original); // Chromium may set the properties after showing its window.
            let props: IPropertyStore = SHGetPropertyStoreForWindow(app).unwrap();
            props.SetValue(&APP_ID, &"Chrome._crx_aaaaaaaaaaaaaaa.UserData.Profile2".into()).unwrap();
            props.SetValue(&APP_NAME, &"YouTube".into()).unwrap();
            let youtube = identify(app);
            props.SetValue(&APP_ID, &"MSEdge._crx_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()).unwrap();
            props.SetValue(&APP_NAME, &"Discord".into()).unwrap();
            let discord = identify(app);
            assert_eq!(identify(browser), original);
            drop((plain, props));
            DestroyWindow(browser).unwrap();
            DestroyWindow(app).unwrap();
            assert_eq!(youtube.1, "YouTube");
            assert_eq!(discord.1, "Discord");
            assert_ne!(youtube.0, discord.0);
            assert_ne!(youtube.0, original.0);
            assert_ne!(discord.0, original.0);

            let mut history = History::new();
            let at = |tick| Sample { tick, input: tick, day: 50, day_ms: tick, active: true };
            for (i, app) in [&original, &youtube, &discord, &youtube].into_iter().enumerate() {
                let t = i as u64 * 2_000;
                assert!(record(&mut history, app, at(t), at(t + 2_000)));
            }
            let saved = serde_json::to_vec(&history).unwrap();
            let restored: History = serde_json::from_slice(&saved).unwrap();
            let totals = &restored[&date(50)];
            assert_eq!(totals[&original.0].millis, 2_000);
            assert_eq!(totals[&discord.0].millis, 2_000);
            let frame = snapshot(&restored, 50, None, false);
            assert_eq!((frame.top[0].name.as_str(), frame.top[0].millis, frame.today), ("YouTube", 4_000, 8_000));
        }
    }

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
            let apps = [("a", 600_000 + s * 2_000 / 2), ("b", 540_000 + s * 2_000 / 2)].map(|(n, ms)| (n.to_string(), AppTotal { name: n.into(), millis: ms, app: None }));
            let history = History::from([(date(50), Apps::from(apps))]);
            let told = snapshot(&history, 50, None, false);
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
            let s = snapshot(&h, today, None, false);
            assert!(s.top.len() <= 8);
            duration(s.today);
        });
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/screentime.rs"));
