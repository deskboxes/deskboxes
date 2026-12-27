//! The clipboard's history: text, pictures and files copied lately, owned by the listener thread
//! and kept in memory only. The widget and the quick paste window (`quickpaste.rs`) show the same.
//! Pictures are kept as PNG, so a screenshot takes a megabyte or two, not thirty.

use super::{
    data::{post_widget, Got},
    gfx::Face,
    motion::{in_view, list_ends, list_stops},
    Look, Part,
};
use crate::app::App;
use crate::scrollbar::Track;
use deskboxes_core::snapshot::IconImage;
use deskboxes_core::{Pt, Rect, Widget};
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
const CF_FILES: u32 = 15; // CF_HDROP
const CF_BITMAP_BITS: u32 = 8; // CF_DIB
const MAX_BYTES: usize = 256 * 1024;
/// A picture as another app offers it (a 5K screenshot's bits are 59 MB).
const MAX_PICTURE: usize = 128 << 20;
/// All the kept pictures together, as PNG.
const MAX_PICTURES: usize = 48 << 20;
const MAX_FILES: usize = 1000;
const MAX_ENTRIES: usize = 50;
const MAX_PINS: usize = 5;
/// A row's small picture, and an icon.
const THUMB: u32 = 160;
const ICON: u32 = 64;

#[derive(PartialEq)]
enum Content {
    Text(String),
    /// A PNG file, and its size in pixels.
    Picture(Vec<u8>, (u32, u32)),
    Files(Vec<String>),
}

/// What a row shows of itself: the picture copied, a file's thumbnail, or its icon.
pub(crate) struct Thumb {
    img: IconImage,
    picture: bool,
}

impl Thumb {
    fn of(c: &Content) -> Option<Arc<Thumb>> {
        let picture = |img| Thumb { img, picture: true };
        match c {
            Content::Text(_) => None,
            Content::Picture(png, _) => super::data::decode_bytes(png, (THUMB, THUMB)).ok().map(picture),
            Content::Files(f) => {
                use std::os::windows::fs::MetadataExt;
                let path = f.first()?;
                // (Another PC's file can take its time to answer: only its type's icon. One only in
                // the cloud would be downloaded.)
                let far = path.starts_with(r"\\");
                let meta = if far { None } else { std::fs::metadata(path).ok() };
                let here = meta.as_ref().is_some_and(|m| !m.is_dir() && m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) == 0);
                here.then(|| deskboxes_shell::icons::thumbnail(path, THUMB))
                    .flatten()
                    .map(picture)
                    .or_else(|| meta.and_then(|_| deskboxes_shell::icons::item_icon(path, ICON)).map(|img| Thumb { img, picture: false }))
            }
        }
        .map(Arc::new)
    }
}

struct Item {
    id: u64,
    content: Content,
    thumb: Option<Arc<Thumb>>,
    pinned: bool,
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
    pub pinned: bool,
}

impl PartialEq for Row {
    // (What an id stands for never changes.)
    fn eq(&self, o: &Row) -> bool {
        // (Its picture comes a moment later.)
        self.id == o.id && self.pinned == o.pinned && self.thumb.is_some() == o.thumb.is_some()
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
}

enum Command {
    Restore(u64),
    /// Restore it, then Ctrl+V in this window once that is in front.
    Paste(u64, isize),
    Pin(u64),
    Remove(u64),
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
    /// The rows' small pictures on the graphics device.
    thumbs: std::cell::RefCell<HashMap<u64, r::Bitmap>>,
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
    let mut all = vec![text("https://github.com/deskboxes/deskboxes"), Content::Picture(png, size)];
    all.extend(files.iter().map(|f| Content::Files(vec![f.clone()])));
    all.push(Content::Files(files));
    all.extend(["Zażółć gęślą jaźń, a longer text that does not fit on one line of the list at all", "let x = 5;\nlet y = 6;", "One more"].map(text));
    let item = |(i, content): (usize, Content)| Item { id: i as u64, thumb: Thumb::of(&content), content, pinned: i == 0 };
    Some(all.into_iter().enumerate().map(item).map(|i| row_of(&i)).collect())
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
                #[cfg(debug_assertions)]
                if let Some(rows) = samples() {
                    self.snapshot.rows = rows;
                    return (send, privacy);
                }
                std::thread::spawn(move || listen(gen, &shared, receive));
                (send, privacy)
            });
            privacy.set(paused);
        } else if self.worker.take().is_some() {
            self.gen += 1;
            self.snapshot = Snapshot::default();
            self.thumbs.get_mut().clear();
        }
    }

    pub(super) fn got(&mut self, gen: u64, snapshot: Snapshot) -> bool {
        if gen != self.gen || self.snapshot == snapshot { return false; }
        self.snapshot = snapshot;
        let rows = &self.snapshot.rows;
        self.thumbs.get_mut().retain(|id, _| rows.iter().any(|r| r.id == *id));
        true
    }

    pub(super) fn forget_device(&mut self) {
        self.thumbs.get_mut().clear();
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
        Ok((png, size)) if privacy.epoch.load(Ordering::Acquire) == epoch && png.len() <= MAX_PICTURES => Ok(Some(Content::Picture(png, size))),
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

fn restore(hwnd: HWND, formats: &Formats, privacy: &Privacy, content: &Content) -> Option<()> {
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
        Content::Picture(png, _) => {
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
        Content::Picture(_, (w, h)) => (Kind::Picture(*w, *h), String::new(), format!("{w}x{h} image picture obraz zdjęcie")),
        Content::Files(f) => (Kind::Files(f.len() - 1), name(&f[0]), f.iter().take(50).map(|p| name(p)).collect::<Vec<_>>().join(" ")),
    };
    Row { id: item.id, kind, preview, find: find.to_lowercase().into(), thumb: item.thumb.clone(), pinned: item.pinned }
}

/// Room for a new one: the oldest that are not pinned go, by number and by the pictures' size.
fn trim(entries: &mut VecDeque<Item>) {
    let weight = |i: &Item| if let Content::Picture(b, _) = &i.content { b.len() } else { 0 };
    while entries.len() > MAX_ENTRIES {
        let Some(i) = entries.iter().rposition(|i| !i.pinned) else { break };
        entries.remove(i);
    }
    while entries.iter().map(weight).sum::<usize>() > MAX_PICTURES {
        // (Never the one just copied.)
        let Some(i) = entries.iter().rposition(|i| !i.pinned && weight(i) > 0).filter(|i| *i > 0) else { break };
        entries.remove(i);
    }
}

fn publish(gen: u64, entries: &VecDeque<Item>, message: Option<&'static str>) {
    let rows = entries.iter().map(row_of).collect();
    post_widget(Got::Clipboard(gen, Snapshot { rows, message }));
}

fn command(entries: &mut VecDeque<Item>, action: Command, hwnd: HWND, formats: &Formats, privacy: &Privacy) -> Option<&'static str> {
    match action {
        Command::Clear => entries.clear(),
        Command::Remove(id) => entries.retain(|item| item.id != id),
        Command::Restore(id) | Command::Paste(id, _) if privacy.epoch.load(Ordering::Acquire) & 1 == 0 => {
            if let Some(i) = entries.iter().position(|item| item.id == id) {
                if restore(hwnd, formats, privacy, &entries[i].content).is_none() {
                    return Some("wClipCopyFailed");
                }
                let item = entries.remove(i).unwrap();
                entries.push_front(item);
                if let Command::Paste(_, to) = action {
                    paste_into(HWND(to as *mut _));
                }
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
                Ok(Some(content)) => {
                    let item = entries.iter().position(|i| i.content == content).and_then(|i| entries.remove(i)).unwrap_or_else(|| {
                        id += 1;
                        Item { id, content, thumb: None, pinned: false }
                    });
                    entries.push_front(item);
                    trim(&mut entries);
                    publish(gen, &entries, None);
                    // (The row at once, its picture when Windows has it.)
                    if let Some(first) = entries.front_mut().filter(|i| i.thumb.is_none()) {
                        first.thumb = Thumb::of(&first.content);
                        if first.thumb.is_some() {
                            publish(gen, &entries, None);
                        }
                    }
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

const ROW: f32 = 28.0;
/// Between two rows (in a row's height).
const GAP: f32 = 2.0;
/// A row with a picture.
const PICTURE_ROW: f32 = 48.0;
const LIST_Y: f32 = 40.0;

/// The room for rows, between the heading and the message or the bottom.
fn list_room(h: f32, message: bool) -> f32 {
    h - LIST_Y - if message { 38.0 } else { 8.0 }
}

fn row_h(row: &Row) -> f32 {
    if row.is_picture() { PICTURE_ROW } else { ROW }
}

/// The rows, scrolled by `off`, that show in `room` (the first and last maybe in part): which,
/// and where.
fn placed(rows: &[Row], off: f32, rc: Rect, room: f32) -> Vec<(usize, Rect)> {
    let mut y = LIST_Y - off;
    let mut v = vec![];
    for (i, row) in rows.iter().enumerate() {
        let h = row_h(row);
        if y >= LIST_Y + room {
            break;
        }
        if y + h - GAP > LIST_Y {
            v.push((i, Rect::new(12.0, y, rc.w - 24.0, h - GAP)));
        }
        y += h;
    }
    v
}

/// Where it comes to rest. (The gap under the last row is no part of the list.)
fn stops(rows: &[Row], room: f32) -> Vec<f32> {
    list_stops(rows.iter().map(row_h), room + GAP)
}

fn furthest(rows: &[Row], room: f32) -> f32 {
    stops(rows, room).pop().unwrap_or_default()
}

/// Where the rows show.
fn list_view(rc: Rect, room: f32) -> Rect {
    Rect::new(0.0, LIST_Y, rc.w, room)
}

/// The button that opens the history with a search field.
fn find_rect(rc: Rect) -> Rect {
    Rect::new(rc.w - 36.0, 9.0, 26.0, 24.0)
}

/// The button that clears it, beside that one.
fn clear_rect(rc: Rect) -> Rect {
    Rect::new(rc.w - 61.0, 9.0, 25.0, 24.0)
}

impl App {
    pub fn clip_privacy_changed(&self) {
        if let Some((_, privacy)) = &self.wid.clip.worker {
            privacy.set(self.clip_paused());
        }
    }

    /// The room its rows have in a widget `h` tall, and how far they scroll.
    fn clip_room(&self, h: f32) -> (f32, f32) {
        let s = &self.wid.clip.snapshot;
        let room = list_room(h, s.message.is_some());
        (room, furthest(&s.rows, room))
    }

    /// The list's scroll bar in a widget's own `rc` (its edge is the widget's, not the text's).
    fn clip_track(&self, w: &Widget, rc: Rect) -> Option<Track> {
        if self.clip_hidden() {
            return None;
        }
        let (room, max) = self.clip_room(rc.h);
        Track::right(rc.w + super::corner_inset(w) - 2.0, LIST_Y, room, room, max, self.scrolled(w.id, max))
    }

    /// What widget `id` shows of it (one without a background is drawn again only when this changes).
    pub(super) fn clip_sig(&self, id: u32) -> String {
        let s = &self.wid.clip.snapshot;
        let rows: Vec<_> = s.rows.iter().map(|r| (r.id, r.pinned, r.thumb.is_some())).collect();
        format!("{rows:?}{:?}{:.2}", s.message, self.bar_hot(crate::scrollbar::Bar::Widget(id)))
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
        let (room, _) = self.clip_room(super::inner_dims(w).1);
        let stops = stops(&self.wid.clip.snapshot.rows, room);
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
        let s = &self.wid.clip.snapshot;
        let (room, max) = self.clip_room(rc.h);
        let mut parts = Vec::new();
        let rows = placed(&s.rows, self.scrolled(w.id, max), rc, room);
        let view = list_ends(rows.iter().map(|(_, r)| *r), list_view(rc, room)).view;
        for (i, at) in rows {
            let row = &s.rows[i];
            let Some(at) = in_view(at, view) else { continue };
            parts.push((Rect::new(at.right() - 24.0, at.y, 24.0, at.h), Part::Clip(row.id, true)));
            parts.push((Rect::new(at.x, at.y, at.w - 24.0, at.h), Part::Clip(row.id, false)));
        }
        if !parts.is_empty() {
            parts.push((clear_rect(rc), Part::Tool(0)));
            parts.push((find_rect(rc), Part::Tool(1)));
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

    /// A picture's small one (covering a square), for the graphics device.
    pub(crate) fn clip_thumb(&self, row: &Row) -> Option<r::Bitmap> {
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

    /// What an icon without words does: its tooltip.
    pub(crate) fn widget_tip(&self, id: u32, part: Part) -> Option<&'static str> {
        let on = self.wid.bluetooth.now.power == super::bluetooth::Power::On;
        let key = match (self.widget_by_id(id)?.kind.as_str(), part) {
            ("clipboard", Part::Tool(0)) => "wClearClipboard",
            ("clipboard", Part::Tool(1)) => "wClipFind",
            ("bluetooth", Part::Tool(0)) => if on { "wBtPowerOff" } else { "wBtPowerOn" },
            ("bluetooth", Part::Tool(1)) => "wBtAdd",
            ("bluetooth", Part::Device(k)) => self.wid.bluetooth.click_does(k)?,
            ("controls", part) => return self.controls_tip(part).map(|key| self.widget_label(key)),
            _ => return None,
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
        let picture = Thumb { img: IconImage { w: 82, h: 70, bgra: (0..70 * 82).flat_map(|i| [(i / 82 * 3) as u8, 90, (i % 82 * 3) as u8, 255]).collect() }, picture: true };
        self.wid.clip.snapshot.rows = (0..n as u64)
            .map(|id| {
                let shown = id % 3 == 2;
                let content = if shown { Content::Files(vec!["C:\\picture.png".into()]) } else { Content::Text(format!("Copied text number {id}").into()) };
                row_of(&Item { id, content, thumb: shown.then(|| Arc::new(Thumb { img: IconImage { w: picture.img.w, h: picture.img.h, bgra: picture.img.bgra.clone() }, picture: true })), pinned: id == 0 })
            })
            .collect();
    }

    /// Clear it now (it was asked, here or in Settings).
    pub(crate) fn clip_clear(&mut self) {
        self.clip_home();
        self.clip_send(Command::Clear);
    }

    pub(super) fn clip_click(&mut self, part: Part) {
        let action = match part {
            Part::Tool(1) => return self.quick_paste_open(None),
            Part::Tool(0) => return self.clip_clear_ask(),
            Part::Clip(id, false) if !self.clip_hidden() => {
                self.clip_home();
                Command::Restore(id)
            }
            Part::Clip(id, true) if !self.clip_hidden() => Command::Pin(id),
            _ => return,
        };
        if let Some((worker, _)) = &self.wid.clip.worker {
            let _ = worker.send(action);
        }
    }

    fn paint_clip_rows(&self, dc: &Dc, w: &Widget, rc: Rect, off: f32, room: f32, look: &Look) -> r::R<()> {
        let (snapshot, small) = (&self.wid.clip.snapshot, rc.w < 200.0);
        for (i, at) in placed(&snapshot.rows, off, rc, room) {
            self.paint_clip_row(dc, w, &snapshot.rows[i], at, small, look)?;
        }
        Ok(())
    }

    fn paint_clip_row(&self, dc: &Dc, w: &Widget, row: &Row, at: Rect, small: bool, look: &Look) -> r::R<()> {
        let mid = at.y + at.h / 2.0;
        let over = self.widget_hot(w.id, Part::Clip(row.id, false));
        if over > 0.0 || row.pinned {
            let base = if row.pinned { super::gfx::alpha(look.accent, 0.1) } else { super::gfx::alpha(look.line, 0.0) };
            r::fill_round(dc, super::rf(at), 6.0, super::gfx::mix(base, look.line, over))?;
        }
        let ink = if row.pinned { look.accent } else { look.fg2 };
        // A picture shows itself (the small widget has no room for its name too), a file its
        // icon; a text is what it says.
        let pad = if row.is_picture() {
            let w = if small { at.w - 34.0 } else { 64.0 };
            self.clip_mark(dc, row, Rect::new(at.x + 4.0, at.y + 4.0, w, at.h - 8.0), ink)?;
            if small { at.w } else { 78.0 }
        } else if row.kind == Kind::Text {
            8.0
        } else {
            self.clip_mark(dc, row, Rect::new(at.x + 4.0, mid - 10.0, 20.0, 20.0), ink)?;
            31.0
        };
        if pad < at.w {
            self.text(dc, &self.clip_label(row), Face::Text, 12.5, 400, at.x + pad, mid + 4.5, 0.0, at.w - pad - 28.0, look.fg)?;
        }
        let ink = super::gfx::mix(if row.pinned { look.accent } else { look.fg3 }, look.fg, self.widget_hot(w.id, Part::Clip(row.id, true)));
        self.glyph(dc, "\u{E718}", 13.0, at.right() - 12.0, mid, ink)?;
        Ok(())
    }

    pub(super) fn paint_clip(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let heading = if rc.w < 200.0 { "wClipboardShort" } else { "wClipboard" };
        let find = !self.clip_hidden() && !self.wid.clip.snapshot.rows.is_empty();
        self.widget_heading(dc, heading, "\u{E77F}", rc.w - if find { 63.0 } else { 12.0 }, look)?;
        if find {
            for (at, part, glyph) in [(clear_rect(rc), Part::Tool(0), "\u{E74D}"), (find_rect(rc), Part::Tool(1), "\u{E721}")] {
                let hot = self.widget_hot(w.id, part);
                r::fill_round(dc, super::rf(at), 5.0, super::gfx::alpha(look.fg, 0.1 * hot))?;
                self.glyph(dc, glyph, 13.0, at.x + at.w / 2.0, at.y + at.h / 2.0, super::gfx::mix(look.fg2, look.fg, hot))?;
            }
        }
        if self.clip_hidden() {
            return self.widget_empty(dc, "\u{ED1A}", "wClipPaused", rc, look);
        }
        let snapshot = &self.wid.clip.snapshot;
        if snapshot.rows.is_empty() {
            return self.widget_empty(dc, "\u{E8C8}", snapshot.message.unwrap_or("wClipEmpty"), rc, look);
        }
        let (room, max) = self.clip_room(rc.h);
        let off = self.scrolled(w.id, max);
        let ends = list_ends(placed(&snapshot.rows, off, rc, room).into_iter().map(|(_, r)| r), list_view(rc, room));
        super::gfx::faded_by(dc, ends.view, ends.top, ends.bottom, || self.paint_clip_rows(dc, w, rc, off, room, look))?;
        if let Some(message) = snapshot.message {
            self.widget_copy_lines(dc, message, Rect::new(12.0, rc.h - 34.0, rc.w - 24.0, 28.0), look)?;
        }
        match self.clip_track(w, rc) {
            Some(t) => crate::scrollbar::paint_thumb(dc, &t, self.bar_hot(crate::scrollbar::Bar::Widget(w.id)), look.fg, 1.0, 0.0),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture_row(id: u64) -> Row {
        let thumb = Thumb { img: IconImage { w: 1, h: 1, bgra: vec![0; 4] }, picture: true };
        row_of(&Item { id, content: Content::Files(vec!["C:\\a.png".into()]), thumb: Some(Arc::new(thumb)), pinned: false })
    }

    #[test]
    fn history_never_runs_into_the_message_or_the_edge() {
        let text = |id| row_of(&item(id, Content::Text("t".into()), false));
        let mixed: Vec<Row> = (0..20).map(|i| if i % 3 == 0 { picture_row(i) } else { text(i) }).collect();
        for height in [136.0, 164.0, 316.0, 344.0] {
            let rc = Rect::new(0.0, 0.0, 164.0, height);
            for message in [false, true] {
                let room = list_room(height, message);
                let end = height - if message { 34.0 } else { 8.0 };
                let (last, view) = (furthest(&mixed, room), list_view(rc, room));
                assert!(view.bottom() <= end, "{height} {message}");
                for off in 0..=last as i32 {
                    let v = placed(&mixed, off as f32, rc, room);
                    assert!(!v.is_empty() && v.iter().zip(&v[1..]).all(|(a, b)| a.1.bottom() <= b.1.y));
                    // It begins with a row, no room is left empty while there is more, and what is
                    // pressed is in its room.
                    assert!(v[0].1.y <= view.y + 2.0, "{height} {message} {off}");
                    assert!(v[v.len() - 1].1.bottom() + GAP >= view.bottom() - 0.01, "{height} {message} {off}");
                    assert!(v.iter().filter_map(|(_, r)| in_view(*r, view)).all(|r| r.y >= view.y && r.bottom() <= end));
                }
                // Scrolled to its end, the last one is there, whole, at the bottom; a stop before,
                // it is not.
                let whole = |off: f32| placed(&mixed, off, rc, room).last().is_some_and(|(i, r)| *i == 19 && (r.bottom() - view.bottom()).abs() < 0.01);
                let stops = stops(&mixed, room);
                assert!(whole(last) && !whole(stops[stops.len() - 2]));
                // At each stop but the last the first row is whole.
                for off in &stops[..stops.len() - 1] {
                    assert_eq!(placed(&mixed, *off, rc, room)[0].1.y, view.y);
                }
            }
        }
        assert_eq!(furthest(&mixed[..2], list_room(344.0, false)), 0.0);
        assert_eq!(furthest(&[], 100.0), 0.0);
    }

    #[test]
    fn a_file_shows_its_own_picture_or_icon() {
        let _com = deskboxes_shell::com_mta();
        let dir = std::env::temp_dir().join(format!("dbx-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (png, _) = png_of(&bmp_of(&dib()).unwrap()).unwrap();
        std::fs::write(dir.join("a.png"), png).unwrap();
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        let of = |p: &std::path::Path| Thumb::of(&Content::Files(vec![p.display().to_string()]));
        assert!(of(&dir.join("a.png")).unwrap().picture);
        let (text, folder) = (of(&dir.join("a.txt")).unwrap(), of(&dir).unwrap());
        assert!(!text.picture && !folder.picture);
        // Not the same icon for everything.
        assert_ne!(text.img.bgra, folder.img.bgra);
        assert!(of(&dir.join("gone.txt")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn item(id: u64, content: Content, pinned: bool) -> Item {
        Item { id, content, thumb: None, pinned }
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
        let thumb = super::super::data::decode_bytes(&png, (THUMB, THUMB)).unwrap();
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
        let picture = row_of(&item(2, Content::Picture(vec![], (1920, 1080)), false));
        assert_eq!(picture.label("Image", ""), "Image 1920 × 1080");
        assert!(picture.matches("1920") && picture.matches("image"));
        let text = row_of(&item(3, Content::Text("  Hello\nWorld".into()), false));
        assert_eq!(text.label("", ""), "Hello World");
        assert!(text.matches("world hel") && text.matches("") && !text.matches("bye"));
    }

    #[test]
    fn old_items_make_room_but_never_pinned_ones_or_the_newest() {
        let mut v: VecDeque<Item> = (0..MAX_ENTRIES as u64 + 2).map(|i| item(i, Content::Text(i.to_string()), i > MAX_ENTRIES as u64)).collect();
        trim(&mut v);
        assert_eq!(v.len(), MAX_ENTRIES);
        assert!(v.iter().any(|i| i.id == MAX_ENTRIES as u64 + 1));
        let big = |id, pinned| item(id, Content::Picture(vec![0; MAX_PICTURES / 2 + 1], (1, 1)), pinned);
        let mut v: VecDeque<Item> = [big(1, false), item(2, Content::Text("t".into()), false), big(3, true), big(4, false)].into();
        trim(&mut v);
        assert_eq!(v.iter().map(|i| i.id).collect::<Vec<_>>(), [1, 2, 3]);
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
        assert!(matches!(&p, Content::Picture(_, (3, 2))));
        let files = vec!["C:\\a.txt".to_string(), "D:\\ż b".to_string()];
        copy(vec![(CF_FILES, drop_of(&files)), (CF_TEXT, text("a.txt"))]);
        let f = kept().unwrap();
        assert!(f == Content::Files(files.clone()));
        // A password manager's.
        copy(vec![(CF_TEXT, text("secret")), (formats.exclude, vec![1])]);
        assert!(kept().is_none());

        restore(hwnd, &formats, &privacy, &p).unwrap();
        assert!(has(formats.png) && has(CF_BITMAP_BITS) && !has(CF_TEXT));
        // (Its own is not kept again.)
        assert!(kept().is_none());
        restore(hwnd, &formats, &privacy, &f).unwrap();
        {
            let _open = Clipboard::open(hwnd).unwrap();
            assert_eq!(dropped_files().unwrap(), files);
        }
        restore(hwnd, &formats, &privacy, &t).unwrap();
        assert!(has(CF_TEXT) && !has(CF_FILES));
        // Nothing is read or written in privacy mode.
        privacy.set(true);
        copy(vec![(CF_TEXT, text("private"))]);
        assert!(kept().is_none());
        assert!(restore(hwnd, &formats, &privacy, &t).is_none());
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
