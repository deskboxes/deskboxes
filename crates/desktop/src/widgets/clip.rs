//! The clipboard's history: text, pictures and files copied lately, owned by the listener thread
//! and kept on disk, encrypted, as long as Settings says (`store.rs`). The widget and the quick paste
//! window (`quickpaste.rs`) show the same. Pictures are kept as PNG, so a screenshot takes a megabyte
//! or two, not thirty.

pub(super) mod find;
mod store;

use super::{
    data::{post_widget, Got},
    icons,
    motion::{in_view, list_stops, to_edge},
    win::{self, Type, EDGE, HEADER},
    Look, Part,
};
use crate::app::App;
use crate::scrollbar::Track;
use deskboxes_core::snapshot::IconImage;
use deskboxes_core::{Pt, Rect, Widget};
use deskboxes_render::{self as r, Dc};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering},
    mpsc, Arc, Mutex,
};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::{DataExchange::*, Memory::*};
use windows::Win32::UI::WindowsAndMessaging::*;

const CF_TEXT: u32 = 13; // CF_UNICODETEXT
const CF_FILES: u32 = 15; // CF_HDROP
const CF_BITMAP_BITS: u32 = 8; // CF_DIB
const MAX_BYTES: usize = 256 * 1024;
/// A picture as another app offers it (a 5K screenshot's bits are 59 MB).
const MAX_PICTURE: usize = 128 << 20;
/// One kept picture, as PNG.
const MAX_PICTURES: usize = 48 << 20;
const MAX_FILES: usize = 1000;
const MAX_PINS: usize = 50;
/// A row's small picture, and an icon.
const THUMB: (u32, u32) = (540, 180);
const FILE_ICON: u32 = 64;
/// So many small pictures are in memory: the ones seen last.
const MAX_THUMBS: usize = 60;

/// How many items there are, and how large all their pictures are together: on disk, and in memory only.
fn most(saved: bool) -> (usize, usize) {
    if saved { (500, 256 << 20) } else { (50, MAX_PICTURES) }
}

/// How long what was copied is kept (Settings, `Settings::clip_keep`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Keep {
    /// In memory, until Deskboxes ends.
    Session,
    Days(u64),
    Always,
}

impl Keep {
    pub fn of(s: &str) -> Keep {
        match s {
            "0" => Keep::Session,
            "all" => Keep::Always,
            s => Keep::Days(s.parse().ok().filter(|d| (1..=3650).contains(d)).unwrap_or(30)),
        }
    }
}

/// A picture that was copied. `png`: the file, while it is not on disk.
struct Picture {
    size: (u32, u32),
    len: usize,
    hash: u64,
    png: Option<Vec<u8>>,
}

impl Picture {
    fn new(png: Vec<u8>, size: (u32, u32)) -> Picture {
        use std::hash::Hasher;
        let mut h = std::hash::DefaultHasher::new();
        h.write(&png);
        Picture { size, len: png.len(), hash: h.finish(), png: Some(png) }
    }
}

impl PartialEq for Picture {
    fn eq(&self, o: &Picture) -> bool {
        (self.size, self.len, self.hash) == (o.size, o.len, o.hash)
    }
}

#[derive(PartialEq)]
enum Content {
    Text(String),
    Picture(Picture),
    Files(Vec<String>),
}

impl Content {
    /// How much it is: a text's characters, a picture's or the files' bytes (0: not known).
    fn amount(&self) -> u64 {
        match self {
            Content::Text(t) => t.chars().count() as u64,
            Content::Picture(p) => p.len as u64,
            // (Not on another PC, which can take its time to answer; a folder has no size of its own.)
            Content::Files(f) if f.len() > 100 || f.iter().any(|p| p.starts_with(r"\\")) => 0,
            Content::Files(f) => f.iter().map(|p| std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())).sum::<Option<u64>>().unwrap_or(0),
        }
    }
}

/// A text that is only a link: "https://…", "www.…", or an address with a path as browsers show it
/// ("github.com/deskboxes").
fn is_link(t: &str) -> bool {
    let t = t.trim();
    let shown = || {
        let (host, _) = t.split_once('/')?;
        let (name, end) = host.rsplit_once('.')?;
        let plain = |s: &str| !s.is_empty() && s.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        (plain(name) && (2..=12).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphabetic())).then_some(())
    };
    let rest = ["https://", "http://", "www."].iter().find_map(|p| t.get(..p.len()).filter(|s| s.eq_ignore_ascii_case(p)).map(|_| &t[p.len()..]));
    (rest.is_some_and(|r| r.contains('.') || r.starts_with("localhost")) || shown().is_some()) && !t.contains(char::is_whitespace)
}

/// The app something was copied in.
pub(crate) struct AppInfo {
    pub(super) path: String,
    name: String,
    pub(super) icon: Option<IconImage>,
}

impl AppInfo {
    fn is_explorer(&self) -> bool {
        self.path.to_ascii_lowercase().ends_with("\\explorer.exe")
    }
}

/// An app's name as people know it: some only have the name of their file ("SnippingTool.exe").
fn spoken(name: &str) -> String {
    let Some(file) = name.len().checked_sub(4).and_then(|n| name.get(n..).filter(|e| e.eq_ignore_ascii_case(".exe")).map(|_| &name[..n])) else { return name.into() };
    let mut out = String::new();
    let mut low = false;
    for c in file.chars() {
        if low && c.is_uppercase() {
            out.push(' ');
        }
        low = c.is_lowercase();
        out.push(c);
    }
    out
}

/// The app at `path`, called `name` when it was saved. (Looked up once by the listener's thread.)
fn app_info(path: &str, name: Option<&str>) -> Arc<AppInfo> {
    app_info_at(path, name, 32)
}

/// The same with its icon `px` large. (Each thread asks for one size.)
pub(super) fn app_info_at(path: &str, name: Option<&str>, px: u32) -> Arc<AppInfo> {
    thread_local!(static KNOWN: RefCell<HashMap<String, Arc<AppInfo>>> = RefCell::default());
    KNOWN.with_borrow_mut(|k| {
        k.entry(path.to_string())
            .or_insert_with(|| {
                let own = || super::screentime::friendly_name(path).or_else(|| Some(Path::new(path).file_stem()?.to_string_lossy().into_owned()));
                Arc::new(AppInfo { path: path.into(), name: spoken(&name.map(Into::into).or_else(own).unwrap_or_default()), icon: deskboxes_shell::icons::item_icon(path, px as _) })
            })
            .clone()
    })
}

/// The program that put something on the clipboard just now: the one that says so, else the one in front.
fn copied_in() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetForegroundWindow, GetWindowThreadProcessId};
    let program = |hwnd: HWND| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        (pid != 0 && pid != std::process::id()).then(|| super::screentime::process_path(pid)).flatten()
    };
    let host = |p: &String| p.to_ascii_lowercase().ends_with("\\applicationframehost.exe");
    let owner = unsafe { GetClipboardOwner() }.ok().filter(|h| !h.is_invalid()).and_then(program);
    owner.filter(|p| !host(p)).or_else(|| {
        let front = unsafe { GetForegroundWindow() };
        program(front).and_then(|p| {
            if !host(&p) {
                return Some(p);
            }
            // (A Store app's window is Windows' frame around the app's own.)
            unsafe { FindWindowExW(Some(front), None, w!("Windows.UI.Core.CoreWindow"), None) }.ok().and_then(program)
        })
    })
}

fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What a row shows of itself: the picture copied, a file's thumbnail, or its icon.
pub(crate) struct Thumb {
    img: IconImage,
    picture: bool,
}

impl Thumb {
    /// (`png`: the picture's file, for one that is on disk.)
    fn of(c: &Content, png: Option<&[u8]>) -> Option<Arc<Thumb>> {
        let picture = |img| Thumb { img, picture: true };
        match c {
            Content::Text(_) => None,
            Content::Picture(p) => super::data::decode_inside(p.png.as_deref().or(png)?, THUMB).ok().map(picture),
            Content::Files(f) => {
                use std::os::windows::fs::MetadataExt;
                let path = f.first()?;
                // (Another PC's file can take its time to answer: only its type's icon. One only in
                // the cloud would be downloaded.)
                let far = path.starts_with(r"\\");
                let meta = if far { None } else { std::fs::metadata(path).ok() };
                let here = meta.as_ref().is_some_and(|m| !m.is_dir() && m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) == 0);
                here.then(|| deskboxes_shell::icons::thumbnail(path, THUMB.0 / 2))
                    .flatten()
                    .map(picture)
                    .or_else(|| meta.and_then(|_| deskboxes_shell::icons::item_icon(path, FILE_ICON)).map(|img| Thumb { img, picture: false }))
            }
        }
        .map(Arc::new)
    }
}

struct Item {
    id: u64,
    content: Content,
    thumb: Option<Arc<Thumb>>,
    /// It has no small picture: that was tried.
    plain: bool,
    pinned: bool,
    /// When it was copied last, in seconds since 1970.
    at: u64,
    amount: u64,
    app: Option<Arc<AppInfo>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Kind {
    Text,
    /// Its size in pixels.
    Picture(u32, u32),
    /// How many more there are than the one named.
    Files(usize),
}

/// One of the history, as shown.
#[derive(Clone)]
pub(crate) struct Row {
    pub id: u64,
    pub kind: Kind,
    /// The text's start, or the (first) file's name; "" for a picture.
    pub preview: String,
    /// What a search looks through (small letters).
    find: Arc<str>,
    thumb: Option<Arc<Thumb>>,
    /// Its small picture can be asked for.
    waits: bool,
    pub pinned: bool,
    /// A text that is only a link.
    pub link: bool,
    at: u64,
    amount: u64,
    app: Option<Arc<AppInfo>>,
}

impl PartialEq for Row {
    // (What an id stands for never changes.)
    fn eq(&self, o: &Row) -> bool {
        // (Its picture comes a moment later.)
        self.id == o.id && self.pinned == o.pinned && self.at == o.at && self.waits == o.waits && self.thumb.is_some() == o.thumb.is_some()
    }
}

impl Row {
    /// Whether every word of `words` (small letters) is in it.
    pub fn matches(&self, words: &str) -> bool {
        words.split_whitespace().all(|w| self.find.contains(w))
    }

    /// It shows a picture, which wants more room than an icon.
    pub fn is_picture(&self) -> bool {
        self.thumb.as_ref().is_some_and(|t| t.picture)
    }

    pub fn glyph(&self) -> &'static str {
        match self.kind {
            Kind::Picture(..) => "\u{E8B9}",
            Kind::Text | Kind::Files(_) => "\u{E7C3}",
        }
    }

    pub fn is_text(&self) -> bool {
        self.kind == Kind::Text
    }

    /// Its row shows what it looks like: a picture, or a file that is one.
    fn shows_picture(&self) -> bool {
        matches!(self.kind, Kind::Picture(..)) || self.is_picture() || self.waits && self.preview.rsplit_once('.').is_some_and(|(_, e)| super::data::is_picture(e))
    }

    /// What its row says, a picture's size and more files named by `picture` and `more`.
    pub fn label(&self, picture: &str, more: &str) -> String {
        match self.kind {
            Kind::Text | Kind::Files(0) => self.preview.clone(),
            Kind::Picture(w, h) => format!("{picture} {w} × {h}"),
            Kind::Files(n) => format!("{} {}", self.preview, more.replace("{n}", &n.to_string())),
        }
    }
}

#[derive(Default, PartialEq)]
pub(crate) struct Snapshot {
    pub rows: Vec<Row>,
    pub message: Option<&'static str>,
    /// How often one of them was put on the clipboard again.
    copied: u64,
}

/// `Snapshot::copied`, counted by the listener's thread.
static COPIED: AtomicU64 = AtomicU64::new(0);

enum Command {
    Restore(u64),
    /// Restore it, then Ctrl+V in this window once that is in front.
    Paste(u64, isize),
    Pin(u64),
    Remove(u64),
    Clear,
    /// Its small picture is needed: its row is seen.
    Thumb(u64),
    Keep(Keep),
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
    /// Held by the worker while it lives: the next one reads the files after its last write.
    writer: Option<Arc<Mutex<()>>>,
    keep: Option<Keep>,
    /// When it was last looked whether nothing uses the saved history any more.
    unused: Option<Instant>,
    /// Deskboxes ends: that nothing shows the history then says nothing.
    pub(super) ending: bool,
    snapshot: Snapshot,
    /// The widget something was picked in last: it says so when that is on the clipboard.
    picked: Option<u32>,
    /// The widget being searched, and what for.
    find: Option<find::Find>,
    /// The rows of each widget that last showed others (`clip_rows_at`).
    was: HashMap<u32, find::Rows>,
    /// What each widget shows of it (by its id; not there: all).
    shows: HashMap<u32, Show>,
    /// The rows' small pictures and the apps' icons on the graphics device.
    thumbs: RefCell<HashMap<u64, r::Bitmap>>,
    /// The icons of the apps, in color and in gray.
    apps: RefCell<HashMap<(String, bool), r::Bitmap>>,
    /// Whether a text takes two lines, by its row and the room it has.
    long: RefCell<HashMap<(u64, u32), bool>>,
    /// The rows whose small picture was asked for.
    asked: RefCell<HashSet<u64>>,
}

/// (Tests: `DBX_CLIP_SAMPLES` = a folder: its files as if copied one after another, its first
/// picture copied as such, and some texts, in place of what the user copied.)
#[cfg(debug_assertions)]
fn samples() -> Option<Vec<Row>> {
    let mut files: Vec<_> = std::fs::read_dir(std::env::var_os("DBX_CLIP_SAMPLES")?).ok()?.flatten().map(|e| e.path().display().to_string()).collect();
    files.sort();
    let png = files.iter().find(|f| f.ends_with(".png")).and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
    let size = frame_of(&png).map(|x| x.1).unwrap_or_default();
    let text = |t: &str| Content::Text(t.into());
    let mut all = vec![text("https://github.com/deskboxes/deskboxes/issues/4#issuecomment-1234"), Content::Picture(Picture::new(png, size))];
    all.extend(files.iter().map(|f| Content::Files(vec![f.clone()])));
    all.push(Content::Files(files));
    all.extend(["Zażółć gęślą jaźń, a longer text that does not fit on one line of the list at all", "let x = 5;\nlet y = 6;", "One more"].map(text));
    let _com = deskboxes_shell::com_mta();
    let windows = std::env::var("SystemRoot").unwrap_or_default();
    let apps = [format!("{windows}\\explorer.exe"), format!("{windows}\\System32\\notepad.exe")];
    let item = |(i, content): (usize, Content)| {
        let at = now_s() - [5, 90, 700, 4000, 20_000, 90_000, 400_000][i.min(6)];
        Item { id: i as u64, thumb: Thumb::of(&content, None), plain: false, amount: content.amount(), content, pinned: i == 0, at, app: Some(app_info(&apps[i % 2], None)) }
    };
    Some(all.into_iter().enumerate().map(item).map(|i| row_of(&i)).collect())
}

impl State {
    /// `present`: something shows the history. `dir`: where it is saved.
    pub(super) fn watch(&mut self, present: bool, paused: bool, keep: &str, dir: &Path) {
        let keep = Keep::of(keep);
        if present {
            if let (Some((worker, _)), true) = (&self.worker, self.keep != Some(keep)) {
                let _ = worker.send(Command::Keep(keep));
            }
            self.keep = Some(keep);
            let (_, privacy) = self.worker.get_or_insert_with(|| {
                self.gen += 1;
                let gen = self.gen;
                let privacy = Arc::new(Privacy::default());
                privacy.set(paused);
                let shared = privacy.clone();
                let (send, receive) = mpsc::channel();
                #[cfg(debug_assertions)]
                if let Some(rows) = samples() {
                    self.snapshot.rows = rows;
                    // (A pick is answered, but nothing is put on the clipboard.)
                    std::thread::spawn(move || {
                        while let Ok(c) = receive.recv() {
                            if let Command::Restore(_) = c {
                                let copied = COPIED.fetch_add(1, Ordering::Relaxed) + 1;
                                post_widget(Got::Clipboard(gen, Snapshot { rows: samples().unwrap_or_default(), message: None, copied }));
                            }
                        }
                    });
                    return (send, privacy);
                }
                let (writer, dir) = (self.writer.get_or_insert_default().clone(), dir.to_path_buf());
                std::thread::spawn(move || {
                    let _writes = writer.lock().unwrap_or_else(|e| e.into_inner());
                    listen(gen, &shared, receive, dir, keep);
                });
                (send, privacy)
            });
            privacy.set(paused);
            self.unused = None;
            return;
        }
        if self.worker.take().is_some() {
            self.gen += 1;
            self.snapshot = Snapshot::default();
            self.forget_device();
            self.asked.get_mut().clear();
        }
        if !self.ending && self.unused.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)) {
            self.unused = Some(crate::beat::now());
            let (writer, dir) = (self.writer.get_or_insert_default().clone(), dir.to_path_buf());
            std::thread::spawn(move || {
                let _writes = writer.lock().unwrap_or_else(|e| e.into_inner());
                let store = store::Store::new(&dir);
                if keep == Keep::Session { store.clear() } else { store.unused(now_s()) }
            });
        }
    }

    /// At exit, after `watch(false, ..)`: the worker's last write, waited for at most `limit`.
    pub(super) fn wait_written(&self, limit: Duration) {
        let Some(writer) = &self.writer else { return };
        let until = Instant::now() + limit;
        while writer.try_lock().is_err() {
            if Instant::now() > until {
                return log::warn!("clipboard: its last write did not finish in {} ms", limit.as_millis());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub(super) fn copied(&self) -> u64 {
        self.snapshot.copied
    }

    /// Which items there are, in their order.
    pub(super) fn order(&self) -> Vec<u64> {
        self.snapshot.rows.iter().map(|r| r.id).collect()
    }

    pub(super) fn got(&mut self, gen: u64, snapshot: Snapshot) -> bool {
        if gen != self.gen || self.snapshot == snapshot { return false; }
        self.snapshot = snapshot;
        let rows = &self.snapshot.rows;
        let shown: HashSet<u64> = rows.iter().filter(|r| r.thumb.is_some()).map(|r| r.id).collect();
        let waits: HashSet<u64> = rows.iter().filter(|r| r.waits).map(|r| r.id).collect();
        self.thumbs.get_mut().retain(|id, _| shown.contains(id));
        self.asked.get_mut().retain(|id| waits.contains(id));
        if self.long.get_mut().len() > 2000 {
            self.long.get_mut().clear();
        }
        true
    }

    pub(super) fn forget_device(&mut self) {
        self.thumbs.get_mut().clear();
        self.apps.get_mut().clear();
    }
}

struct Formats {
    exclude: u32,
    history: u32,
    cloud: u32,
    png: u32,
    effect: u32,
}

impl Formats {
    fn register() -> Option<Self> {
        let formats = unsafe {
            Self {
                exclude: RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")),
                history: RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
                cloud: RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")),
                png: RegisterClipboardFormatW(w!("PNG")),
                effect: RegisterClipboardFormatW(w!("Preferred DropEffect")),
            }
        };
        (formats.exclude != 0 && formats.history != 0 && formats.cloud != 0 && formats.png != 0 && formats.effect != 0).then_some(formats)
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

/// What was read off the clipboard, before the slower work on a picture.
enum Raw {
    Is(Content),
    Png(Vec<u8>),
    Bits(Vec<u8>),
}

fn dropped_files() -> Option<Vec<String>> {
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    unsafe {
        let drop = HDROP(GetClipboardData(CF_FILES).ok()?.0);
        let n = DragQueryFileW(drop, u32::MAX, None).min(MAX_FILES as u32);
        let files: Vec<String> = (0..n)
            .filter_map(|i| {
                let mut path = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let len = DragQueryFileW(drop, i, Some(&mut path)) as usize;
                (len > 0).then(|| String::from_utf16_lossy(&path[..len]))
            })
            .collect();
        (!files.is_empty()).then_some(files)
    }
}

/// Clipboard bits (a BITMAPINFO and its pixels) as a .bmp file, which WIC reads.
fn bmp_of(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |i: usize| dib.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (header, bpp, compression, colors) = (u32_at(0)?, u32_at(12)? >> 16, u32_at(16)?, u32_at(32)?);
    if header < 40 {
        return None;
    }
    // (Masks follow the oldest header; the later ones hold them.)
    let masks = if header == 40 && compression == 3 { 12 } else { 0 };
    let palette = if colors > 0 { colors.min(256) * 4 } else if bpp <= 8 { 4 << bpp } else { 0 };
    let pixels = 14u32.checked_add(header)?.checked_add(masks + palette)?;
    let size = u32::try_from(dib.len()).ok()?.checked_add(14)?;
    if pixels >= size {
        return None;
    }
    let mut file = Vec::with_capacity(size as usize);
    file.extend(b"BM");
    file.extend(size.to_le_bytes());
    file.extend([0; 4]);
    file.extend(pixels.to_le_bytes());
    file.extend(dib);
    Some(file)
}

fn wic() -> windows::core::Result<windows::Win32::Graphics::Imaging::IWICImagingFactory> {
    use windows::Win32::System::Com::*;
    unsafe { CoCreateInstance(&windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// Picture file `bytes`' first frame, and its size.
fn frame_of(bytes: &[u8]) -> windows::core::Result<(windows::Win32::Graphics::Imaging::IWICBitmapFrameDecode, (u32, u32))> {
    use windows::Win32::Graphics::Imaging::*;
    unsafe {
        let factory = wic()?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let frame = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        Ok((frame, (w, h)))
    }
}

/// Picture file `bytes` as a PNG file, and its size.
fn png_of(bytes: &[u8]) -> windows::core::Result<(Vec<u8>, (u32, u32))> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{StructuredStorage::*, *};
    unsafe {
        let (frame, size) = frame_of(bytes)?;
        let out: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = wic()?.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&out, WICBitmapEncoderNoCache)?;
        let mut to = None;
        encoder.CreateNewFrame(&mut to, std::ptr::null_mut())?;
        let to = to.ok_or_else(windows::core::Error::empty)?;
        to.Initialize(None)?;
        to.WriteSource(&frame, std::ptr::null())?;
        to.Commit()?;
        encoder.Commit()?;
        let memory = GetHGlobalFromStream(&out)?;
        let mut stat = STATSTG::default();
        out.Stat(&mut stat, STATFLAG_NONAME)?;
        let ptr = GlobalLock(memory).cast::<u8>();
        if ptr.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        let png = std::slice::from_raw_parts(ptr, stat.cbSize as usize).to_vec();
        let _ = GlobalUnlock(memory);
        Ok((png, size))
    }
}

/// PNG file `png` as clipboard bits, for the apps that take only those.
fn bits_of(png: &[u8]) -> windows::core::Result<Vec<u8>> {
    use windows::Win32::Graphics::Imaging::*;
    unsafe {
        let (frame, (w, h)) = frame_of(png)?;
        let bgra = wic()?.CreateFormatConverter()?;
        bgra.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let row = w as usize * 4;
        let mut pixels = vec![0u8; row * h as usize];
        bgra.CopyPixels(std::ptr::null(), row as u32, &mut pixels)?;
        let mut dib = Vec::with_capacity(40 + pixels.len());
        for v in [40, w, h, 1 | 32 << 16, 0, pixels.len() as u32, 0, 0, 0, 0] {
            dib.extend(v.to_le_bytes());
        }
        // (Bottom row first.)
        dib.extend(pixels.chunks_exact(row).rev().flatten());
        Ok(dib)
    }
}

/// Files as the clipboard holds them: a DROPFILES, their paths, an empty one.
fn drop_of(files: &[String]) -> Vec<u8> {
    let mut b: Vec<u8> = [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes).collect();
    b.extend(files.iter().flat_map(|f| f.encode_utf16().chain([0])).chain([0]).flat_map(u16::to_le_bytes));
    b
}

fn capture(hwnd: HWND, formats: &Formats, privacy: &Privacy, seq: u32, epoch: u64) -> Result<Option<Content>, ()> {
    let raw = capture_raw(hwnd, formats, privacy, seq, epoch)?;
    // (The clipboard is free again for the others while a picture is packed.)
    let packed = match raw {
        None => return Ok(None),
        Some(Raw::Is(c)) => return Ok(Some(c)),
        Some(Raw::Png(b)) => frame_of(&b).map(|(_, size)| size).map(|size| (b, size)),
        Some(Raw::Bits(b)) => bmp_of(&b).ok_or_else(windows::core::Error::empty).and_then(|f| png_of(&f)),
    };
    match packed {
        Ok((png, size)) if privacy.epoch.load(Ordering::Acquire) == epoch && png.len() <= MAX_PICTURES => Ok(Some(Content::Picture(Picture::new(png, size)))),
        Ok(_) => Ok(None),
        Err(e) => {
            log::warn!("clipboard: a picture could not be read: {e}");
            Ok(None)
        }
    }
}

fn capture_raw(hwnd: HWND, formats: &Formats, privacy: &Privacy, seq: u32, epoch: u64) -> Result<Option<Raw>, ()> {
    if !privacy.capturable(seq, epoch) {
        return Ok(None);
    }
    let _clipboard = Clipboard::open(hwnd).ok_or(())?;
    if unsafe { GetClipboardSequenceNumber() } != seq
        || excluded(unsafe { IsClipboardFormatAvailable(formats.exclude) }.is_ok(), flag(formats.history), flag(formats.cloud))
    {
        return Ok(None);
    }
    // Files first (File Explorer offers their names as text too), then text (Word offers a
    // picture of it too), then a picture.
    let has = |format: u32| unsafe { IsClipboardFormatAvailable(format) }.is_ok();
    let raw = if has(CF_FILES) {
        dropped_files().map(|f| Raw::Is(Content::Files(f)))
    } else if has(CF_TEXT) {
        read_global(CF_TEXT, MAX_BYTES, |bytes| {
            let units: Vec<_> = bytes.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).take_while(|&n| n != 0).collect();
            String::from_utf16_lossy(&units)
        })
        .filter(|t| !t.is_empty())
        .map(|t| Raw::Is(Content::Text(t)))
    } else if has(formats.png) {
        read_global(formats.png, MAX_PICTURES, |b| Raw::Png(b.to_vec()))
    } else if has(CF_BITMAP_BITS) {
        read_global(CF_BITMAP_BITS, MAX_PICTURE, |b| Raw::Bits(b.to_vec()))
    } else {
        None
    };
    let after = unsafe { GetClipboardSequenceNumber() };
    Ok(raw.filter(|_| privacy.capturable(after, epoch)))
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

/// Put `content` on the clipboard again (`png`: a picture's file, when it is on disk).
fn restore(hwnd: HWND, formats: &Formats, privacy: &Privacy, content: &Content, png: Option<&[u8]>) -> Option<()> {
    let epoch = privacy.epoch.load(Ordering::Acquire);
    if epoch & 1 != 0 {
        return None;
    }
    let data: Vec<(u32, Global)> = match content {
        Content::Text(t) => {
            let bytes: Vec<_> = t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            vec![(CF_TEXT, Global::from_bytes(&bytes)?)]
        }
        // (1: DROPEFFECT_COPY, whether they were cut or copied then.)
        Content::Files(f) => vec![(CF_FILES, Global::from_bytes(&drop_of(f))?), (formats.effect, Global::from_bytes(&1u32.to_le_bytes())?)],
        Content::Picture(p) => {
            let png = p.png.as_deref().or(png)?;
            let bits = bits_of(png).inspect_err(|e| log::warn!("clipboard: a kept picture could not be read: {e}")).ok()?;
            vec![(formats.png, Global::from_bytes(png)?), (CF_BITMAP_BITS, Global::from_bytes(&bits)?)]
        }
    };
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
    data.into_iter().try_for_each(|(format, d)| d.offer(format))
}

/// Ctrl+V in window `to`, once it is in front (it was before the quick paste window came up).
fn paste_into(to: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let until = std::time::Instant::now() + Duration::from_millis(600);
    while unsafe { GetForegroundWindow() } != to {
        if std::time::Instant::now() > until {
            return log::info!("quick paste: the window did not come back in front; left on the clipboard");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
    };
    // (A modifier still held from the shortcut would make it another one.)
    let held = [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].into_iter().filter(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0).map(|k| key(k, true));
    let keys: Vec<INPUT> = held.chain([key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)]).collect();
    unsafe { SendInput(&keys, std::mem::size_of::<INPUT>() as i32) };
}

fn row_of(item: &Item) -> Row {
    let one_line = |t: &str, n: usize| t.chars().take(n).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let name = |p: &str| p.trim_end_matches('\\').rsplit('\\').next().unwrap_or(p).to_string();
    let (kind, preview, find) = match &item.content {
        Content::Text(t) => (Kind::Text, one_line(t.trim_start(), 180), t.chars().take(4000).collect::<String>()),
        Content::Picture(Picture { size: (w, h), .. }) => (Kind::Picture(*w, *h), String::new(), format!("{w}x{h} image picture obraz zdjęcie")),
        Content::Files(f) => (Kind::Files(f.len() - 1), name(&f[0]), f.iter().take(50).map(|p| name(p)).collect::<Vec<_>>().join(" ")),
    };
    let find = format!("{find} {}", item.app.as_ref().map_or("", |a| &a.name));
    let link = matches!(&item.content, Content::Text(t) if is_link(t));
    let waits = item.thumb.is_none() && !item.plain && kind != Kind::Text;
    Row { id: item.id, kind, preview, find: find.to_lowercase().into(), thumb: item.thumb.clone(), waits, pinned: item.pinned, link, at: item.at, amount: item.amount, app: item.app.clone() }
}

/// Room for a new one: the oldest that are not pinned go, by number and by the pictures' size.
fn trim(entries: &mut VecDeque<Item>, saved: bool) {
    let weight = |i: &Item| match &i.content {
        Content::Picture(p) => p.len,
        Content::Text(t) => t.len(),
        Content::Files(_) => 0,
    };
    let (many, much) = most(saved);
    while entries.len() > many {
        let Some(i) = entries.iter().rposition(|i| !i.pinned) else { break };
        entries.remove(i);
    }
    while entries.iter().map(weight).sum::<usize>() > much {
        // (Never the one just copied.)
        // (Short texts take no room worth it.)
        let Some(i) = entries.iter().rposition(|i| !i.pinned && weight(i) > 4096).filter(|i| *i > 0) else { break };
        entries.remove(i);
    }
}

fn publish(gen: u64, entries: &VecDeque<Item>, message: Option<&'static str>) {
    let rows = entries.iter().map(row_of).collect();
    post_widget(Got::Clipboard(gen, Snapshot { rows, message, copied: COPIED.load(Ordering::Relaxed) }));
}

/// The history itself: in memory, and on disk when it is saved.
struct History {
    items: VecDeque<Item>,
    store: store::Store,
    keep: Keep,
    /// Changed since it was written, and when first.
    dirty: Option<Instant>,
    /// An existing index/payload was busy. Pending captures stay in memory until IDs can be reconciled.
    retry_load: Option<Instant>,
    /// Whose small pictures are in memory, the last one made at the end.
    thumbs: VecDeque<u64>,
    next: u64,
}

impl History {
    fn open(dir: &Path, keep: Keep) -> History {
        let store = store::Store::new(dir);
        let (items, retry_load) = if keep == Keep::Session {
            store.clear();
            (VecDeque::new(), None)
        } else {
            store.used();
            match store.load_checked() {
                Ok(items) => (items, None),
                Err(e) => {
                    log::warn!("clipboard: saved history unavailable, keeping captures in memory: {e}");
                    (VecDeque::new(), Some(Instant::now()))
                }
            }
        };
        let next = items.iter().map(|i| i.id).max().map_or(1, |n| n.saturating_add(1));
        let mut h = History { items, store, keep, dirty: None, retry_load, thumbs: VecDeque::new(), next };
        h.tidy(now_s());
        h
    }

    fn saved(&self) -> bool {
        self.keep != Keep::Session
    }

    fn changed(&mut self) {
        if self.saved() {
            self.dirty.get_or_insert_with(Instant::now);
        }
    }

    /// What is too old or too much goes. Whether anything did.
    fn tidy(&mut self, now: u64) -> bool {
        let before = self.items.len();
        if let Keep::Days(d) = self.keep {
            // (A time still to come is from a clock that was set back since.)
            self.items.retain(|i| i.pinned || now.saturating_sub(i.at) < d * 86_400);
        }
        let saved = self.saved() && self.retry_load.is_none();
        trim(&mut self.items, saved);
        let went = self.items.len() < before;
        if went {
            self.changed();
        }
        went
    }

    /// Something was copied (again): it is the newest one.
    fn add(&mut self, content: Content, app: Option<Arc<AppInfo>>, now: u64) {
        let mut item = self.items.iter().position(|i| i.content == content).and_then(|i| self.items.remove(i)).unwrap_or_else(|| {
            self.next += 1;
            Item { id: self.next - 1, amount: content.amount(), content, thumb: None, plain: false, pinned: false, at: now, app: None }
        });
        (item.at, item.app) = (now, app.or(item.app));
        if item.thumb.is_none() && !item.plain {
            item.thumb = Thumb::of(&item.content, self.png(&item).as_deref());
            item.plain = item.thumb.is_none();
            self.thumbs.push_back(item.id);
        }
        if self.saved() && self.retry_load.is_none() {
            Self::put(&self.store, &mut item);
        }
        self.items.push_front(item);
        self.fewer_thumbs();
        self.tidy(now);
        self.changed();
    }

    /// A picture in memory goes to disk.
    fn put(store: &store::Store, item: &mut Item) {
        if let Content::Picture(p) = &mut item.content {
            if p.png.as_ref().is_some_and(|png| store.put(item.id, png)) {
                p.png = None;
            }
        }
    }

    /// The file of a picture that is on disk.
    fn png(&self, item: &Item) -> Option<Vec<u8>> {
        matches!(&item.content, Content::Picture(p) if p.png.is_none()).then(|| self.store.get(item.id)).flatten()
    }

    /// Make the small picture of `id`. Whether anything is new.
    fn thumb(&mut self, id: u64) -> bool {
        if self.retry_load.is_some() { return false; }
        let Some(i) = self.items.iter().position(|i| i.id == id && i.thumb.is_none() && !i.plain) else { return false };
        let png = self.png(&self.items[i]);
        let item = &mut self.items[i];
        item.thumb = Thumb::of(&item.content, png.as_deref());
        item.plain = item.thumb.is_none();
        self.thumbs.push_back(id);
        self.fewer_thumbs();
        true
    }

    fn fewer_thumbs(&mut self) {
        while self.thumbs.len() > MAX_THUMBS {
            let old = self.thumbs.pop_front();
            if let Some(i) = self.items.iter_mut().find(|i| Some(i.id) == old) {
                i.thumb = None;
            }
        }
    }

    fn set_keep(&mut self, keep: Keep) {
        let was = std::mem::replace(&mut self.keep, keep);
        match (was, keep) {
            (a, b) if a == b => {}
            // In memory only from now on: the pictures come back there.
            (_, Keep::Session) => {
                self.retry_load = None;
                trim(&mut self.items, false);
                for i in &mut self.items {
                    if let Content::Picture(p) = &mut i.content {
                        p.png = p.png.take().or_else(|| self.store.get(i.id));
                    }
                }
                self.items.retain(|i| !matches!(&i.content, Content::Picture(p) if p.png.is_none()));
                self.store.clear();
                self.dirty = None;
            }
            (Keep::Session, _) => {
                self.items.iter_mut().for_each(|i| Self::put(&self.store, i));
                self.dirty = Some(crate::beat::now());
            }
            _ => {}
        }
        self.tidy(now_s());
    }

    fn clear(&mut self) {
        self.items.clear();
        self.thumbs.clear();
        self.retry_load = None;
        // (At once: what is cleared is gone, whatever happens next.)
        self.store.clear();
        self.dirty = None;
    }

    fn publish(&self, gen: u64, message: Option<&'static str>) {
        if self.retry_load.is_some() {
            // Buffered IDs are provisional. Don't let a delayed command address a different item.
            publish(gen, &VecDeque::new(), Some("wClipUnavailable"));
        } else {
            publish(gen, &self.items, message);
        }
    }

    /// As soon as the old index is readable, replay new captures in chronological order through
    /// the normal deduplication, pin, retention and payload paths. Never write IDs while unknown.
    fn write(&mut self, now: bool) -> bool {
        let mut recovered = false;
        if let Some(last) = self.retry_load {
            if !now && last.elapsed() < Duration::from_secs(1) { return false; }
            self.retry_load = Some(Instant::now());
            let Ok(saved) = self.store.load_checked() else { return false };
            let pending = std::mem::replace(&mut self.items, saved);
            self.next = self.items.iter().map(|i| i.id).max().unwrap_or(0).saturating_add(1);
            self.thumbs.clear();
            self.retry_load = None;
            self.tidy(now_s());
            for i in pending.into_iter().rev() { self.add(i.content, i.app, i.at); }
            recovered = true;
        }
        if self.dirty.is_some_and(|t| now || t.elapsed() > Duration::from_secs(1)) {
            self.dirty = if !self.saved() || self.store.save(&self.items) { None } else { Some(Instant::now()) };
        }
        recovered
    }
}

fn command(history: &mut History, action: Command, hwnd: HWND, formats: &Formats, privacy: &Privacy) -> Option<&'static str> {
    if history.retry_load.is_some() && !matches!(&action, Command::Clear | Command::Keep(_)) {
        return Some("wClipUnavailable");
    }
    match action {
        Command::Clear => history.clear(),
        Command::Keep(keep) => history.set_keep(keep),
        Command::Remove(id) => {
            history.items.retain(|item| item.id != id);
            history.changed();
        }
        Command::Restore(id) | Command::Paste(id, _) if privacy.epoch.load(Ordering::Acquire) & 1 == 0 => {
            if let Some(i) = history.items.iter().position(|item| item.id == id) {
                let png = history.png(&history.items[i]);
                if restore(hwnd, formats, privacy, &history.items[i].content, png.as_deref()).is_none() {
                    return Some("wClipCopyFailed");
                }
                let mut item = history.items.remove(i).unwrap();
                item.at = now_s();
                history.items.push_front(item);
                history.changed();
                if let Command::Paste(_, to) = action {
                    paste_into(HWND(to as *mut _));
                } else {
                    COPIED.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        Command::Pin(id) if privacy.epoch.load(Ordering::Acquire) & 1 == 0 => {
            let limit = history.items.iter().filter(|item| item.pinned).count() >= MAX_PINS;
            if let Some(item) = history.items.iter_mut().find(|item| item.id == id) {
                if !item.pinned && limit {
                    return Some("wPinLimit");
                }
                item.pinned = !item.pinned;
                history.changed();
            }
        }
        _ => {}
    }
    None
}

fn listen(gen: u64, privacy: &Privacy, receive: mpsc::Receiver<Command>, dir: PathBuf, keep: Keep) {
    let _com = deskboxes_shell::com_mta();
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

    let mut history = History::open(&dir, keep);
    if !history.items.is_empty() || history.retry_load.is_some() {
        log::info!("clipboard: {} saved items", history.items.len());
        history.publish(gen, None);
    }
    let mut tidied = Instant::now();
    let mut pending: Option<(u32, u64, i32, Option<String>)> = None;
    let mut message = MSG::default();
    loop {
        let mut next = receive.recv_timeout(Duration::from_millis(if pending.is_some() { 30 } else { 100 }));
        if let Ok(Command::Thumb(id)) = next {
            // (All that are asked for by now, then one new list.)
            let mut new = history.thumb(id);
            next = loop {
                match receive.try_recv() {
                    Ok(Command::Thumb(id)) => new |= history.thumb(id),
                    Ok(other) => break Ok(other),
                    Err(mpsc::TryRecvError::Empty) => break Err(mpsc::RecvTimeoutError::Timeout),
                    Err(mpsc::TryRecvError::Disconnected) => break Err(mpsc::RecvTimeoutError::Disconnected),
                }
            };
            if new {
                history.publish(gen, None);
            }
        }
        match next {
            Ok(action) => {
                let clear = matches!(action, Command::Clear);
                let status = command(&mut history, action, hwnd, &formats, privacy);
                if clear {
                    // A queued clipboard update from before Clear must not bring an old item back.
                    privacy.ignore.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Release);
                    pending = None;
                }
                history.publish(gen, status);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        while unsafe { PeekMessageW(&mut message, Some(hwnd), 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_CLIPBOARDUPDATE {
                let seq = unsafe { GetClipboardSequenceNumber() };
                let epoch = privacy.epoch.load(Ordering::Acquire);
                pending = privacy.capturable(seq, epoch).then(|| (seq, epoch, 5, copied_in()));
            } else {
                unsafe { DispatchMessageW(&message) };
            }
        }
        if let Some((seq, epoch, attempts, app)) = pending.take() {
            match capture(hwnd, &formats, privacy, seq, epoch) {
                Ok(Some(content)) => {
                    history.add(content, app.map(|p| app_info(&p, None)), now_s());
                    history.publish(gen, None);
                }
                Err(()) if attempts > 0 => pending = Some((seq, epoch, attempts - 1, app)),
                _ => {}
            }
        }
        if tidied.elapsed() > Duration::from_secs(600) {
            tidied = Instant::now();
            if history.tidy(now_s()) {
                history.publish(gen, None);
            }
        }
        if history.write(false) { history.publish(gen, None); }
    }
    history.write(true);
    unsafe {
        let _ = RemoveClipboardFormatListener(hwnd);
        let _ = DestroyWindow(hwnd);
    }
}

/// The parts of the filters begin here (`Part::Tool`).
const SHOWS: u8 = 10;

/// What a widget shows of the history.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) enum Show {
    #[default]
    All,
    Text,
    Pictures,
    Links,
    Files,
    Pinned,
}

impl Show {
    pub const ALL: [Show; 6] = [Show::All, Show::Text, Show::Pictures, Show::Links, Show::Files, Show::Pinned];

    pub fn label(self) -> &'static str {
        ["wClipAll", "wClipTexts", "wClipPictures", "wClipLinks", "wClipFiles", "wClipPinned"][self as usize]
    }

    fn icon(self) -> &'static icons::Icon {
        [&icons::LIST, &icons::TEXT_T, &icons::IMAGE, &icons::LINK, &icons::DOCUMENT, &icons::PIN][self as usize]
    }

    fn has(self, r: &Row) -> bool {
        match self {
            Show::All => true,
            // (Links are text too.)
            Show::Text => r.is_text(),
            Show::Pictures => matches!(r.kind, Kind::Picture(..)),
            Show::Links => r.link,
            Show::Files => matches!(r.kind, Kind::Files(_)),
            Show::Pinned => r.pinned,
        }
    }
}

/// How long "Copied" is there.
const TOAST_S: f32 = 2.2;
/// Between two rows.
const GAP: f32 = 4.0;
/// A row's first line (where it is from, how much it is and how old), down to what was copied.
const ABOUT: f32 = 30.0;
/// One line of what was copied, and the room under it.
const LINE: f32 = 20.0;
const UNDER: f32 = 10.0;
/// From a row's side to what is in it.
const PAD: f32 = win::TILE;
/// The button that pins it, beside its age.
const PIN: f32 = 22.0;
/// A row with one line, with the gap under it: what the wheel scrolls.
const ROW: f32 = ABOUT + LINE + UNDER + GAP;
/// The filters over the list of the large widget.
const SHOWS_H: f32 = 34.0;

fn is_small(rc: Rect) -> bool {
    rc.w < 200.0
}

/// What it is called in its header.
fn clip_name(rc: Rect) -> &'static str {
    if is_small(rc) { "wClipboardShort" } else { "wClipboard" }
}

/// Room for the filters, and for larger pictures.
fn is_large(rc: Rect) -> bool {
    !is_small(rc) && rc.h >= 280.0
}

fn list_y(rc: Rect) -> f32 {
    HEADER + if is_large(rc) { SHOWS_H } else { 0.0 }
}

/// The room for rows, between the heading and the message or the bottom.
fn list_room(rc: Rect, message: bool) -> f32 {
    rc.h - list_y(rc) - if message { 40.0 } else { win::TILE }
}

/// How high a picture's preview is.
fn preview_h(rc: Rect) -> f32 {
    if is_small(rc) { 60.0 } else if is_large(rc) { 120.0 } else { 66.0 }
}

/// The rows (`heights`, each with the gap under it), scrolled by `off`, that show in `room` (the first and
/// last maybe in part): which, and where.
fn placed(heights: &[f32], off: f32, rc: Rect, room: f32) -> Vec<(usize, Rect)> {
    let top = list_y(rc);
    let mut y = top - off;
    let mut v = vec![];
    for (i, h) in heights.iter().enumerate() {
        if y >= list_view(rc, room).bottom() {
            break;
        }
        if y + h - GAP > top {
            v.push((i, Rect::new(win::TILE, y, rc.w - 2.0 * win::TILE, h - GAP)));
        }
        y += h;
    }
    v
}

/// Where it comes to rest. (The gap under the last row is no part of the list.)
fn stops(heights: &[f32], room: f32) -> Vec<f32> {
    list_stops(heights.iter().copied(), room + GAP)
}

fn furthest(heights: &[f32], room: f32) -> f32 {
    stops(heights, room).pop().unwrap_or_default()
}

/// Where the rows show: to the widget's edge, or to the message under them.
fn list_view(rc: Rect, room: f32) -> Rect {
    let view = Rect::new(0.0, list_y(rc), rc.w, room);
    if view.bottom() + win::TILE + 0.5 < rc.h { view } else { to_edge(view, rc.h) }
}

/// The button that opens the history with a search field.
fn find_rect(rc: Rect, glass: bool) -> Rect {
    win::head_button_on(rc, 0, glass)
}

/// The button that clears it, beside that one.
fn clear_rect(rc: Rect, glass: bool) -> Rect {
    win::head_button_on(rc, 1, glass)
}

/// What they are on in the style Glass (the small one has a disc).
pub(super) fn tray_at(rc: Rect) -> Option<Rect> {
    let first = if is_large(rc) { clear_rect(rc, true) } else { show_rect(rc, true) };
    (!is_small(rc)).then(|| win::tray(first, find_rect(rc, true)))
}

/// The medium widget's button for what it shows: the large one has the filters themselves.
fn show_rect(rc: Rect, glass: bool) -> Rect {
    win::head_button_on(rc, 2, glass)
}

impl App {
    pub fn clip_privacy_changed(&self) {
        if let Some((_, privacy)) = &self.wid.clip.worker {
            privacy.set(self.clip_paused());
        }
    }

    fn clip_shows(&self, id: u32) -> Show {
        self.wid.clip.shows.get(&id).copied().unwrap_or_default()
    }

    /// The rows widget `id` shows.
    fn clip_list(&self, id: u32) -> Vec<&Row> {
        let (show, words) = (self.clip_shows(id), self.clip_words(id).unwrap_or_default());
        self.wid.clip.snapshot.rows.iter().filter(|r| show.has(r) && r.matches(&words)).collect()
    }

    /// Widget `id` shows something else of it from now on.
    fn clip_show(&mut self, id: u32, show: Show) {
        if self.clip_shows(id) != show {
            self.clip_rows_change(id, |app| {
                app.wid.clip.shows.insert(id, show);
                app.widget_scroll_jump(id, 0.0);
            });
        }
    }

    /// The choices of what it shows, for a menu.
    pub(super) fn clip_show_menu(&self, id: u32) -> Vec<serde_json::Value> {
        let now = self.clip_shows(id);
        Show::ALL.iter().enumerate().map(|(i, s)| serde_json::json!({ "id": format!("dbx.w.clip.{i}:{id}"), "text": self.widget_label(s.label()), "radio": true, "checked": *s == now })).collect()
    }

    /// One of them was picked.
    pub(super) fn clip_show_picked(&mut self, id: u32, nth: &str) {
        if let Some(show) = nth.parse::<usize>().ok().and_then(|i| Show::ALL.get(i)) {
            self.clip_show(id, *show);
        }
    }

    /// How high the rows `list` of a widget are.
    fn clip_heights(&self, list: &[&Row], rc: Rect) -> Vec<f32> {
        let width = rc.w - 2.0 * win::TILE - 2.0 * PAD;
        let two = |r: &Row| r.is_text() && *self.wid.clip.long.borrow_mut().entry((r.id, width as u32)).or_insert_with(|| self.win_width(&r.preview, Type::Item) > width);
        list.iter().map(|r| ABOUT + GAP + if r.shows_picture() { preview_h(rc) + 8.0 } else { UNDER + if two(r) { 2.0 * LINE } else { LINE } }).collect()
    }

    /// The room the rows of a widget have, and how far they scroll.
    fn clip_room(&self, id: u32, rc: Rect) -> (f32, f32) {
        let room = list_room(rc, self.wid.clip.snapshot.message.is_some());
        (room, furthest(&self.clip_heights(&self.clip_list(id), rc), room))
    }

    /// The large widget's filters: icons, the chosen one with its name.
    fn clip_show_rects(&self, id: u32) -> [(Show, Rect); 6] {
        let now = self.clip_shows(id);
        // (Its first icon, not what is filled while it is pointed at, starts where everything does.)
        let mut x = EDGE - 8.0;
        Show::ALL.map(|s| {
            let w = if s == now { 38.0 + self.win_width(self.widget_label(s.label()), Type::Body).ceil() } else { 34.0 };
            let at = Rect::new(x, HEADER - 2.0, w, 30.0);
            x += w + 2.0;
            (s, at)
        })
    }

    /// The list's scroll bar in a widget's own `rc` (its edge is the widget's, not the text's).
    fn clip_track(&self, w: &Widget, rc: Rect) -> Option<Track> {
        if self.clip_hidden() {
            return None;
        }
        let (room, max) = self.clip_room(w.id, rc);
        win::track(w, rc, true, (list_y(rc), room), max, self.scrolled(w.id, max))
    }

    /// What widget `id` shows of it (one without a background is drawn again only when this changes).
    pub(super) fn clip_sig(&self, id: u32) -> String {
        let s = &self.wid.clip.snapshot;
        let rows: Vec<_> = self.clip_list(id).iter().map(|r| (r.id, r.pinned, r.thumb.is_some())).collect();
        format!("{rows:?}{:.3}{}{:?}{:?}{:.2}", self.anim_t(id, "rows"), self.clip_find_sig(id), self.clip_shows(id), s.message, self.bar_hot(crate::scrollbar::Bar::Widget(id)))
    }

    /// The same where it is on the screen.
    pub(crate) fn widget_track(&self, id: u32) -> Option<Track> {
        let w = self.widget_by_id(id)?;
        let at = super::inner(w, self.widget_rect(w));
        let rc = Rect::new(0.0, 0.0, at.w, at.h);
        let t = match w.kind.as_str() {
            "clipboard" => self.clip_track(w, rc)?,
            "bluetooth" => self.bluetooth_track(w, rc)?,
            "controls" => self.controls_track(w, rc)?,
            "notes" | "todo" => self.notes_track(w, rc)?,
            "stocks" => self.stocks_track(w, rc)?,
            _ => return None,
        };
        Some(Track { zone: t.zone.offset(at.x, at.y), y: t.y + at.y, edge: t.edge + at.x, ..t })
    }

    /// The widget whose scroll bar is under `p`.
    pub(crate) fn widget_bar_at(&self, p: Pt) -> Option<u32> {
        if !self.over_widget_layer(p) {
            return None;
        }
        self.widget_at(p).filter(|id| self.widget_track(*id).is_some_and(|t| t.zone.contains(p)))
    }

    /// Its thumb is dragged: the list is there at once.
    pub(crate) fn widget_scroll_jump(&mut self, id: u32, to: f32) {
        self.wid.scroll.entry(id).or_default().go(to, 0.0);
    }

    /// The wheel over the list, a row a notch.
    pub(super) fn clip_wheel(&mut self, w: &Widget, notches: f32) -> bool {
        let (iw, ih) = super::inner_dims(w);
        let rc = Rect::new(0.0, 0.0, iw, ih);
        let stops = stops(&self.clip_heights(&self.clip_list(w.id), rc), self.clip_room(w.id, rc).0);
        !self.clip_hidden() && self.wheel_rows(w.id, notches, &stops, ROW)
    }

    /// Every list of them back at its start.
    fn clip_home(&mut self) {
        let ids: Vec<u32> = self.shown_widgets().filter(|w| w.kind == "clipboard").map(|w| w.id).collect();
        for id in ids {
            self.scroll_widget(id, 0.0);
        }
    }

    pub(super) fn clip_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if self.clip_hidden() {
            return vec![];
        }
        let ((room, max), list) = (self.clip_room(w.id, rc), self.clip_list(w.id));
        let mut parts = Vec::new();
        let view = list_view(rc, room);
        for (i, at) in placed(&self.clip_heights(&list, rc), self.scrolled(w.id, max), rc, room) {
            let row = list[i];
            let Some(seen) = in_view(at, view) else { continue };
            // (The pin first: it lies on the row.)
            if let Some(pin) = in_view(self.clip_pin_rect(row, at), view) {
                parts.push((pin, Part::Clip(row.id, true)));
            }
            parts.push((seen, Part::Clip(row.id, false)));
        }
        if !self.wid.clip.snapshot.rows.is_empty() {
            if self.clip_finding(w.id) {
                parts.push((self.find_close(rc), Part::Tool(find::CLOSE)));
                parts.push((self.find_field(rc).0, Part::Tool(find::FIELD)));
            } else {
                if !is_small(rc) {
                    parts.push((clear_rect(rc, super::is_glass(w)), Part::Tool(0)));
                }
                parts.push((find_rect(rc, super::is_glass(w)), Part::Tool(1)));
                if !is_small(rc) && !is_large(rc) {
                    parts.push((show_rect(rc, super::is_glass(w)), Part::Tool(2)));
                }
            }
            if is_large(rc) {
                parts.extend(self.clip_show_rects(w.id).map(|(s, at)| (at, Part::Tool(SHOWS + s as u8))));
            }
        }
        parts
    }

    /// The history as it is now (nothing in privacy mode).
    pub(crate) fn clip_rows(&self) -> &[Row] {
        if self.clip_hidden() { &[] } else { &self.wid.clip.snapshot.rows }
    }

    /// Paste one of the history into window `to`.
    pub(crate) fn clip_paste(&self, id: u64, to: isize) {
        self.clip_send(Command::Paste(id, to));
    }

    pub(crate) fn clip_copy(&self, id: u64) {
        self.clip_send(Command::Restore(id));
    }

    pub(crate) fn clip_remove(&self, id: u64) {
        self.clip_send(Command::Remove(id));
    }

    pub(crate) fn clip_pin(&self, id: u64) {
        self.clip_send(Command::Pin(id));
    }

    fn clip_send(&self, c: Command) {
        if let Some((worker, _)) = self.wid.clip.worker.as_ref().filter(|_| !self.clip_hidden()) {
            let _ = worker.send(c);
        }
    }

    pub(crate) fn clip_label(&self, row: &Row) -> String {
        row.label(self.widget_label("wClipPicture"), self.widget_label("wClipMore"))
    }

    /// How old a row is, in as few signs as there can be.
    fn clip_age(&self, row: &Row) -> String {
        let n = |key: &str, n: u64| self.widget_label(key).replace("{n}", &n.to_string());
        match now_s().saturating_sub(row.at) {
            0..60 => self.widget_label("wClipAgeNow").to_string(),
            s @ 60..3600 => n("wClipAgeMinutes", s / 60),
            s @ 3600..86_400 => n("wClipAgeHours", s / 3600),
            s => n("wClipAgeDays", s / 86_400),
        }
    }

    /// The button that pins a row, left of its age.
    fn clip_pin_rect(&self, row: &Row, at: Rect) -> Rect {
        let age = self.win_width(&self.clip_age(row), Type::Caption);
        Rect::new((at.right() - PAD - age - 4.0 - PIN).floor(), at.y + 6.0, PIN, PIN)
    }

    /// Where a row is from; how old it is; and how much.
    fn clip_about(&self, row: &Row) -> (Option<String>, String, Option<String>) {
        let l = |key| self.widget_label(key);
        let n = |key: &str, n: u64| self.widget_label(key).replace("{n}", &n.to_string());
        let old = match now_s().saturating_sub(row.at) {
            0..60 => l("wClipNow").to_string(),
            s @ 60..3600 => n("wClipMinutes", s / 60),
            s @ 3600..86_400 => n("wAiHoursAgo", s / 3600),
            86_400..172_800 => l("wAiDayAgo").to_string(),
            s => n("wAiDaysAgo", s / 86_400),
        };
        let app = row.app.as_ref().map(|a| if a.is_explorer() { l("wClipExplorer").to_string() } else { a.name.clone() }).filter(|a| !a.is_empty());
        let size = match (row.kind, row.amount) {
            (_, 0) => None,
            (Kind::Text, 1) => Some(l("wClipOneSign").to_string()),
            (Kind::Text, a) => Some(n("wClipSigns", a)),
            (_, a) => Some(crate::peek::size_text(a)),
        };
        (app, old, size)
    }

    /// The icon of the app a row is from, its left edge at `x` and its middle at `cy`. Where what follows begins.
    fn clip_app_icon(&self, dc: &Dc, row: &Row, x: f32, cy: f32, gray: bool) -> r::R<f32> {
        let Some((app, img)) = row.app.as_ref().and_then(|a| Some((a, a.icon.as_ref()?))) else { return Ok(x) };
        let known = self.wid.clip.apps.borrow().get(&(app.path.clone(), gray)).cloned();
        let icon = match known {
            Some(b) => b,
            None => {
                let b = if gray { self.gpu.bitmap(&super::gfx::grayed(img))? } else { self.gpu.bitmap(img)? };
                self.wid.clip.apps.borrow_mut().insert((app.path.clone(), gray), b.clone());
                b
            }
        };
        r::draw_bitmap(dc, &icon, r::rect(x, (cy - 7.0).round(), 14.0, 14.0), 1.0);
        Ok(x + 19.0)
    }

    /// All that in one line with the app's icon before it, its middle at `cy` (quick paste).
    pub(crate) fn clip_about_line(&self, dc: &Dc, row: &Row, x: f32, cy: f32, right: f32, ink: r::Color) -> r::R<()> {
        let (app, old, size) = self.clip_about(row);
        let x = self.clip_app_icon(dc, row, x, cy, false)?;
        let all = app.into_iter().chain([old]).chain(size).collect::<Vec<_>>().join(" \u{B7} ");
        self.win_text(dc, &all, Type::Caption, x, cy, 0.0, right - x, ink).map(|_| ())
    }

    /// `s` in two lines at most: apart at a space, else where an address or a long word can be.
    fn clip_lines(&self, s: &str, width: f32) -> [String; 2] {
        if self.win_width(s, Type::Item) <= width {
            return [s.into(), String::new()];
        }
        let ends: Vec<usize> = s.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        let fits = ends.partition_point(|&e| self.win_width(&s[..e], Type::Item) <= width).max(1);
        let end = ends[fits - 1];
        let near = |c: &[char]| s[..end].rfind(c).map(|i| i + 1).filter(|i| *i > end * 3 / 5);
        let at = near(&[' ']).or_else(|| near(&['/', '-', '?', '&', '\\', '_', '.'])).unwrap_or(end);
        [s[..at].trim_end().into(), s[at..].trim_start().into()]
    }

    /// All of a picture in `at`, as large as fits (never larger than it is), on a darker ground.
    fn clip_preview(&self, dc: &Dc, row: &Row, at: Rect, look: &Look) -> r::R<()> {
        let rad = look.in_tile(PAD);
        r::fill_round(dc, super::rf(at), rad, if look.light { r::rgba(0, 0, 0, 0.05) } else { r::rgba(0, 0, 0, 0.22) })?;
        let Some(b) = self.clip_thumb(row) else {
            return self.icon(dc, &icons::IMAGE, at.x + at.w / 2.0, at.y + at.h / 2.0, look.fg3);
        };
        let s = unsafe { b.GetSize() };
        let (iw, ih) = (s.width.max(1.0), s.height.max(1.0));
        let whole = if let Kind::Picture(w, _) = row.kind { w as f32 / iw } else { 1.0 };
        let k = (at.w / iw).min(at.h / ih).min(whole.max(1.0 / self.scale));
        let (w, h) = (iw * k, ih * k);
        let to = Rect::new(at.x + (at.w - w) / 2.0, at.y + (at.h - h) / 2.0, w, h);
        super::gfx::round_clipped(dc, &self.gpu.factory, to, rad.min(w.min(h) * 0.5), || {
            r::draw_bitmap(dc, &b, super::rf(to), 1.0);
            Ok(())
        })
    }

    /// A picture's small one, for the graphics device. (None yet: it is asked for.)
    pub(crate) fn clip_thumb(&self, row: &Row) -> Option<r::Bitmap> {
        if row.waits && self.wid.clip.asked.borrow_mut().insert(row.id) {
            self.clip_send(Command::Thumb(row.id));
        }
        let img = &row.thumb.as_ref()?.img;
        if let Some(b) = self.wid.clip.thumbs.borrow().get(&row.id) {
            return Some(b.clone());
        }
        let b = self.gpu.bitmap(img).ok()?;
        self.wid.clip.thumbs.borrow_mut().insert(row.id, b.clone());
        Some(b)
    }

    /// A row's mark: its picture or icon, or (none yet) what kind it is. (A text has none: a page
    /// beside it would say it is a file.)
    pub(crate) fn clip_mark(&self, dc: &Dc, row: &Row, at: Rect, ink: r::Color) -> r::R<()> {
        if row.kind == Kind::Text {
            return Ok(());
        }
        let Some(b) = self.clip_thumb(row) else {
            return self.glyph(dc, row.glyph(), at.h.min(30.0) * 0.62, at.x + at.w / 2.0, at.y + at.h / 2.0, ink);
        };
        let s = unsafe { b.GetSize() };
        let (kw, kh) = (at.w / s.width.max(1.0), at.h / s.height.max(1.0));
        // (A picture fills its place, cut to it; an icon is all there.)
        let k = if row.is_picture() { kw.max(kh) } else { kw.min(kh) };
        let (w, h) = (s.width * k, s.height * k);
        let to = r::rect(at.x + (at.w - w) / 2.0, at.y + (at.h - h) / 2.0, w, h);
        if !row.is_picture() {
            r::draw_bitmap(dc, &b, to, 1.0);
            return Ok(());
        }
        super::gfx::round_clipped(dc, &self.gpu.factory, at, 4.0, || {
            r::draw_bitmap(dc, &b, to, 1.0);
            Ok(())
        })
    }

    /// What a button that is only an icon does: its tooltip. (By every kind of part, with no "the others have
    /// none": the pen and the copy of a note had none for weeks. What has words of its own says it already.)
    pub(crate) fn widget_tip(&self, id: u32, part: Part) -> Option<&'static str> {
        let kind = self.widget_by_id(id)?.kind.as_str();
        let on = self.wid.bluetooth.now.power == super::bluetooth::Power::On;
        let key = match part {
            Part::Prev | Part::Next => if part == Part::Prev { "wPhotoPrev" } else { "wPhotoNext" },
            Part::Play => if self.wid.media.now.as_ref()?.shows_playing() { "wPause" } else { "wPlay" },
            Part::Clip(item, true) => if self.wid.clip.snapshot.rows.iter().any(|r| r.id == item && r.pinned) { "wUnpin" } else { "wPin" },
            Part::Clip(_, false) => return None,
            Part::Del(_) => "wDeleteTask",
            Part::Drive(_) => return self.controls_tip(part).map(|key| self.widget_label(key)),
            Part::Device(k) => self.wid.bluetooth.click_does(k)?,
            // (The plus of To do. The others are buttons with words.)
            Part::Setup => if kind == "todo" && !self.todo_adds(id) { "wAddTask" } else { return None },
            Part::Tool(k) => match (kind, k) {
                ("clipboard", 0) => "wClearClipboard",
                ("clipboard", 1) => "wClipFind",
                ("clipboard", 2) => "wClipShow",
                ("clipboard", find::CLOSE) => "wClipFindEnd",
                ("clipboard", find::FIELD) => return None,
                ("clipboard", k) => Show::ALL.get(k.checked_sub(SHOWS)? as usize).filter(|s| **s != self.clip_shows(id))?.label(),
                ("bluetooth", 0) => if on { "wBtPowerOff" } else { "wBtPowerOn" },
                ("bluetooth", 1) => "wBtAdd",
                ("media", 0) => "wLyricsBack",
                ("notes", 0) => "wEditNote",
                ("notes", 1) => "wCopyNote",
                ("github", 0) => "wRefresh",
                ("controls", 2) => "wBack",
                ("controls", _) => return self.controls_tip(part).map(|key| self.widget_label(key)),
                ("ai", 2) => "wRefresh",
                (kind, k) => {
                    debug_assert!(false, "{kind}: button {k} has no tooltip");
                    return None;
                }
            },
            Part::Today | Part::Day(_) | Part::Row(_) | Part::Check(_) | Part::Timeline | Part::Title | Part::Pick(_) | Part::Slider(_) | Part::Output(_) | Part::Notify(_) => return None,
        };
        Some(self.widget_label(key))
    }

    /// Clear the history, pinned items too: asked first, as there is no way back.
    fn clip_clear_ask(&mut self) {
        if self.wid.clip.snapshot.rows.is_empty() {
            return;
        }
        let text = |key| deskboxes_i18n::settings_text(self.lang, key);
        let body = serde_json::json!({ "kind": "confirm", "title": text("askClearClip"), "body": text("askClearClipBody"), "ok": text("okClear"), "cancel": text("dlgCancel"), "danger": true });
        self.open_dialog(crate::pages::Ask::ClearClipboard, body);
    }

    /// (Tests: `n` rows in the history, every third one a picture.)
    #[cfg(all(debug_assertions, feature = "settings-check"))]
    pub(crate) fn clip_for_test(&mut self, n: usize) {
        let picture = || Thumb { img: IconImage { w: 82, h: 70, bgra: (0..70 * 82).flat_map(|i| [(i / 82 * 3) as u8, 90, (i % 82 * 3) as u8, 255]).collect() }, picture: true };
        self.wid.clip.snapshot.rows = (0..n as u64)
            .map(|id| {
                let shown = id % 3 == 2;
                let content = if shown { Content::Files(vec!["C:\\picture.png".into()]) } else { Content::Text(format!("Copied text number {id}")) };
                row_of(&Item { id, content, thumb: shown.then(|| Arc::new(picture())), plain: false, pinned: id == 0, at: now_s(), amount: 21, app: None })
            })
            .collect();
    }

    /// Clear it now (it was asked, here or in Settings).
    pub(crate) fn clip_clear(&mut self) {
        self.clip_home();
        self.clip_send(Command::Clear);
    }

    pub(super) fn clip_click(&mut self, id: u32, part: Part) {
        let action = match part {
            Part::Tool(2) => return self.clip_show_open(id),
            Part::Tool(i) if i >= SHOWS => return self.clip_show_picked(id, &(i - SHOWS).to_string()),
            Part::Tool(1) => return self.clip_find_open(id),
            Part::Tool(find::CLOSE) => return self.clip_find_close(),
            Part::Tool(0) => return self.clip_clear_ask(),
            Part::Clip(item, false) if !self.clip_hidden() => {
                self.wid.clip.picked = Some(id);
                self.clip_home();
                Command::Restore(item)
            }
            Part::Clip(id, true) if !self.clip_hidden() => Command::Pin(id),
            _ => return,
        };
        if let Some((worker, _)) = &self.wid.clip.worker {
            let _ = worker.send(action);
        }
    }

    /// What was picked is on the clipboard now: the widget it was picked in says so.
    pub(super) fn clip_copied(&mut self) {
        if let Some(id) = self.wid.clip.picked.take() {
            self.anim_start(id, "copied", TOAST_S);
        }
    }

    /// "Copied", over the lower end of the list: up from below, for as long as the line under it says, and down.
    fn paint_clip_copied(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let part = self.anim_t(w.id, "copied");
        if part >= 1.0 {
            return Ok(());
        }
        let t = part * TOAST_S;
        let (come, go) = (crate::app::ease_out(t / crate::pace::NORMAL), ((t - (TOAST_S - crate::pace::NORMAL)) / crate::pace::NORMAL).clamp(0.0, 1.0));
        let (there, lower) = if self.moves(w) { (come * (1.0 - go), (1.0 - come) * 20.0 + go * go * 10.0) } else { (1.0, 0.0) };
        if there <= 0.002 {
            return Ok(());
        }
        let text = self.widget_label(if is_small(rc) { "wClipCopiedShort" } else { "wClipCopied" });
        let wide = (self.win_width(text, Type::Body) + 52.0).ceil();
        let at = Rect::new(((rc.w - wide) / 2.0).round(), rc.h - 12.0 - 36.0 + lower, wide, 36.0);
        if there < 0.998 {
            r::push_layer(dc, super::rf(at.inflate(20.0)), there)?;
        }
        let res = win::flyout(dc, at, 6.0, look.light).and_then(|on| {
            if self.moves(w) {
                super::gfx::round_clipped(dc, &self.gpu.factory, at, 6.0, || r::fill_rect(dc, super::rf(Rect::new(at.x, at.bottom() - 2.0, at.w * (1.0 - part), 2.0)), on.accent))?;
            }
            let cy = at.y + at.h / 2.0;
            self.glyph(dc, "\u{E73E}", 14.0, at.x + 21.0, cy, on.accent)?;
            self.win_text(dc, text, Type::Body, at.x + 38.0, cy, 0.0, wide, on.fg).map(|_| ())
        });
        if there < 0.998 {
            r::pop_layer(dc);
        }
        res
    }

    /// The menu of what it shows, under its button.
    fn clip_show_open(&mut self, id: u32) {
        let Some(w) = self.widget_by_id(id) else { return };
        let at = super::inner(w, self.widget_rect(w));
        let button = show_rect(Rect::new(0.0, 0.0, at.w, at.h), super::is_glass(w));
        let under = Pt { x: at.x + button.x, y: at.y + button.bottom() + 4.0 };
        self.pages.menu_own = Some(self.clip_show_menu(id));
        self.show_menu(crate::app::Hit::Empty, under, false, None);
    }

    fn paint_clip_rows(&self, dc: &Dc, w: &Widget, rc: Rect, off: f32, room: f32, look: &Look) -> r::R<()> {
        let list = self.clip_list(w.id);
        for (n, (row, at, a)) in self.clip_rows_at(w.id, &list, rc, off, room).into_iter().enumerate() {
            if a < 0.998 {
                r::push_layer(dc, super::rf(at.inflate(1.0)), a)?;
            }
            let res = self.paint_clip_row(dc, w, row, at, (is_small(rc), n == 0), look);
            if a < 0.998 {
                r::pop_layer(dc);
            }
            res?;
        }
        Ok(())
    }

    /// Where it is from and how old it is, and under that what was copied, as wide as the row.
    fn paint_clip_row(&self, dc: &Dc, w: &Widget, row: &Row, at: Rect, (small, first): (bool, bool), look: &Look) -> r::R<()> {
        let hot = self.widget_hot(w.id, Part::Clip(row.id, true));
        // (Only a pinned one keeps its pin: the others show theirs while they are pointed at.)
        let near = hot.max(self.widget_hot(w.id, Part::Clip(row.id, false)));
        self.win_list_card(dc, at, near.max(f32::from(self.clip_chosen(w.id) == Some(row.id))), first, look)?;
        if self.clip_chosen(w.id) == Some(row.id) {
            // (As Windows marks the chosen row of a list.)
            r::fill_round(dc, super::rf(Rect::new(at.x, at.y + at.h / 2.0 - 8.0, 3.0, 16.0)), 1.5, look.accent)?;
        }
        let (left, right, cy) = (at.x + PAD, at.right() - PAD, at.y + 17.0);
        self.win_text(dc, &self.clip_age(row), Type::Caption, right, cy, 1.0, right - left, look.fg2)?;
        let pin = self.clip_pin_rect(row, at);
        let ink = super::gfx::mix(look.fg2, look.fg, hot);
        let (icon, ink) = if row.pinned { (&icons::PIN_ON, look.accent) } else { (&icons::PIN, super::gfx::alpha(ink, ink.a * near)) };
        self.win_row(dc, pin, hot, false, look)?;
        self.icon_sized(dc, icon, 16.0, pin.x + PIN / 2.0, cy, ink)?;

        let mut x = self.clip_app_icon(dc, row, left, cy, look.mono)?;
        // (The small one has only room for the app's icon.)
        if !small {
            if row.link {
                let tag = self.widget_label("wClipLink");
                let chip = Rect::new(x, cy - 8.0, self.win_width(tag, Type::Caption).ceil() + 10.0, 16.0);
                if look.glass {
                    r::fill_round(dc, super::rf(chip), 8.0, super::gfx::alpha(look.fg, 0.14))?;
                } else {
                    r::fill_round(dc, super::rf(chip), 3.0, win::control(look.light, 0.0))?;
                    r::stroke_round(dc, super::rf(chip.inflate(-0.5)), 2.5, look.line, 1.0)?;
                }
                self.win_text(dc, tag, Type::Caption, chip.x + 5.0, cy, 0.0, chip.w, look.fg)?;
                x = chip.right() + 6.0;
            }
            let (app, _, size) = self.clip_about(row);
            let what = match row.kind {
                Kind::Picture(w, h) => Some(format!("{w} \u{D7} {h}")),
                // (Its preview is there in place of its name.)
                Kind::Files(_) if row.shows_picture() => Some(self.clip_label(row)),
                _ => None,
            };
            let about = app.into_iter().chain(what).chain(size).collect::<Vec<_>>().join(" \u{B7} ");
            self.win_text(dc, &about, Type::Caption, x, cy, 0.0, pin.x - 2.0 - x, look.fg2)?;
        }

        let y = at.y + ABOUT;
        if row.shows_picture() {
            return self.clip_preview(dc, row, Rect::new(at.x + 8.0, y, at.w - 16.0, at.bottom() - 8.0 - y), look);
        }
        let line = |i: f32| y + (i + 0.5) * LINE;
        if !row.is_text() {
            self.clip_mark(dc, row, Rect::new(left, line(0.0) - 8.0, 16.0, 16.0), look.fg2)?;
            return self.win_text(dc, &self.clip_label(row), Type::Item, left + 22.0, line(0.0), 0.0, right - left - 22.0, look.fg).map(|_| ());
        }
        let two = at.h > ABOUT + UNDER + 1.5 * LINE;
        let lines = if two { self.clip_lines(&row.preview, right - left) } else { [row.preview.clone(), String::new()] };
        for (i, l) in lines.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
            self.win_text(dc, l, Type::Item, left, line(i as f32), 0.0, right - left, look.fg)?;
        }
        Ok(())
    }

    /// The large widget's filters, as WinUI's SelectorBar: a line in the accent color under the chosen one.
    fn paint_clip_shows(&self, dc: &Dc, w: &Widget, look: &Look) -> r::R<()> {
        let now = self.clip_shows(w.id);
        for (s, at) in self.clip_show_rects(w.id) {
            let hot = self.widget_hot(w.id, Part::Tool(SHOWS + s as u8));
            // (On glass the chosen one has a pill of its own in place of the line.)
            self.win_row(dc, if look.glass { Rect::new(at.x, at.y + 1.0, at.w, at.h - 4.0) } else { at }, hot, look.glass && s == now, look)?;
            let (cx, cy) = (at.x + 17.0, at.y + at.h / 2.0 - 1.0);
            self.icon(dc, s.icon(), cx, cy, if s == now { look.fg } else { look.fg2 })?;
            if s == now {
                self.win_text(dc, self.widget_label(s.label()), Type::Body, at.x + 32.0, cy, 0.0, at.w, look.fg)?;
                if !look.glass {
                    r::fill_round(dc, super::rf(Rect::new(at.x + at.w / 2.0 - 8.0, at.bottom() - 3.0, 16.0, 3.0)), 1.5, look.accent)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn paint_clip(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let find = !self.clip_hidden() && !self.wid.clip.snapshot.rows.is_empty();
        // (The small one has its name instead of the button that clears it: that is in its settings too.)
        let (small, large, show) = (is_small(rc), is_large(rc), self.clip_shows(w.id));
        let g = look.glass;
        let last = if small { find_rect(rc, g) } else if large { clear_rect(rc, g) } else { show_rect(rc, g) };
        // (Searched: the field takes the place of its buttons, and of its name where there is not room for both.)
        let out = if find { self.clip_find_out(w.id) } else { 0.0 };
        let (field, whole) = self.find_field(rc);
        let left = if whole { 1.0 - out } else { 1.0 };
        if left > 0.0 {
            let there = Look { fg: super::gfx::alpha(look.fg, look.fg.a * left), icon: look.icon.map(|c| super::gfx::alpha(c, c.a * left)), ..look.clone() };
            self.win_header(dc, &icons::CLIPBOARD, self.widget_label(clip_name(rc)), if find { last.x } else { rc.w - EDGE }, &there)?;
        }
        if out > 0.0 {
            self.paint_clip_find(dc, w, rc, out, look)?;
        }
        if find {
            // (On glass they are on one tray, the search of the small one on a disc.)
            let signs = || {
                for (at, part, icon, there) in [(clear_rect(rc, g), Part::Tool(0), &icons::DELETE, !small), (find_rect(rc, g), Part::Tool(1), &icons::SEARCH, true), (show_rect(rc, g), Part::Tool(2), &icons::FILTER, !small && !large)] {
                    // (The field coming out of the search button covers the others.)
                    let free = if part == Part::Tool(1) { out < 0.3 } else { out <= 0.0 || at.right() <= field.right() - field.h - (field.w - field.h) * out };
                    if there && free && g {
                        let kind = if small { win::Sign::Disc } else { win::Sign::Tray(part == Part::Tool(2) && show != Show::All) };
                        self.win_sign(dc, (w.id, part), at, icon, kind, look)?;
                    } else if there && free {
                        self.win_button(dc, at, icon, self.widget_hot(w.id, part), part == Part::Tool(2) && show != Show::All, look)?;
                    }
                }
                Ok(())
            };
            if g && !small && out < 1.0 {
                self.glass_tray(dc, w.id, last, find_rect(rc, g), 1.0 - (out * 3.0).min(1.0), look, signs)?;
            } else {
                signs()?;
            }
            if large {
                self.paint_clip_shows(dc, w, look)?;
            }
        }
        if self.clip_hidden() {
            return self.widget_empty(dc, &icons::EYE_OFF, "wClipPaused", rc, look);
        }
        let snapshot = &self.wid.clip.snapshot;
        if snapshot.rows.is_empty() {
            return self.widget_empty(dc, &icons::COPY, snapshot.message.unwrap_or("wClipEmpty"), rc, look);
        }
        let (room, max) = self.clip_room(w.id, rc);
        let off = self.scrolled(w.id, max);
        self.scrolling(dc, list_view(rc, room), rc.h, off, max, look, || self.paint_clip_rows(dc, w, rc, off, if g { rc.h - list_y(rc) } else { room }, look))?;
        if self.clip_list(w.id).is_empty() {
            // (Coming once the last rows are nearly gone, not over them.)
            let whole = Rect::new(0.0, 0.0, rc.w, rc.h);
            let there = crate::search::motion::shown(self.anim_t(w.id, "rows") * 2.5 - 1.5);
            return self.coming_in(dc, whole, there, 0.0, 0.0, || self.widget_empty(dc, show.icon(), "wClipNone", rc, look));
        }
        if let Some(message) = snapshot.message {
            self.win_lines(dc, self.widget_label(message), EDGE, rc.h - 22.0, rc.w - 2.0 * EDGE, 2, look.fg2)?;
        }
        match self.clip_track(w, rc) {
            Some(t) => self.paint_scroll(dc, &t, self.bar_grown(crate::scrollbar::Bar::Widget(w.id)), look.fg, self.bar_there(w.id, look), 0.0)?,
            None => {}
        }
        self.paint_clip_copied(dc, w, rc, look)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_never_runs_into_the_message_or_the_edge() {
        let mixed: Vec<f32> = (0..20).map(|i| [ROW, ROW + LINE, 84.0][i % 3]).collect();
        for height in [136.0, 164.0, 316.0, 344.0] {
            for (rc, message) in [164.0, 344.0].map(|w| Rect::new(0.0, 0.0, w, height)).into_iter().flat_map(|rc| [(rc, false), (rc, true)]) {
                let room = list_room(rc, message);
                let end = height - if message { 34.0 } else { 1.0 };
                let (last, view) = (furthest(&mixed, room), list_view(rc, room));
                assert!(view.bottom() <= end, "{height} {message}");
                for off in 0..=last as i32 {
                    let v = placed(&mixed, off as f32, rc, room);
                    assert!(!v.is_empty() && v.iter().zip(&v[1..]).all(|(a, b)| a.1.bottom() <= b.1.y));
                    // It begins with a row, no room is left empty while there is more, and what is
                    // pressed is in its room.
                    assert!(v[0].1.y <= view.y + GAP, "{height} {message} {off}");
                    let (i, r) = &v[v.len() - 1];
                    assert!(*i == 19 || r.bottom() + GAP >= view.bottom() - 0.01, "{height} {message} {off}");
                    assert!(v.iter().filter_map(|(_, r)| in_view(*r, view)).all(|r| r.y >= view.y && r.bottom() <= end));
                }
                // Scrolled to its end, the last one is there, whole, with the room under it; a stop before,
                // it is not.
                let whole = |off: f32| placed(&mixed, off, rc, room).last().is_some_and(|(i, r)| *i == 19 && (r.bottom() - list_y(rc) - room).abs() < 0.01);
                let stops = stops(&mixed, room);
                assert!(whole(last) && !whole(stops[stops.len() - 2]));
                // At each stop but the last the first row is whole.
                for off in &stops[..stops.len() - 1] {
                    assert!((placed(&mixed, *off, rc, room)[0].1.y - view.y).abs() < 0.01);
                }
            }
        }
        assert_eq!((furthest(&mixed[..2], 268.0), furthest(&[], 100.0)), (0.0, 0.0));
    }

    #[test]
    fn a_file_shows_its_own_picture_or_icon() {
        let _com = deskboxes_shell::com_mta();
        let dir = std::env::temp_dir().join(format!("dbx-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (png, _) = png_of(&bmp_of(&dib()).unwrap()).unwrap();
        std::fs::write(dir.join("a.png"), png).unwrap();
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        let of = |p: &std::path::Path| Thumb::of(&Content::Files(vec![p.display().to_string()]), None);
        assert!(of(&dir.join("a.png")).unwrap().picture);
        let (text, folder) = (of(&dir.join("a.txt")).unwrap(), of(&dir).unwrap());
        assert!(!text.picture && !folder.picture);
        // Not the same icon for everything.
        assert_ne!(text.img.bgra, folder.img.bgra);
        assert!(of(&dir.join("gone.txt")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn item(id: u64, content: Content, pinned: bool) -> Item {
        Item { id, amount: content.amount(), content, thumb: None, plain: false, pinned, at: 1000 + id, app: None }
    }

    pub(super) fn text(id: u64, t: &str) -> Item {
        item(id, Content::Text(t.into()), false)
    }

    pub(super) fn picture(id: u64, png: &[u8]) -> Item {
        item(id, Content::Picture(Picture::new(png.into(), (3, 2))), false)
    }

    /// A 3 x 2 picture as an app puts it on the clipboard: 24 bits, bottom row first.
    fn dib() -> Vec<u8> {
        let mut d: Vec<u8> = [40u32, 3, 2, 1 | 24 << 16, 0, 0, 0, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes).collect();
        for px in [[1, 2, 3], [4, 5, 6], [7, 8, 9]] { d.extend(px); }
        d.extend([0; 3]);
        for px in [[10, 20, 30], [40, 50, 60], [70, 80, 90]] { d.extend(px); }
        d.extend([0; 3]);
        d
    }

    #[test]
    fn a_picture_comes_back_as_it_was() {
        let _com = deskboxes_shell::com_mta();
        let (png, size) = png_of(&bmp_of(&dib()).unwrap()).unwrap();
        assert_eq!((size, &png[1..4]), ((3, 2), &b"PNG"[..]));
        let bits = bits_of(&png).unwrap();
        assert_eq!(bits.len(), 40 + 3 * 2 * 4);
        // The bottom row first, as it was, opaque.
        assert_eq!(bits[40..52], [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]);
        assert_eq!(bits[52..56], [10, 20, 30, 255]);
        let thumb = super::super::data::decode_inside(&png, THUMB).unwrap();
        assert_eq!((thumb.w, thumb.h), (3, 2));
    }

    #[test]
    fn damaged_pictures_are_refused() {
        let _com = deskboxes_shell::com_mta();
        assert!(bmp_of(&[]).is_none());
        assert!(bmp_of(&dib()[..40]).is_none());
        let mut huge = dib();
        huge[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(bmp_of(&huge).is_none());
        assert!(png_of(b"not a picture").is_err());
    }

    #[test]
    fn files_are_offered_as_explorer_reads_them() {
        let b = drop_of(&["C:\\a.txt".into(), "D:\\ż".into()]);
        assert_eq!(b[..4], 20u32.to_le_bytes());
        assert_eq!(b[16..20], 1u32.to_le_bytes());
        let text: Vec<u16> = b[20..].chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
        assert_eq!(String::from_utf16(&text).unwrap(), "C:\\a.txt\0D:\\ż\0\0");
    }

    #[test]
    fn rows_say_what_they_are_and_are_found() {
        let files = row_of(&item(1, Content::Files(vec!["C:\\Docs\\Report.docx".into(), "C:\\Docs\\b.txt".into(), "D:\\Zdjęcia\\".into()]), false));
        assert_eq!(files.label("Image", "and {n} more"), "Report.docx and 2 more");
        assert!(files.matches("report") && files.matches("zdjęcia b.txt") && !files.matches("docs"));
        let picture = row_of(&item(2, Content::Picture(Picture::new(vec![], (1920, 1080))), false));
        assert_eq!(picture.label("Image", ""), "Image 1920 × 1080");
        assert!(picture.matches("1920") && picture.matches("image"));
        let text = row_of(&item(3, Content::Text("  Hello\nWorld".into()), false));
        assert_eq!(text.label("", ""), "Hello World");
        assert!(text.matches("world hel") && text.matches("") && !text.matches("bye"));
    }

    #[test]
    fn old_items_make_room_but_never_pinned_ones_or_the_newest() {
        for saved in [false, true] {
            let (many, much) = most(saved);
            let mut v: VecDeque<Item> = (0..many as u64 + 2).map(|i| item(i, Content::Text(i.to_string()), i > many as u64)).collect();
            trim(&mut v, saved);
            assert_eq!(v.len(), many);
            assert!(v.iter().any(|i| i.id == many as u64 + 1));
            let big = |id, pinned| item(id, Content::Picture(Picture { size: (1, 1), len: much / 2 + 1, hash: id, png: None }), pinned);
            let mut v: VecDeque<Item> = [big(1, false), text(2, "t"), big(3, true), big(4, false)].into();
            trim(&mut v, saved);
            assert_eq!(v.iter().map(|i| i.id).collect::<Vec<_>>(), [1, 2, 3]);
        }
    }

    #[test]
    fn a_file_name_is_no_apps_name() {
        for (name, said) in [("SnippingTool.exe", "Snipping Tool"), ("Firefox", "Firefox"), ("OBS.EXE", "OBS"), ("paint.net", "paint.net"), ("ż.exe", "ż"), (".exe", ""), ("", ""), ("DeskBox", "DeskBox")] {
            assert_eq!(spoken(name), said);
        }
    }

    #[test]
    fn a_link_is_only_a_link() {
        for t in ["https://a.b/c?d=e#f", " http://x.org\r\n", "WWW.example.com", "http://localhost:8080/x", "github.com/deskboxes/deskboxes/issues/4", "a-b.co.uk/"] {
            assert!(is_link(t), "{t}");
        }
        for t in ["see https://a.b", "https://a.b and more", "https://", "ftp://a.b", "a.b", "", "wwż.x", "notes.txt", "and/or", "1.5/2", "C:/a.b/c", "..//x", "src/a.rs/b", "me@a.com/x", "https://a.b\nhttps://c.d"] {
            assert!(!is_link(t), "{t}");
        }
        let rows = [text(1, "https://a.b"), text(2, "words"), picture(3, &[1]), item(4, Content::Files(vec!["C:\\a".into()]), true)].map(|i| row_of(&i));
        let of = |s: Show| rows.iter().filter(|r| s.has(r)).map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(Show::ALL.map(of), [vec![1, 2, 3, 4], vec![1, 2], vec![3], vec![1], vec![4], vec![4]]);
    }

    #[test]
    fn audit_locked_history_keeps_both_the_pin_and_new_copies() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("dbx-audit-history-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let now = now_s();
        let long = "pinned synthetic text ".repeat(600);
        let mut h = History::open(&dir, Keep::Always);
        h.add(Content::Text(long.clone()), None, now);
        h.items[0].pinned = true;
        h.write(true);
        let payload = dir.join(format!("{:016x}.dat", h.items[0].id));
        assert!(payload.is_file());
        let index = dir.join("history.dat");
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&index).unwrap();
        let mut reopened = History::open(&dir, Keep::Always);
        reopened.add(Content::Text("while busy".into()), None, now);
        reopened.write(true);
        drop(lock);
        reopened.add(Content::Text("after unlock".into()), None, now);
        reopened.write(true);
        let loaded = History::open(&dir, Keep::Always);
        let kept = payload.is_file() && loaded.items.iter().any(|i| i.pinned && i.content == Content::Text(long.clone()));
        let count = loaded.items.len();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((kept, count), (true, 3), "pin, long payload and both new copies must survive");
    }

    #[test]
    fn audit_locked_payload_is_not_swept_and_recovery_without_capture_works() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("dbx-clip-payload-{}",std::process::id()));
        let long = "abc".repeat(2000);
        let mut h = History::open(&dir, Keep::Always);
        h.add(Content::Text(long.clone()), None, now_s());
        h.items[0].pinned = true;
        h.write(true);
        let id = h.items[0].id;
        let path = dir.join(format!("{id:016x}.dat"));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let mut blocked = History::open(&dir, Keep::Always);
        assert!(blocked.retry_load.is_some() && blocked.items.is_empty());
        assert!(!blocked.write(true));
        drop(lock);
        assert!(blocked.write(true));
        assert!(blocked.items[0].pinned && blocked.items[0].content == Content::Text(long));
        assert_eq!(blocked.items[0].id, id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_history_is_kept_as_long_as_chosen() {
        let _com = deskboxes_shell::com_mta();
        let dir = std::env::temp_dir().join(format!("deskboxes-clip-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        const DAY: u64 = 86_400;
        let now = now_s();
        let (png, size) = png_of(&bmp_of(&dib()).unwrap()).unwrap();
        let ids = |h: &History| h.items.iter().map(|i| i.id).collect::<Vec<_>>();

        let mut h = History::open(&dir, Keep::Days(30));
        h.add(Content::Text("old".into()), None, now - 40 * DAY);
        assert!(h.items.is_empty() || h.items[0].at == now - 40 * DAY);
        h.items.clear();
        h.add(Content::Text("a".into()), None, now - 20 * DAY);
        h.add(Content::Picture(Picture::new(png.clone(), size)), None, now);
        h.add(Content::Text("b".into()), None, now);
        // The same again is not a second one: it is the newest.
        h.add(Content::Picture(Picture::new(png.clone(), size)), None, now);
        assert_eq!(h.items.len(), 3);
        let picture = h.items[0].id;
        assert!(matches!(&h.items[0].content, Content::Picture(p) if p.png.is_none()) && h.png(&h.items[0]).as_deref() == Some(&png[..]));
        assert!(h.items[0].thumb.is_some());
        h.write(true);

        // Back after a restart, its small picture made when it is seen; new ones get new numbers.
        let mut h = History::open(&dir, Keep::Days(30));
        assert_eq!((h.items.len(), h.items[0].id), (3, picture));
        assert!(row_of(&h.items[0]).waits && h.thumb(picture) && !h.thumb(picture) && !row_of(&h.items[0]).waits);
        h.add(Content::Text("c".into()), None, now);
        assert!(ids(&h)[1..].iter().all(|i| *i < h.items[0].id));

        // A shorter time: what is older goes, but not what is pinned.
        h.items.iter_mut().for_each(|i| i.at = now - 10 * DAY);
        h.items[1].pinned = true;
        let pinned = h.items[1].id;
        h.set_keep(Keep::Days(7));
        assert_eq!(ids(&h), [pinned]);

        // Nothing on disk from now on, the picture back in memory; and on disk again.
        h.set_keep(Keep::Session);
        assert!(!dir.exists() && matches!(&h.items[0].content, Content::Picture(p) if p.png.as_deref() == Some(&png[..])));
        h.add(Content::Text("d".into()), None, now);
        h.write(true);
        assert!(!dir.exists());
        h.set_keep(Keep::Always);
        h.write(true);
        assert_eq!(History::open(&dir, Keep::Always).items.len(), 2);

        h.clear();
        assert!(!dir.exists());
        assert_eq!(["", "0", "1", "7", "all", "x", "-1", "99999999999999999999"].map(Keep::of), [Keep::Days(30), Keep::Session, Keep::Days(1), Keep::Days(7), Keep::Always, Keep::Days(30), Keep::Days(30), Keep::Days(30)]);
    }

    /// Through a real clipboard: one of a window station of this process's own, so the user's is
    /// not touched. Moves the whole process there, so it runs alone:
    /// `cargo test -p deskboxes -- --ignored copied_things`.
    #[test]
    #[ignore]
    fn copied_things_are_kept_and_given_back() {
        use windows::Win32::System::StationsAndDesktops::*;
        let _com = deskboxes_shell::com_mta();
        unsafe {
            let station = CreateWindowStationW(None, 0, 0x37F, None).unwrap();
            SetProcessWindowStation(station).unwrap();
            let desk = CreateDesktopW(w!("clip"), None, None, DESKTOP_CONTROL_FLAGS(0), 0x1FF, None).unwrap();
            SetThreadDesktop(desk).unwrap();
        }
        let hwnd = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) }.unwrap();
        let formats = Formats::register().unwrap();
        let privacy = Privacy::default();
        let copy = |offers: Vec<(u32, Vec<u8>)>| {
            let _open = Clipboard::open(hwnd).unwrap();
            unsafe { EmptyClipboard() }.unwrap();
            for (f, b) in offers { Global::from_bytes(&b).unwrap().offer(f).unwrap(); }
        };
        let kept = || capture(hwnd, &formats, &privacy, unsafe { GetClipboardSequenceNumber() }, privacy.epoch.load(Ordering::Acquire)).unwrap();
        let text = |t: &str| t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let has = |f: u32| unsafe { IsClipboardFormatAvailable(f) }.is_ok();

        copy(vec![(CF_TEXT, text("zażółć"))]);
        let t = kept().unwrap();
        assert!(t == Content::Text("zażółć".into()));
        // Bits alone, as Print Screen leaves them.
        copy(vec![(CF_BITMAP_BITS, dib())]);
        let p = kept().unwrap();
        assert!(matches!(&p, Content::Picture(Picture { size: (3, 2), .. })));
        let files = vec!["C:\\a.txt".to_string(), "D:\\ż b".to_string()];
        copy(vec![(CF_FILES, drop_of(&files)), (CF_TEXT, text("a.txt"))]);
        let f = kept().unwrap();
        assert!(f == Content::Files(files.clone()));
        // A password manager's.
        copy(vec![(CF_TEXT, text("secret")), (formats.exclude, vec![1])]);
        assert!(kept().is_none());

        restore(hwnd, &formats, &privacy, &p, None).unwrap();
        assert!(has(formats.png) && has(CF_BITMAP_BITS) && !has(CF_TEXT));
        // (Its own is not kept again.)
        assert!(kept().is_none());
        restore(hwnd, &formats, &privacy, &f, None).unwrap();
        {
            let _open = Clipboard::open(hwnd).unwrap();
            assert_eq!(dropped_files().unwrap(), files);
        }
        restore(hwnd, &formats, &privacy, &t, None).unwrap();
        assert!(has(CF_TEXT) && !has(CF_FILES));
        // Nothing is read or written in privacy mode.
        privacy.set(true);
        copy(vec![(CF_TEXT, text("private"))]);
        assert!(kept().is_none());
        assert!(restore(hwnd, &formats, &privacy, &t, None).is_none());

        // The listener itself, twice: what was copied while it ran is there when it starts again.
        let dir = std::env::temp_dir().join(format!("deskboxes-clip-listen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let desk = unsafe { GetThreadDesktop(windows::Win32::System::Threading::GetCurrentThreadId()) }.unwrap().0 as usize;
        let run = |what: &dyn Fn(&mpsc::Sender<Command>)| {
            let ((send, receive), there) = (mpsc::channel(), dir.clone());
            let worker = std::thread::spawn(move || {
                unsafe { SetThreadDesktop(HDESK(desk as *mut _)).unwrap() };
                listen(1, &Privacy::default(), receive, there, Keep::Days(30));
            });
            std::thread::sleep(Duration::from_millis(400));
            what(&send);
            drop(send);
            worker.join().unwrap();
        };
        let rest = || std::thread::sleep(Duration::from_millis(900));
        run(&|_| {
            copy(vec![(CF_TEXT, text("first"))]);
            rest();
            copy(vec![(CF_BITMAP_BITS, dib())]);
            rest();
            // (An app that wants it kept out of any history.)
            copy(vec![(CF_TEXT, text("a password")), (formats.exclude, vec![0; 4])]);
            rest();
        });
        let saved = || History::open(&dir, Keep::Days(30));
        let h = saved();
        assert_eq!(h.items.len(), 2);
        assert!(h.items[1].content == Content::Text("first".into()) && h.items[0].content == p && now_s() - h.items[0].at < 30);
        let first = h.items[1].id;
        run(&|send| {
            send.send(Command::Pin(first)).unwrap();
            copy(vec![(CF_TEXT, text("second"))]);
            rest();
            // The picture from before goes back on the clipboard out of its file.
            send.send(Command::Restore(h.items[0].id)).unwrap();
            assert!((0..100).any(|_| {
                std::thread::sleep(Duration::from_millis(50));
                has(formats.png) && has(CF_BITMAP_BITS)
            }));
        });
        let h = saved();
        assert!(h.items.len() == 3 && h.items[0].content == p && h.items[1].content == Content::Text("second".into()) && h.items[2].pinned);
        run(&|send| send.send(Command::Clear).unwrap());
        assert!(!dir.exists());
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

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/clip.rs"));
