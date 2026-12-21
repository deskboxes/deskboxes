//! A text-only clipboard history owned by the listener thread.

use super::{
    data::{post_widget, Got},
    gfx::Face,
    Look, Part,
};
use crate::app::App;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, Dc};
use std::collections::{HashMap, VecDeque};
use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering},
    mpsc, Arc,
};
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::{DataExchange::*, Memory::*};
use windows::Win32::UI::WindowsAndMessaging::*;

const CF_TEXT: u32 = 13; // CF_UNICODETEXT
const MAX_BYTES: usize = 256 * 1024;
const MAX_ENTRIES: usize = 20;
const MAX_PINS: usize = 5;

struct Item {
    id: u64,
    text: String,
    pinned: bool,
}

#[derive(Clone, PartialEq)]
struct Row {
    id: u64,
    preview: String,
    pinned: bool,
}

#[derive(Default, PartialEq)]
pub(crate) struct Snapshot {
    rows: Vec<Row>,
    message: Option<&'static str>,
}

enum Command {
    Restore(u64),
    Pin(u64),
    Clear,
}

#[derive(Default)]
struct Privacy {
    // Low bit is pause; the other bits change at every transition.
    epoch: AtomicU64,
    ignore: AtomicU32,
}

impl Privacy {
    fn set(&self, paused: bool) {
        let current = self.epoch.load(Ordering::Acquire);
        if current & 1 != u64::from(paused) {
            self.ignore.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Release);
            self.epoch.store(((current & !1) + 2) | u64::from(paused), Ordering::Release);
        }
    }

    fn capturable(&self, seq: u32, epoch: u64) -> bool {
        epoch & 1 == 0 && self.epoch.load(Ordering::Acquire) == epoch && seq != self.ignore.load(Ordering::Acquire)
    }
}

#[derive(Default)]
pub(super) struct State {
    gen: u64,
    worker: Option<(mpsc::Sender<Command>, Arc<Privacy>)>,
    snapshot: Snapshot,
    scroll: HashMap<u32, usize>,
}

impl State {
    pub(super) fn watch(&mut self, present: bool, paused: bool) {
        if present {
            let (_, privacy) = self.worker.get_or_insert_with(|| {
                self.gen += 1;
                let gen = self.gen;
                let privacy = Arc::new(Privacy::default());
                privacy.set(paused);
                let shared = privacy.clone();
                let (send, receive) = mpsc::channel();
                std::thread::spawn(move || listen(gen, &shared, receive));
                (send, privacy)
            });
            privacy.set(paused);
        } else if self.worker.take().is_some() {
            self.gen += 1;
            self.snapshot = Snapshot::default();
            self.scroll.clear();
        }
    }

    pub(super) fn got(&mut self, gen: u64, snapshot: Snapshot) -> bool {
        if gen != self.gen || self.snapshot == snapshot { return false; }
        self.snapshot = snapshot;
        true
    }
}

struct Formats {
    exclude: u32,
    history: u32,
    cloud: u32,
}

impl Formats {
    fn register() -> Option<Self> {
        let formats = unsafe {
            Self {
                exclude: RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")),
                history: RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
                cloud: RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")),
            }
        };
        (formats.exclude != 0 && formats.history != 0 && formats.cloud != 0).then_some(formats)
    }
}

enum Flag {
    Absent,
    Value(u32),
    Unreadable,
}

fn excluded(exclude: bool, history: Flag, cloud: Flag) -> bool {
    exclude || matches!(history, Flag::Value(0) | Flag::Unreadable) || matches!(cloud, Flag::Value(0) | Flag::Unreadable)
}

struct Clipboard;
impl Clipboard {
    fn open(owner: HWND) -> Option<Self> {
        unsafe { OpenClipboard(Some(owner)).ok()? };
        Some(Self)
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn read_global<T>(format: u32, limit: usize, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(memory);
        if size == 0 || size > limit {
            return None;
        }
        let ptr = GlobalLock(memory).cast::<u8>();
        if ptr.is_null() {
            return None;
        }
        let value = read(std::slice::from_raw_parts(ptr, size));
        let _ = GlobalUnlock(memory);
        Some(value)
    }
}

fn flag(format: u32) -> Flag {
    if unsafe { IsClipboardFormatAvailable(format) }.is_err() {
        return Flag::Absent;
    }
    read_global(format, 64, |bytes| bytes.get(..4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes))
        .flatten()
        .map_or(Flag::Unreadable, Flag::Value)
}

fn capture(hwnd: HWND, formats: &Formats, privacy: &Privacy, seq: u32, epoch: u64) -> Result<Option<String>, ()> {
    if !privacy.capturable(seq, epoch) {
        return Ok(None);
    }
    let _clipboard = Clipboard::open(hwnd).ok_or(())?;
    if unsafe { GetClipboardSequenceNumber() } != seq
        || excluded(unsafe { IsClipboardFormatAvailable(formats.exclude) }.is_ok(), flag(formats.history), flag(formats.cloud))
    {
        return Ok(None);
    }
    let text = read_global(CF_TEXT, MAX_BYTES, |bytes| {
        let units: Vec<_> = bytes.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).take_while(|&n| n != 0).collect();
        String::from_utf16_lossy(&units)
    });
    let after = unsafe { GetClipboardSequenceNumber() };
    Ok(text.filter(|t| !t.is_empty() && privacy.capturable(after, epoch)))
}

struct Global(HGLOBAL);
impl Drop for Global {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = GlobalFree(Some(self.0));
            }
        }
    }
}

impl Global {
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        unsafe {
            let handle = Self(GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?);
            let ptr = GlobalLock(handle.0).cast::<u8>();
            if ptr.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(handle.0);
            Some(handle)
        }
    }

    fn offer(mut self, format: u32) -> Option<()> {
        unsafe { SetClipboardData(format, Some(HANDLE(self.0 .0))).ok()? };
        self.0 = HGLOBAL::default(); // SetClipboardData took ownership.
        Some(())
    }
}

fn restore(hwnd: HWND, formats: &Formats, privacy: &Privacy, text: &str) -> Option<()> {
    let epoch = privacy.epoch.load(Ordering::Acquire);
    if epoch & 1 != 0 {
        return None;
    }
    let bytes: Vec<_> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let data = Global::from_bytes(&bytes)?;
    let markers = [
        (formats.exclude, Global::from_bytes(&[0; 4])?),
        (formats.history, Global::from_bytes(&[0; 4])?),
        (formats.cloud, Global::from_bytes(&[0; 4])?),
    ];
    let _clipboard = Clipboard::open(hwnd)?;
    if privacy.epoch.load(Ordering::Acquire) != epoch {
        return None;
    }
    unsafe { EmptyClipboard().ok()? };
    for (format, marker) in markers {
        marker.offer(format)?;
    }
    data.offer(CF_TEXT)
}

fn publish(gen: u64, entries: &VecDeque<Item>, message: Option<&'static str>) {
    let rows = entries
        .iter()
        .map(|item| Row {
            id: item.id,
            preview: item.text.chars().take(180).map(|c| if c.is_control() { ' ' } else { c }).collect(),
            pinned: item.pinned,
        })
        .collect();
    post_widget(Got::Clipboard(gen, Snapshot { rows, message }));
}

fn command(entries: &mut VecDeque<Item>, action: Command, hwnd: HWND, formats: &Formats, privacy: &Privacy) -> Option<&'static str> {
    match action {
        Command::Clear => entries.clear(),
        Command::Restore(id) if privacy.epoch.load(Ordering::Acquire) & 1 == 0 => {
            if let Some(i) = entries.iter().position(|item| item.id == id) {
                if restore(hwnd, formats, privacy, &entries[i].text).is_none() {
                    return Some("wClipCopyFailed");
                }
                let item = entries.remove(i).unwrap();
                entries.push_front(item);
            }
        }
        Command::Pin(id) if privacy.epoch.load(Ordering::Acquire) & 1 == 0 => {
            let limit = entries.iter().filter(|item| item.pinned).count() >= MAX_PINS;
            if let Some(item) = entries.iter_mut().find(|item| item.id == id) {
                if !item.pinned && limit {
                    return Some("wPinLimit");
                }
                item.pinned = !item.pinned;
            }
        }
        _ => {}
    }
    None
}

fn listen(gen: u64, privacy: &Privacy, receive: mpsc::Receiver<Command>) {
    let Some(formats) = Formats::register() else {
        return publish(gen, &VecDeque::new(), Some("wClipUnavailable"));
    };
    let hwnd =
        unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) };
    let Ok(hwnd) = hwnd else { return publish(gen, &VecDeque::new(), Some("wClipUnavailable")) };
    if unsafe { AddClipboardFormatListener(hwnd) }.is_err() {
        let _ = unsafe { DestroyWindow(hwnd) };
        return publish(gen, &VecDeque::new(), Some("wClipUnavailable"));
    }

    let mut entries: VecDeque<Item> = VecDeque::new();
    let mut id = 0;
    let mut pending = None;
    let mut message = MSG::default();
    loop {
        match receive.recv_timeout(Duration::from_millis(if pending.is_some() { 30 } else { 100 })) {
            Ok(action) => {
                let clear = matches!(action, Command::Clear);
                let status = command(&mut entries, action, hwnd, &formats, privacy);
                if clear {
                    // A queued clipboard update from before Clear must not bring an old item back.
                    privacy.ignore.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Release);
                    pending = None;
                }
                publish(gen, &entries, status);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        while unsafe { PeekMessageW(&mut message, Some(hwnd), 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_CLIPBOARDUPDATE {
                let seq = unsafe { GetClipboardSequenceNumber() };
                let epoch = privacy.epoch.load(Ordering::Acquire);
                pending = privacy.capturable(seq, epoch).then_some((seq, epoch, 5));
            } else {
                unsafe { DispatchMessageW(&message) };
            }
        }
        if let Some((seq, epoch, attempts)) = pending.take() {
            match capture(hwnd, &formats, privacy, seq, epoch) {
                Ok(Some(text)) => {
                    let item = entries.iter().position(|i| i.text == text).and_then(|i| entries.remove(i)).unwrap_or_else(|| {
                        id += 1;
                        Item { id, text, pinned: false }
                    });
                    entries.push_front(item);
                    if entries.len() > MAX_ENTRIES {
                        if let Some(i) = entries.iter().rposition(|i| !i.pinned) {
                            entries.remove(i);
                        }
                    }
                    publish(gen, &entries, None);
                }
                Err(()) if attempts > 0 => pending = Some((seq, epoch, attempts - 1)),
                _ => {}
            }
        }
    }
    unsafe {
        let _ = RemoveClipboardFormatListener(hwnd);
        let _ = DestroyWindow(hwnd);
    }
}

fn visible_rows(h: f32, message: bool) -> usize {
    let reserved = if message { 106.0 } else { 78.0 };
    ((h - reserved) / 28.0).floor().max(1.0) as usize
}

fn row_rect(rc: Rect, i: usize) -> Rect {
    Rect::new(12.0, 40.0 + i as f32 * 28.0, rc.w - 24.0, 26.0)
}

fn clear_rect(rc: Rect) -> Rect {
    Rect::new(12.0, rc.h - 34.0, (rc.w - 24.0).min(125.0), 24.0)
}

impl App {
    pub fn clip_privacy_changed(&self) {
        if let Some((_, privacy)) = &self.wid.clip.worker {
            privacy.set(self.clip_paused());
        }
    }

    fn clip_offset(&self, w: &Widget, capacity: usize) -> (usize, usize) {
        let max = self.wid.clip.snapshot.rows.len().saturating_sub(capacity);
        (self.wid.clip.scroll.get(&w.id).copied().unwrap_or_default().min(max), max)
    }

    pub(super) fn clip_can_scroll(&self, w: &Widget, delta: i16) -> bool {
        let (offset, max) = self.clip_offset(w, visible_rows(super::inner_dims(w).1, self.wid.clip.snapshot.message.is_some()));
        !self.clip_hidden() && ((delta < 0 && offset < max) || (delta > 0 && offset > 0))
    }

    pub(super) fn clip_scroll(&mut self, w: &Widget, by: i32) {
        if by != 0 {
            let (offset, max) = self.clip_offset(w, visible_rows(super::inner_dims(w).1, self.wid.clip.snapshot.message.is_some()));
            self.wid.clip.scroll.insert(w.id, offset.saturating_add_signed(by as isize).min(max));
            self.widget_redraw();
        }
    }

    pub(super) fn clip_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if self.clip_hidden() {
            return vec![];
        }
        let capacity = visible_rows(rc.h, self.wid.clip.snapshot.message.is_some());
        let (offset, _) = self.clip_offset(w, capacity);
        let mut parts = Vec::new();
        for (i, row) in self.wid.clip.snapshot.rows.iter().skip(offset).take(capacity).enumerate() {
            let at = row_rect(rc, i);
            parts.push((Rect::new(at.right() - 24.0, at.y, 24.0, at.h), Part::Clip(row.id, true)));
            parts.push((Rect::new(at.x, at.y, at.w - 24.0, at.h), Part::Clip(row.id, false)));
        }
        if !parts.is_empty() {
            parts.push((clear_rect(rc), Part::Tool(0)));
        }
        parts
    }

    pub(super) fn clip_click(&mut self, part: Part) {
        let action = match part {
            Part::Tool(0) => {
                self.wid.clip.scroll.clear();
                Command::Clear
            }
            Part::Clip(id, false) if !self.clip_hidden() => {
                self.wid.clip.scroll.clear();
                Command::Restore(id)
            }
            Part::Clip(id, true) if !self.clip_hidden() => Command::Pin(id),
            _ => return,
        };
        if let Some((worker, _)) = &self.wid.clip.worker {
            let _ = worker.send(action);
        }
    }

    pub(super) fn paint_clip(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let heading = if rc.w < 200.0 { "wClipboardShort" } else { "wClipboard" };
        self.widget_heading(dc, heading, "\u{E77F}", rc.w - 12.0, look)?;
        if self.clip_hidden() {
            return self.widget_empty(dc, "\u{ED1A}", "wClipPaused", rc, look);
        }
        let snapshot = &self.wid.clip.snapshot;
        if snapshot.rows.is_empty() {
            return self.widget_empty(dc, "\u{E8C8}", snapshot.message.unwrap_or("wClipEmpty"), rc, look);
        }
        let capacity = visible_rows(rc.h, self.wid.clip.snapshot.message.is_some());
        let (offset, max) = self.clip_offset(w, capacity);
        for (i, row) in snapshot.rows.iter().skip(offset).take(capacity).enumerate() {
            let at = row_rect(rc, i);
            let over = self.widget_hot(w.id, Part::Clip(row.id, false));
            if over > 0.0 || row.pinned {
                let base = if row.pinned { super::gfx::alpha(look.accent, 0.1) } else { super::gfx::alpha(look.line, 0.0) };
                r::fill_round(dc, super::rf(at), 6.0, super::gfx::mix(base, look.line, over))?;
            }
            let pad = if rc.w >= 200.0 {
                self.glyph(dc, "\u{E8A5}", 13.0, at.x + 14.0, at.y + 13.0, if row.pinned { look.accent } else { look.fg2 })?;
                29.0
            } else {
                5.0
            };
            self.text(dc, &row.preview, Face::Text, 12.5, 400, at.x + pad, at.y + 17.0, 0.0, at.w - pad - 28.0, look.fg)?;
            let ink = super::gfx::mix(if row.pinned { look.accent } else { look.fg3 }, look.fg, self.widget_hot(w.id, Part::Clip(row.id, true)));
            self.glyph(dc, "\u{E718}", 13.0, at.right() - 12.0, at.y + 13.0, ink)?;
        }
        self.widget_button(dc, self.widget_label("wClearClipboard"), clear_rect(rc), self.widget_hot(w.id, Part::Tool(0)), look)?;
        if let Some(message) = snapshot.message {
            self.widget_copy_lines(dc, message, Rect::new(12.0, rc.h - 63.0, rc.w - 24.0, 28.0), look)?;
        }
        if max > 0 {
            let ratio = offset as f32 / max as f32;
            let y = 40.0 + ratio * ((capacity as f32 - 1.0) * 28.0);
            r::fill_round(dc, r::rect(rc.w - 7.0, y, 2.0, 18.0), 1.0, look.fg3)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_never_runs_into_the_message_or_clear_button() {
        for height in [136.0, 164.0, 316.0, 344.0] {
            let rc = Rect::new(0.0, 0.0, 164.0, height);
            for message in [false, true] {
                let rows = visible_rows(height, message);
                let end = if message { height - 63.0 } else { clear_rect(rc).y };
                assert!(rows > 0 && row_rect(rc, rows - 1).bottom() <= end);
            }
        }
    }

    #[test]
    fn honors_all_exclusion_markers() {
        assert!(excluded(true, Flag::Absent, Flag::Absent));
        assert!(excluded(false, Flag::Value(0), Flag::Value(1)));
        assert!(excluded(false, Flag::Value(1), Flag::Value(0)));
        assert!(excluded(false, Flag::Unreadable, Flag::Absent));
        assert!(excluded(false, Flag::Absent, Flag::Unreadable));
        assert!(!excluded(false, Flag::Absent, Flag::Absent));
        assert!(!excluded(false, Flag::Value(1), Flag::Value(1)));
    }
}
