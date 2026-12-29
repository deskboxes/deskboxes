//! The shell worker (docs/ARCHITECTURE.md §2): one OLE STA thread that does every shell call the
//! UI thread must not block on: enumeration, display names, icons, file operations, paste,
//! clipboard, drops onto items. Results go back to the UI thread as events.

use crate::events::{post, Ev};
use deskboxes_core::snapshot::IconImage;
use deskboxes_core::layout::{FileId, FileMove, FileOp};
use deskboxes_core::Item;
use deskboxes_shell::items::{self, DirSpec, Entry};
use deskboxes_shell::{children, fileops, icons, view};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, SendError, Sender};
use std::time::Instant;
use windows::Win32::Foundation::{HANDLE, WAIT_FAILED};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT};

pub enum Req {
    Scan,
    /// Something changed in these folders (`dir_key`): they are listed again, the others'
    /// entries are taken from the last listing (a full scan at the start, after the icon size or
    /// Explorer's filters changed, and for anything else).
    ScanDirs(Vec<String>),
    Rename { path: String, new_name: String },
    Delete { paths: Vec<String>, recycle: bool },
    Paste { folder: Option<String>, link: bool, pt: (i32, i32) },
    Clipboard { paths: Vec<String>, cut: bool },
    DropOnItem { target: String, paths: Vec<String>, copy: bool },
    /// A right-drag's "Copy here" / "Create shortcuts here": onto an item (`item`: a folder, an
    /// archive, a program), else into `folder` (None: the desktop).
    DropWith { item: Option<String>, folder: Option<String>, paths: Vec<String>, link: bool },
    /// View > icon size: Explorer's desktop view gets it, then every icon is extracted again.
    IconSize { dip: u32, px: u32, explorer: bool },
    /// Every icon made again from Windows, at the same size (its icon cache was made again).
    RebuildIcons,
    /// File types changed (`icons::watch_types`): the icons of files of a type that has another
    /// one now are made again.
    TypesChanged,
    /// Explorer's tooltip text for an item.
    InfoTip { key: deskboxes_core::ItemKey, path: String },
    /// The folders folder boxes show now: listed with the desktop from the next scan on.
    Folders(Vec<String>),
    /// Undo (`undo`) or redo a file operation.
    UndoFiles { op: FileOp, undo: bool },
    /// Icons for boxes that show them at `px`: (desktop icon id, parsing name, attributes).
    IconsAt { px: u32, items: Vec<(u32, String, u32)> },
    /// Only these resized icons still have a bitmap on the UI thread.
    KeepSizedIcons(std::collections::HashSet<u32>),
    /// Thumbnails and folder previews made after a scan was published (`spawn_pictures`), for
    /// the items of picture job `n`: (parsing name, the picture; None: none could be made).
    Pictures { n: u64, made: Vec<(String, Option<IconImage>)> },
    /// These items are in view: their pictures, if still to be made, are made next.
    PicturesFirst(Vec<String>),
}

/// Pictures still to be made for a scan (`spawn_pictures`): (parsing name, a thumbnail).
type PictureQueue = std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<(String, bool)>>>;

/// A folder as `Req::ScanDirs` names it.
pub fn dir_key(p: &str) -> String {
    p.trim_end_matches('\\').to_lowercase()
}

fn file_name(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn id_of(p: &str) -> Option<FileId> {
    items::file_id(p)
}

/// Is the file at `at` still `m`'s file? (Its identity not known: taken to be.) A file saved
/// under that name since is somebody else's: undo and redo leave it alone.
fn still(m: &FileMove, at: &str) -> bool {
    let ok = m.id.is_none() || id_of(at) == m.id;
    if !ok {
        log::warn!("{at} is another file now: left alone");
    }
    ok
}

/// Each file that went (`Done`), as moved from `from` to `to`, with its identity where it is now.
fn moves(d: &[fileops::Done]) -> Vec<FileMove> {
    d.iter().filter(|d| !d.to.is_empty()).map(|d| FileMove::new(d.from.clone(), d.to.clone(), id_of(&d.to))).collect()
}

/// Undo or redo `op`; what really happened then (None: nothing went through).
fn undo_files(op: &FileOp, undo: bool, owner: isize, no_ui: bool) -> Option<FileOp> {
    let r = match (op, undo) {
        (FileOp::Moved(v), true) => {
            // Back from where it went to where it was.
            let go: Vec<(String, String)> = v.iter().filter(|m| still(m, &m.to)).map(|m| (m.to.clone(), m.from.clone())).collect();
            (!go.is_empty())
                .then(|| fileops::move_back(&go, owner, no_ui).ok())
                .flatten()
                .map(|d| FileOp::Moved(d.iter().filter(|d| !d.to.is_empty()).map(|d| FileMove::new(d.to.clone(), d.from.clone(), id_of(&d.to))).collect()))
        }
        (FileOp::Moved(v), false) => {
            let go: Vec<(String, String)> = v.iter().filter(|m| still(m, &m.from)).map(|m| (m.from.clone(), m.to.clone())).collect();
            (!go.is_empty()).then(|| fileops::move_back(&go, owner, no_ui).ok()).flatten().map(|d| FileOp::Moved(moves(&d)))
        }
        (FileOp::Copied(v), true) => {
            // Only the copies that are still the ones made.
            let copies: Vec<&FileMove> = v.iter().filter(|m| !m.to.is_empty() && still(m, &m.to)).collect();
            let paths: Vec<String> = copies.iter().map(|m| m.to.clone()).collect();
            (!paths.is_empty()).then(|| fileops::delete_logged(&paths, true, owner, no_ui).ok()).flatten().map(|d| {
                // (What went, looked up by path as Windows compares them: not a search per copy.)
                let gone: std::collections::HashSet<String> = d.iter().map(|d| d.from.to_ascii_lowercase()).collect();
                FileOp::Copied(copies.iter().filter(|m| gone.contains(&m.to.to_ascii_lowercase())).map(|m| FileMove::new(m.from.clone(), m.to.clone(), None)).collect())
            })
        }
        (FileOp::Copied(v), false) => {
            // Copied again: each copy where it was (the folder it was copied into). The copies
            // into one folder go in one operation, in their order; a file copied twice into one
            // folder goes in another (as it went the first time: two copies, two names).
            let mut groups: Vec<(String, Vec<String>)> = vec![];
            for m in v {
                let Some(dir) = std::path::Path::new(&m.to).parent() else { continue };
                // (One gone since would stop its whole operation: left out, as it failed alone.)
                if !std::path::Path::new(&m.from).exists() {
                    log::warn!("redo copy: {} is gone", m.from);
                    continue;
                }
                let dir = dir.to_string_lossy().into_owned();
                match groups.iter_mut().find(|(d, from)| d.eq_ignore_ascii_case(&dir) && !from.iter().any(|f| f.eq_ignore_ascii_case(&m.from))) {
                    Some((_, from)) => from.push(m.from.clone()),
                    None => groups.push((dir, vec![m.from.clone()])),
                }
            }
            let mut out = vec![];
            for (dir, from) in groups {
                // (What did go is kept: Windows tells each copy it made, and its name.)
                if let Ok(d) = fileops::transfer_logged(&from, &dir, true, owner, no_ui) {
                    out.extend(moves(&d));
                }
            }
            Some(FileOp::Copied(out))
        }
        (FileOp::Recycled(v), true) => Some(FileOp::Recycled(fileops::restore(v))),
        (FileOp::Recycled(v), false) => {
            let go: Vec<(String, Option<FileId>)> = v.iter().filter(|m| still(m, &m.from)).map(|m| (m.from.clone(), m.id)).collect();
            recycle(&go, owner, no_ui)
        }
        (FileOp::Renamed(m), true) => still(m, &m.to)
            .then(|| fileops::rename_logged(&m.to, &file_name(&m.from), owner, no_ui).ok())
            .flatten()
            .and_then(|d| d.into_iter().find(|d| !d.to.is_empty()))
            .map(|d| FileOp::Renamed(FileMove::new(d.to.clone(), m.to.clone(), id_of(&d.to)))),
        (FileOp::Renamed(m), false) => still(m, &m.from)
            .then(|| fileops::rename_logged(&m.from, &file_name(&m.to), owner, no_ui).ok())
            .flatten()
            .and_then(|d| d.into_iter().find(|d| !d.to.is_empty()))
            .map(|d| FileOp::Renamed(FileMove::new(m.from.clone(), d.to.clone(), id_of(&d.to)))),
    };
    let r = r.filter(|o| !o.is_empty());
    log::info!("{} {op:?}: {}", if undo { "undo" } else { "redo" }, if r.is_some() { "done" } else { "failed" });
    r
}

/// Paste `files` into `dir`: how many went, and that as a step to undo. Cut ones that are there
/// already stay as they are.
fn paste_files(files: &[String], cut: bool, dir: &str, owner: isize, no_ui: bool) -> Option<(usize, FileOp)> {
    let r = if cut {
        let from: Vec<String> = files.iter().filter(|f| !fileops::is_in(f, dir)).cloned().collect();
        if from.is_empty() {
            return None;
        }
        fileops::transfer_logged(&from, dir, false, owner, no_ui)
    } else {
        fileops::copy_here_logged(files, dir, owner, no_ui)
    };
    let v = moves(&r.map_err(|e| log::warn!("paste: {e}")).ok()?);
    (!v.is_empty()).then(|| (v.len(), if cut { FileOp::Moved(v) } else { FileOp::Copied(v) }))
}

/// After an undo or redo that did nothing: whether it never will (none of its files is there any
/// more). One that only failed (a file in use, a prompt cancelled) can be tried again.
fn step_gone(op: &FileOp, undo: bool) -> bool {
    let there = |m: &FileMove, at: &str| std::path::Path::new(at).symlink_metadata().is_ok() && (m.id.is_none() || id_of(at) == m.id);
    match (op, undo) {
        (FileOp::Moved(v) | FileOp::Copied(v), true) => !v.iter().any(|m| there(m, &m.to)),
        // (No bin file known: it was looked for just now.)
        (FileOp::Recycled(v), true) => !v.iter().any(|m| !m.to.is_empty() && there(m, &m.to)),
        (FileOp::Copied(v), false) => !v.iter().any(|m| std::path::Path::new(&m.from).exists()),
        (FileOp::Moved(v) | FileOp::Recycled(v), false) => !v.iter().any(|m| there(m, &m.from)),
        (FileOp::Renamed(m), _) => !there(m, if undo { &m.to } else { &m.from }),
    }
}

/// Into the Recycle Bin (`(path, its identity)`): what went, with its bin file and identity.
fn recycle(files: &[(String, Option<FileId>)], owner: isize, no_ui: bool) -> Option<FileOp> {
    if files.is_empty() {
        return None;
    }
    let paths: Vec<String> = files.iter().map(|(p, _)| p.clone()).collect();
    let d = fileops::delete_logged(&paths, true, owner, no_ui).ok()?;
    // Each file's identity by its path as Windows compares them (one look-up per record).
    let mut ids: HashMap<String, Option<FileId>> = HashMap::with_capacity(files.len());
    for (p, i) in files {
        ids.entry(p.to_ascii_lowercase()).or_insert(*i);
    }
    let v: Vec<FileMove> = d
        .iter()
        .map(|d| {
            let before = ids.get(&d.from.to_ascii_lowercase()).copied().flatten();
            let id = if d.to.is_empty() { before } else { id_of(&d.to).or(before) };
            FileMove::new(d.from.clone(), d.to.clone(), id)
        })
        .collect();
    Some(FileOp::Recycled(v))
}

pub struct Config {
    pub dirs: Vec<DirSpec>,
    pub virtual_items: bool,
    pub icon_px: u32,
    pub owner: isize,
    pub import_positions: bool,
    /// FOF_NO_UI for file operations (fixture tests only).
    pub no_ui: bool,
    /// Items from the snapshot: unchanged entries reuse them (and their icon ids) without any
    /// shell call, so a warm start reconciles at file-system speed.
    pub seed: Vec<Item>,
    /// First icon id the worker may assign (above the snapshot's ids).
    pub first_icon_id: u32,
    /// Where the types' looks are kept (`Types`).
    pub types: std::path::PathBuf,
}

/// What each file type's icon was made from (`icons::type_look`), kept with the snapshot: a file
/// that did not change keeps its icon, so an app installed since is only noticed by this.
struct Types {
    file: std::path::PathBuf,
    looks: std::collections::BTreeMap<String, String>,
}

impl Types {
    fn read(file: std::path::PathBuf) -> Types {
        let looks = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Types { file, looks }
    }

    /// The type of an entry whose icon is its type's (not a folder's or its own).
    fn of(e: &Entry) -> Option<String> {
        if e.attrs & 0x10 != 0 || per_instance_icon(&e.path) {
            return None;
        }
        std::path::Path::new(&e.path).extension().and_then(|x| x.to_str()).map(|x| format!(".{}", x.to_lowercase()))
    }

    /// Those of `exts` that look otherwise now, whose icons are to be made again. One never noted
    /// is taken for such too (its icons may be from before), but for pictures: all would be read.
    fn outdated(&mut self, exts: impl IntoIterator<Item = String>, look: impl Fn(&str) -> String) -> std::collections::HashSet<String> {
        let mut old = std::collections::HashSet::new();
        let mut noted = false;
        for ext in exts {
            let now = look(&ext);
            match self.looks.get(&ext) {
                Some(was) if *was == now => continue,
                None if now.ends_with(icons::PICTURED) => {}
                _ => {
                    old.insert(ext.clone());
                }
            }
            self.looks.insert(ext, now);
            noted = true;
        }
        if noted {
            self.save();
        }
        old
    }

    /// Icons of these types were just made: noted, if they are not yet. Whether one was noted with
    /// another look (then the older files' icons are old).
    fn made(&mut self, exts: impl IntoIterator<Item = String>, look: impl Fn(&str) -> String) -> bool {
        let (mut noted, mut other) = (false, false);
        for ext in exts {
            let now = look(&ext);
            match self.looks.get(&ext) {
                Some(was) => other |= *was != now,
                None => {
                    self.looks.insert(ext, now);
                    noted = true;
                }
            }
        }
        if noted {
            self.save();
        }
        other
    }

    fn save(&self) {
        let r = serde_json::to_vec(&self.looks).map_err(std::io::Error::other).and_then(|b| deskboxes_core::persist::write_atomic(&self.file, &b));
        if let Err(e) = r {
            log::warn!("file types' looks: {e}");
        }
    }
}

/// Sending side: the channel plus an auto-reset event that wakes the worker (no polling: the
/// worker sleeps in MsgWaitForMultipleObjectsEx until a request or a COM/window message arrives).
pub struct WorkerTx {
    tx: Sender<Req>,
    ev: isize,
}

impl WorkerTx {
    pub fn send(&self, r: Req) -> Result<(), SendError<Req>> {
        self.tx.send(r)?;
        unsafe {
            let _ = SetEvent(HANDLE(self.ev as _));
        }
        Ok(())
    }
}

/// A worker that does nothing it is told (for the settings check).
#[cfg(all(debug_assertions, feature = "settings-check"))]
pub fn nowhere() -> WorkerTx {
    WorkerTx { tx: channel().0, ev: 0 }
}

pub fn start(cfg: Config) -> WorkerTx {
    let (tx, rx) = channel();
    let ev = unsafe { CreateEventW(None, false, false, None).expect("worker event") };
    let evi = ev.0 as isize;
    let own = WorkerTx { tx: tx.clone(), ev: evi };
    std::thread::Builder::new().name("shell-worker".into()).spawn(move || run(cfg, rx, evi, own)).expect("spawn shell worker");
    WorkerTx { tx, ev: evi }
}

/// Box-filter downscale of premultiplied BGRA to `px`×`px` (overlays come from the 256 px list).
fn scale(img: &IconImage, px: u32) -> IconImage {
    resample(img, px, px)
}

/// Fit an image into `px` × `px`, keeping its aspect ratio (thumbnails); never enlarges.
fn fit(img: IconImage, px: u32) -> IconImage {
    if img.w <= px && img.h <= px {
        return img;
    }
    let k = (px as f32 / img.w as f32).min(px as f32 / img.h as f32);
    resample(&img, ((img.w as f32 * k).round() as u32).max(1), ((img.h as f32 * k).round() as u32).max(1))
}

/// Box-filter resample to `ow` × `oh` (premultiplied BGRA).
fn resample(img: &IconImage, ow: u32, oh: u32) -> IconImage {
    if img.w == ow && img.h == oh {
        return img.clone();
    }
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    for y in 0..oh {
        let (y0, y1) = (y * img.h / oh, ((y + 1) * img.h / oh).max(y * img.h / oh + 1));
        for x in 0..ow {
            let (x0, x1) = (x * img.w / ow, ((x + 1) * img.w / ow).max(x * img.w / ow + 1));
            let mut acc = [0u32; 4];
            let mut n = 0;
            for sy in y0..y1.min(img.h) {
                for sx in x0..x1.min(img.w) {
                    let i = ((sy * img.w + sx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += img.bgra[i + c] as u32;
                    }
                    n += 1;
                }
            }
            let o = ((y * ow + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (acc[c] / n.max(1)) as u8;
            }
        }
    }
    IconImage { w: ow, h: oh, bgra: out }
}

/// Draw an overlay (the shortcut arrow) the way Explorer does: the overlay of the image list
/// two-thirds the icon's size, in the icon's bottom-left corner (a 32 px arrow on a 48 px icon;
/// measured against Explorer's desktop on 26300, where scaling it to the full icon came out
/// half again too big).
fn composite(base: &mut IconImage, over: &IconImage) {
    let t = overlay_px(base.w).min(base.w).min(base.h);
    let ov = scale(over, t);
    let y0 = base.h - t;
    for y in 0..t {
        for x in 0..t {
            let o = ((y * t + x) * 4) as usize;
            let i = (((y0 + y) * base.w + x) * 4) as usize;
            let ia = 255 - ov.bgra[o + 3] as u32;
            for c in 0..4 {
                base.bgra[i + c] = (ov.bgra[o + c] as u32 + (base.bgra[i + c] as u32 * ia + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// The overlay's size for an icon of `px`.
fn overlay_px(px: u32) -> u32 {
    ((px * 2 + 1) / 3).max(8)
}

fn pump() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let mut m = MSG::default();
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

struct IconCache {
    px: u32,
    thumb_exts: HashMap<String, bool>,
    by_sys: HashMap<(i32, u32), u32>,
    overlays: HashMap<u32, Option<IconImage>>,
    shield: Option<Option<IconImage>>,
    next: u32,
    /// Thumbnails and folder previews made ahead, in parallel (`prefetch_images`); `None` is a
    /// failed one (the item then gets its plain icon without trying again).
    prefetch: HashMap<String, Option<IconImage>>,
    /// Icons of items whose icon is their own (shortcuts, programs) made ahead, in parallel
    /// (`prefetch_item_icons`), with whether they get Windows' shield; `plain` takes them (a
    /// failed one is tried again there).
    item_prefetch: HashMap<String, (Option<IconImage>, bool)>,
}

/// Windows' UAC shield on a program's icon: in the bottom-right corner, about 0.44 of the icon
/// (21 px on a 48 px icon; measured on Explorer's desktop, 26300).
fn add_shield(img: &mut IconImage, shield: &IconImage) {
    // The stock icon has empty margins: measure the shield itself (21 × 22 px on a 48 px icon,
    // 2 px in from the right edge, on the bottom edge).
    let shield = trim(shield);
    let sw = ((img.w as f32) * 0.44).round().max(1.0) as u32;
    let s_h = ((sw as f32) * shield.h as f32 / shield.w.max(1) as f32).round().max(1.0) as u32;
    let sh = resample(&shield, sw, s_h);
    let x0 = img.w.saturating_sub(sw + (img.w as f32 * 0.04).round() as u32);
    let y0 = img.h.saturating_sub(s_h);
    for y in 0..s_h.min(img.h - y0) {
        for x in 0..sw.min(img.w - x0) {
            let o = (((y * sw) + x) * 4) as usize;
            let b = ((((y0 + y) * img.w) + x0 + x) * 4) as usize;
            let ia = 255 - sh.bgra[o + 3] as u32;
            for c in 0..4 {
                img.bgra[b + c] = (sh.bgra[o + c] as u32 + (img.bgra[b + c] as u32 * ia + 127) / 255).min(255) as u8;
            }
        }
    }
}

impl IconCache {
    /// Whether an item shows a picture of its own instead of its type's icon: `Some(false)` a
    /// folder's preview of what is inside (as on Explorer's desktop), `Some(true)` a thumbnail
    /// (files whose type has a thumbnail handler: pictures, videos, documents that carry one).
    /// Never for cloud placeholders: reading one would download it.
    fn image_kind(&mut self, parsing: &str, attrs: u32) -> Option<bool> {
        const DIR: u32 = 0x10;
        const NOT_LOCAL: u32 = 0x1000 | 0x40000 | 0x400000; // OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS
        if attrs & NOT_LOCAL != 0 {
            return None;
        }
        if attrs & DIR != 0 {
            return std::path::Path::new(parsing).is_dir().then_some(false);
        }
        let ext = std::path::Path::new(parsing).extension().and_then(|e| e.to_str()).map(|e| format!(".{}", e.to_ascii_lowercase()))?;
        if per_instance_icon(parsing) {
            return None;
        }
        let has = *self.thumb_exts.entry(ext.clone()).or_insert_with(|| icons::has_thumbnail_handler(&ext));
        has.then_some(true)
    }

    /// Makes the thumbnails and folder previews of many new items at once on a few STA threads
    /// (one at a time on the worker took most of a cold start: ~3.8 s of 4.7 s for 1010 items,
    /// 315 of them pictures). `get_with` takes them from `prefetch`.
    fn prefetch_images(&mut self, items: &[(&str, u32)]) {
        let jobs = self.image_jobs(items);
        let made = make_images(&jobs, self.px);
        self.prefetch.extend(made);
    }

    /// The own icons (shortcuts, programs, .ico: `per_instance_icon`) of these items, made at once
    /// on a few STA threads for `plain`, and whether each gets Windows' shield: one at a time on
    /// the worker they took ~590 of a cold scan's 1,220 ms (153 shortcuts of 1,000 items).
    fn prefetch_item_icons(&mut self, paths: &[&str]) {
        if paths.len() < 8 {
            return;
        }
        let px = self.px;
        let t = Instant::now();
        let made = on_sta_threads(paths, |p| (p.to_string(), (icons::item_icon(p, px).map(|i| fit(i, px)), shield_candidate(p) && icons::needs_shield(p))));
        log::info!("made {} own icon(s) ahead in {:.1} ms", made.len(), t.elapsed().as_secs_f64() * 1000.0);
        self.item_prefetch.extend(made);
    }

    /// The items of these that show a picture of their own (see `image_kind`).
    fn image_jobs<'a>(&mut self, items: &[(&'a str, u32)]) -> Vec<(&'a str, bool)> {
        items.iter().filter_map(|&(p, a)| self.image_kind(p, a).map(|t| (p, t))).collect()
    }

    /// Icon id for an item; new images are appended to `fresh`.
    fn get(&mut self, parsing: &str, fresh: &mut Vec<(u32, IconImage)>) -> u32 {
        let sys = icons::sys_index(parsing);
        self.get_with(parsing, 0x10, sys, fresh)
    }

    /// Same, with the system icon index already known (resolved off this thread).
    fn get_with(&mut self, parsing: &str, attrs: u32, sys: (i32, u32), fresh: &mut Vec<(u32, IconImage)>) -> u32 {
        let px = self.px;
        if let Some(thumb) = self.image_kind(parsing, attrs) {
            let img = match self.prefetch.remove(parsing) {
                Some(v) => v,
                None if thumb => icons::thumbnail(parsing, px),
                None => icons::folder_image(parsing, px),
            };
            if let Some(img) = img {
                return self.picture(img, sys.1, fresh);
            }
        }
        self.plain(parsing, sys, fresh)
    }

    /// A thumbnail or folder preview as an icon (fitted, with its overlay): its new id.
    fn picture(&mut self, img: IconImage, ov: u32, fresh: &mut Vec<(u32, IconImage)>) -> u32 {
        let px = self.px;
        let mut img = fit(img, px);
        if ov != 0 && img.w == img.h {
            if let Some(o) = self.overlays.entry(ov).or_insert_with(|| icons::overlay_icon(ov, overlay_px(px))).clone() {
                composite(&mut img, &o);
            }
        }
        let id = self.next;
        self.next += 1;
        fresh.push((id, img));
        id
    }

    /// The item's own icon or its type's (no picture of its own).
    fn plain(&mut self, parsing: &str, (ix, ov): (i32, u32), fresh: &mut Vec<(u32, IconImage)>) -> u32 {
        let px = self.px;
        // Index -1 (no system icon), or a type whose icon is per file (shortcuts, programs, .ico):
        // extract per item, never shared. Off the STA, SHGetFileInfo gives every .url the same
        // index, so sharing by index showed one game's icon on all Steam shortcuts (2026-11-19).
        let shared = ix >= 0 && !per_instance_icon(parsing);
        if shared {
            if let Some(id) = self.by_sys.get(&(ix, ov)) {
                return *id;
            }
        }
        let (ahead, shield_ahead) = match self.item_prefetch.remove(parsing) {
            Some((img, shield)) => (img, Some(shield)),
            None => (None, None),
        };
        let img = ahead.or_else(|| icons::item_icon(parsing, px)).unwrap_or_else(|| {
            log::warn!("no icon for {parsing}; drawing an empty icon");
            IconImage {
                w: self.px,
                h: self.px,
                bgra: vec![0; (self.px * self.px * 4) as usize],
            }
        });
        let mut img = fit(img, px);
        if ov != 0 {
            let o = self.overlays.entry(ov).or_insert_with(|| icons::overlay_icon(ov, overlay_px(px))).clone();
            match o {
                Some(o) => composite(&mut img, &o),
                None => log::warn!("overlay {ov} unavailable for {parsing}"),
            }
        }
        // Programs (and shortcuts to them) that run as administrator get Windows' shield.
        if !shared && shield_candidate(parsing) && shield_ahead.unwrap_or_else(|| icons::needs_shield(parsing)) {
            let px = self.px;
            if let Some(s) = self.shield.get_or_insert_with(|| icons::shield_image(px)).clone() {
                add_shield(&mut img, &s);
            }
        }
        let id = self.next;
        self.next += 1;
        if shared {
            self.by_sys.insert((ix, ov), id);
        }
        fresh.push((id, img));
        id
    }
}

/// Thumbnails (`true`) and folder previews (`false`) for these paths, made on a few STA threads.
/// Fewer than 8 are left to `get_with`, one at a time.
fn make_images(jobs: &[(&str, bool)], px: u32) -> Vec<(String, Option<IconImage>)> {
    if jobs.len() < 8 {
        return Vec::new();
    }
    let t = Instant::now();
    let made = on_sta_threads(jobs, |&(p, thumb)| (p.to_string(), if thumb { icons::thumbnail(p, px) } else { icons::folder_image(p, px) }.map(|i| fit(i, px))));
    log::info!("made {} picture(s) on {} threads in {:.1} ms", made.len(), sta_threads(jobs.len()), t.elapsed().as_secs_f64() * 1000.0);
    made
}

/// How many threads `on_sta_threads` uses for `n` jobs.
fn sta_threads(n: usize) -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8).min(n / 4).max(1)
}

/// `f` for each job on a few STA threads (shell image calls), the jobs taken in turn; results in
/// no particular order.
fn on_sta_threads<J: Sync, R: Send>(jobs: &[J], f: impl Fn(&J) -> R + Sync) -> Vec<R> {
    let at = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..sta_threads(jobs.len()))
            .map(|_| {
                let (at, f) = (&at, &f);
                s.spawn(move || {
                    use windows::Win32::System::Com::*;
                    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                    let mut v = Vec::new();
                    while let Some(j) = jobs.get(at.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        v.push(f(j));
                    }
                    if init.is_ok() {
                        unsafe { CoUninitialize() };
                    }
                    v
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

/// Thumbnails and folder previews for a scan already published, made on a few STA threads of
/// their own: handed back to the worker (`Req::Pictures`) a batch at a time, so the first ones
/// show while the rest are made and the worker stays free for file operations meanwhile.
fn spawn_pictures(jobs: Vec<(String, bool)>, px: u32, n: u64, to: WorkerTx) -> PictureQueue {
    let count = jobs.len();
    let queue: PictureQueue = std::sync::Arc::new(std::sync::Mutex::new(jobs.into_iter().collect()));
    let q = queue.clone();
    let r = std::thread::Builder::new().name("pictures".into()).spawn(move || {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 6).min(count.div_ceil(4)).max(1);
        let t = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..threads {
                let (q, to) = (&q, WorkerTx { tx: to.tx.clone(), ev: to.ev });
                s.spawn(move || {
                    use windows::Win32::System::Com::*;
                    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                    let mut v = Vec::new();
                    let mut since = Instant::now();
                    loop {
                        // (Taken from the front: items in view are moved there, `PicturesFirst`.)
                        let job = q.lock().unwrap_or_else(|p| p.into_inner()).pop_front();
                        let Some((p, thumb)) = job else { break };
                        let img = if thumb { icons::thumbnail(&p, px) } else { icons::folder_image(&p, px) }.map(|i| fit(i, px));
                        v.push((p, img));
                        if v.len() >= 32 || since.elapsed().as_millis() >= 200 {
                            let _ = to.send(Req::Pictures { n, made: std::mem::take(&mut v) });
                            since = Instant::now();
                        }
                    }
                    if !v.is_empty() {
                        let _ = to.send(Req::Pictures { n, made: v });
                    }
                    if init.is_ok() {
                        unsafe { CoUninitialize() };
                    }
                });
            }
        });
        log::info!("made {count} picture(s) after the scan on {threads} threads in {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    });
    if let Err(e) = r {
        log::warn!("pictures: no thread: {e}");
    }
    queue
}

/// The image cropped to its non-transparent pixels.
fn trim(img: &IconImage) -> IconImage {
    let (mut x0, mut y0, mut x1, mut y1) = (img.w, img.h, 0, 0);
    for y in 0..img.h {
        for x in 0..img.w {
            if img.bgra[((y * img.w + x) * 4 + 3) as usize] > 8 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return img.clone();
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y1 {
        let i = ((y * img.w + x0) * 4) as usize;
        out.extend_from_slice(&img.bgra[i..i + (w * 4) as usize]);
    }
    IconImage { w, h, bgra: out }
}

/// Types that can carry the shield: programs and shortcuts.
fn shield_candidate(parsing: &str) -> bool {
    let ext = std::path::Path::new(parsing).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "lnk" | "exe" | "msc" | "bat" | "cmd")
}

/// File types whose icon comes from the file itself (Explorer's per-instance icons).
fn per_instance_icon(parsing: &str) -> bool {
    let ext = std::path::Path::new(parsing).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "lnk" | "url" | "website" | "exe" | "ico" | "cur" | "ani" | "appref-ms" | "msc" | "scr" | "cpl" | "pif")
}

/// The items and system icon indexes of entries, on this thread: each folder is opened once and
/// asked about its files (`children`); what it does not know is asked for by its whole path.
fn resolve(entries: &[&Entry]) -> Vec<(Item, (i32, u32))> {
    let mut links = items::LinkReader::new();
    let mut folders = children::Folders::default();
    entries
        .iter()
        .map(|e| {
            let (shown, sys) = folders.ask(&e.path, !per_instance_icon(&e.path)).map_or((None, None), |(shown, sys)| (Some(shown), Some(sys)));
            (items::item_from_entry_with(e, links.as_mut(), shown), sys.unwrap_or_else(|| icons::sys_index(&e.path)))
        })
        .collect()
}

/// Shell lookups for new entries on up to 8 MTA threads (a folder's own answers, the file ids and
/// `SHGetFileInfo` are free-threaded; icon IMAGES are extracted afterwards on the worker's STA).
/// Order is preserved.
fn resolve_parallel(entries: &[&Entry]) -> Vec<(Item, (i32, u32))> {
    if entries.len() < 32 {
        return resolve(entries);
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
    let chunk = entries.len().div_ceil(threads);
    std::thread::scope(|s| {
        let handles: Vec<_> = entries
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    use windows::Win32::System::Com::*;
                    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                    let v = resolve(part);
                    if init.is_ok() {
                        unsafe { CoUninitialize() };
                    }
                    v
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("resolve thread")).collect()
    })
}

fn run(cfg: Config, rx: Receiver<Req>, ev: isize, own: WorkerTx) {
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
    let mut cache: HashMap<String, (Entry, Item)> = HashMap::new();
    let mut folders: Vec<String> = vec![];
    for it in &cfg.seed {
        if it.kind == deskboxes_core::ItemKind::Virtual {
            continue;
        }
        let name = std::path::Path::new(&it.parsing_name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let e = Entry {
            path: it.parsing_name.clone(),
            name,
            attrs: it.attrs,
            size: it.size,
            modified: it.modified,
            source: it.source,
        };
        cache.insert(it.parsing_name.clone(), (e, it.clone()));
    }
    // Each folder's entries as last listed (`dir_key`; the snapshot's to begin with), the
    // folders among them that could not be listed since, and the filters they were listed with.
    let mut listed: HashMap<String, Vec<Entry>> = HashMap::new();
    for (e, _) in cache.values() {
        listed.entry(dir_key(crate::folderbox::parent_of(&e.path))).or_default().push(e.clone());
    }
    let mut unlisted: std::collections::HashSet<String> = Default::default();
    let mut types = Types::read(cfg.types.clone());
    let mut ic = IconCache {
        px: cfg.icon_px,
        thumb_exts: HashMap::new(),
        by_sys: HashMap::new(),
        overlays: HashMap::new(),
        shield: None,
        next: cfg.first_icon_id,
        prefetch: HashMap::new(),
        item_prefetch: HashMap::new(),
    };
    let mut sized: HashMap<u32, IconCache> = HashMap::new();
    // Items waiting for their picture (`spawn_pictures`): parsing name -> (the job it is in,
    // its overlay). A newer job for the same item replaces it; results of an older one are
    // dropped.
    let mut waiting: HashMap<String, (u64, u32)> = HashMap::new();
    let mut picture_job: u64 = 0;
    // The queues of pictures still being made (emptied ones are let go).
    let mut picture_queues: Vec<PictureQueue> = Vec::new();
    let mut listed_with: Option<(bool, bool)> = None;
    // The virtual items (Recycle Bin, This PC…) as last posted.
    let mut last_virtual: Option<Vec<Item>> = None;
    let mut first = true;
    // Explorer's own icon positions are still to be handed over (with the first whole listing).
    let mut importing = cfg.import_positions;
    // Whether the last inventory posted was whole, and when desktop folders that could not be
    // listed are tried again (after how many tries).
    let mut last_complete = true;
    let mut away_at: Option<Instant> = None;
    let mut away_tries = 0u32;
    let mut batch: Vec<Req> = Vec::new();
    // Folders whose picture Windows handed back flattened (`icons::take_flat`): how often each
    // was asked for again, and when the next rescan asks.
    let mut flat_tries: HashMap<String, usize> = HashMap::new();
    let mut retry_at: Option<Instant> = None;
    loop {
        // An STA must pump: shell drop targets and the copy engine call back into this
        // apartment (the data object lives here) from their own threads.
        pump();
        loop {
            match rx.try_recv() {
                Ok(r) => batch.push(r),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
            }
        }
        if batch.is_empty() {
            if retry_at.is_some_and(|t| Instant::now() >= t) {
                retry_at = None;
                log::info!("asking again for {} folder picture(s)", flat_tries.len());
                post(Ev::Rescan);
            }
            if away_at.is_some_and(|t| Instant::now() >= t) {
                away_at = None;
                batch.push(Req::ScanDirs(vec![]));
                continue;
            }
            let wait = [retry_at, away_at].into_iter().flatten().min().map_or(INFINITE, |t| t.saturating_duration_since(crate::beat::now()).as_millis().min(u32::MAX as u128 - 1) as u32);
            let h = [HANDLE(ev as _)];
            if unsafe { MsgWaitForMultipleObjectsEx(Some(&h), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE) } == WAIT_FAILED {
                log::error!("worker wait failed");
                return;
            }
            continue;
        }
        // Coalesce: a scan followed later in the batch by another scan is redundant (done once,
        // where the last one is: of everything if any asked for that, else of the folders all
        // of them name).
        let reqs = std::mem::take(&mut batch);
        let last_scan = reqs.iter().rposition(|r| matches!(r, Req::Scan | Req::ScanDirs(_)));
        let full_scan = reqs.iter().any(|r| matches!(r, Req::Scan));
        let dirty: std::collections::HashSet<String> = reqs.iter().filter_map(|r| if let Req::ScanDirs(v) = r { Some(v.iter().map(|d| dir_key(d))) } else { None }).flatten().collect();
        for (i, req) in reqs.into_iter().enumerate() {
            if matches!(req, Req::Scan | Req::ScanDirs(_)) && Some(i) != last_scan {
                continue;
            }
            match req {
                Req::Scan | Req::ScanDirs(_) => {
                    let t0 = Instant::now();
                    let f = items::filters();
                    let mut dirs = cfg.dirs.clone();
                    dirs.extend(folders.iter().map(|p| items::DirSpec {
                        path: p.into(),
                        source: deskboxes_core::Source::Folder,
                    }));
                    // Only the folders that changed are listed again; the others' entries are the
                    // ones last listed (unchanged entries then reuse their items, as always).
                    let scoped = !full_scan && !first && listed_with == Some((f.show_hidden, f.show_super_hidden));
                    let mut entries = Vec::new();
                    let mut next_listed = HashMap::with_capacity(dirs.len());
                    let mut listed_now = 0usize;
                    // Whether every desktop folder's icons are known (listed now or before).
                    let mut complete = true;
                    let mut away = false;
                    for d in &dirs {
                        let key = dir_key(&d.path.display().to_string());
                        let before = listed.remove(&key);
                        let current = scoped && !dirty.contains(&key) && !unlisted.contains(&key);
                        let es = match before {
                            Some(es) if current => es,
                            before => {
                                listed_now += 1;
                                let (es, failed) = items::scan(std::slice::from_ref(d), f);
                                if failed.is_empty() {
                                    unlisted.remove(&key);
                                    es
                                } else {
                                    // One that could not be listed keeps what was known of it (its
                                    // icons are not taken for deleted and lose their boxes) and is
                                    // listed again next time.
                                    unlisted.insert(key.clone());
                                    // (The one that can be on a drive not there yet; not the public
                                    // one, which some PCs do not have or do not let us read.)
                                    let desktop = matches!(d.source, deskboxes_core::Source::User | deskboxes_core::Source::Fixture);
                                    away |= desktop;
                                    let Some(es) = before else {
                                        complete &= !desktop;
                                        log::warn!("{}: could not be listed, and nothing is known from before", d.path.display());
                                        continue;
                                    };
                                    log::warn!("{}: keeping the {} item(s) known from before", d.path.display(), es.len());
                                    es
                                }
                            }
                        };
                        entries.extend(es.iter().cloned());
                        next_listed.insert(key, es);
                    }
                    listed = next_listed;
                    listed_with = Some((f.show_hidden, f.show_super_hidden));
                    // A desktop folder away (a drive not there yet) is looked for again: after 2 s,
                    // 4 s, ... a minute.
                    if away {
                        away_at = Some(Instant::now() + std::time::Duration::from_secs((2u64 << away_tries.min(5)).min(60)));
                        away_tries += 1;
                    } else {
                        (away_at, away_tries) = (None, 0);
                    }
                    let t_scan = t0.elapsed().as_secs_f64() * 1000.0;
                    let mut fresh = Vec::new();
                    let mut out = Vec::with_capacity(entries.len() + 5);
                    let mut next_cache = HashMap::with_capacity(entries.len());
                    // Unchanged entries reuse their item; the rest are resolved through the shell
                    // (display name, file id, system icon index) on parallel MTA threads, then get
                    // their icon images here, serially, deduplicated by system icon index.
                    let mut slots: Vec<Option<Item>> = Vec::with_capacity(entries.len());
                    let mut todo: Vec<usize> = Vec::new();
                    for e in &entries {
                        match cache.remove(&e.path) {
                            Some((old, it)) if old == *e => slots.push(Some(it)),
                            _ => {
                                todo.push(slots.len());
                                slots.push(None);
                            }
                        }
                    }
                    let resolved = todo.len();
                    let made: std::collections::HashSet<String> = todo.iter().filter_map(|&i| Types::of(&entries[i])).collect();
                    let todo_entries: Vec<&Entry> = todo.iter().map(|&i| &entries[i]).collect();
                    let t_res = Instant::now();
                    // Many pictures to make (a cold start, a folder of photos): the items are
                    // published with their type's icon first and the pictures follow, made on
                    // threads of their own (`Req::Pictures`); a slow thumbnail handler holds up
                    // neither the inventory nor a file operation. A few are made here, as before.
                    let jobs = ic.image_jobs(&todo_entries.iter().map(|e| (e.path.as_str(), e.attrs)).collect::<Vec<_>>());
                    let later = jobs.len() >= 8;
                    let res = resolve_parallel(&todo_entries);
                    let res_ms = t_res.elapsed().as_secs_f64() * 1000.0;
                    if later {
                        picture_job += 1;
                    }
                    let pictured: std::collections::HashSet<&str> = if later { jobs.iter().map(|(p, _)| *p).collect() } else { Default::default() };
                    // Items with an icon of their own (not a picture): made ahead together.
                    let own_icons: Vec<&str> = todo
                        .iter()
                        .zip(&res)
                        .map(|(&i, (_, sys))| (entries[i].path.as_str(), entries[i].attrs, sys.0))
                        .filter(|&(p, a, ix)| !pictured.contains(p) && (ix < 0 || per_instance_icon(p)) && ic.image_kind(p, a).is_none())
                        .map(|(p, ..)| p)
                        .collect();
                    ic.prefetch_item_icons(&own_icons);
                    for (&i, (mut it, sys)) in todo.iter().zip(res) {
                        let path = &entries[i].path;
                        it.icon = if pictured.contains(path.as_str()) {
                            waiting.insert(path.clone(), (picture_job, sys.1));
                            ic.plain(path, sys, &mut fresh)
                        } else {
                            // (A picture still being made for how it was before is not its own now.)
                            waiting.remove(path);
                            ic.get_with(path, entries[i].attrs, sys, &mut fresh)
                        };
                        slots[i] = Some(it);
                    }
                    // (Every one is taken by `plain`; none is kept past this scan.)
                    ic.item_prefetch.clear();
                    if later {
                        let owned: Vec<(String, bool)> = jobs.iter().map(|(p, t)| (p.to_string(), *t)).collect();
                        picture_queues.retain(|q| !q.lock().map(|q| q.is_empty()).unwrap_or(true));
                        picture_queues.push(spawn_pictures(owned, ic.px, picture_job, WorkerTx { tx: own.tx.clone(), ev: own.ev }));
                        post(Ev::PicturesPending(true));
                    }
                    for (e, item) in entries.into_iter().zip(slots) {
                        let item = item.expect("every entry resolved");
                        out.push(item.clone());
                        next_cache.insert(e.path.clone(), (e, item));
                    }
                    if resolved > 0 {
                        log::info!("resolved {resolved} entr(ies) through the shell in {res_ms:.1} ms (parallel)");
                    }
                    // Entries gone since the last scan (the ones still listed were taken out).
                    let removed = cache.len();
                    cache = next_cache;
                    // Hard links: two names of one file share its identity. Each name is an icon
                    // of its own: the second and later get their name added to the key.
                    let mut seen: std::collections::HashSet<deskboxes_core::ItemKey> = std::collections::HashSet::with_capacity(out.len());
                    for it in out.iter_mut() {
                        if !seen.insert(it.key.clone()) {
                            it.key = deskboxes_core::ItemKey(format!("{}|{}", it.key.0, it.parsing_name.to_lowercase()).into());
                            seen.insert(it.key.clone());
                        }
                    }
                    let mut virt = Vec::new();
                    if cfg.virtual_items {
                        for mut v in items::virtual_items() {
                            v.icon = ic.get(&v.parsing_name, &mut fresh);
                            virt.push(v.clone());
                            out.push(v);
                        }
                    }
                    // Nothing new, nothing gone, nothing changed (the Recycle Bin's icon included):
                    // the UI is not handed the same inventory again (a watcher's echo of a write
                    // that changed nothing listed, an attribute flicker).
                    let same = !first && resolved == 0 && removed == 0 && fresh.is_empty() && complete == last_complete && last_virtual.as_ref() == Some(&virt);
                    last_virtual = Some(virt);
                    last_complete = complete;
                    if same {
                        log::info!("PHASE scan items={} unchanged listed={listed_now}/{} total_ms={:.1}", out.len(), dirs.len(), t0.elapsed().as_secs_f64() * 1000.0);
                        continue;
                    }
                    let native = view::native_view(importing && complete);
                    importing &= !complete;
                    let ms = t0.elapsed().as_secs_f64() * 1000.0;
                    log::info!("PHASE scan items={} resolved={resolved} new_icons={} listed={listed_now}/{} fast_path_ms={t_scan:.1} total_ms={ms:.1}", out.len(), fresh.len(), dirs.len());
                    let keep: Vec<u32> = ic.by_sys.values().chain(sized.values().flat_map(|c| c.by_sys.values())).copied().collect();
                    post(Ev::Scanned {
                        items: out,
                        icons: fresh,
                        native,
                        ms,
                        first,
                        complete,
                        resolved,
                        keep,
                    });
                    // The snapshot's icons may be older than an app installed since. (After the
                    // inventory is out: it does not wait for this.)
                    if (first && !cfg.seed.is_empty()) | types.made(made, icons::type_look) {
                        batch.push(Req::TypesChanged);
                    }
                    first = false;
                }
                Req::Pictures { n, made } => {
                    // Each item still waiting for this job's picture, still listed: its icon now.
                    let mut fresh = Vec::new();
                    let mut changed: Vec<(String, u32)> = Vec::new();
                    for (path, img) in made {
                        if waiting.get(&path).is_none_or(|w| w.0 != n) {
                            continue;
                        }
                        let Some((_, ov)) = waiting.remove(&path) else { continue };
                        let Some(img) = img else { continue };
                        let Some((_, item)) = cache.get_mut(&path) else { continue };
                        let id = ic.picture(img, ov, &mut fresh);
                        item.icon = id;
                        changed.push((path, id));
                    }
                    if !changed.is_empty() {
                        post(Ev::Pictures { items: changed, icons: fresh });
                    }
                    if waiting.is_empty() {
                        picture_queues.clear();
                        post(Ev::PicturesPending(false));
                    }
                }
                Req::PicturesFirst(paths) => {
                    // In the order given, before the rest (the ones not waiting are not there).
                    let want: std::collections::HashSet<&str> = paths.iter().map(|p| p.as_str()).collect();
                    for q in &picture_queues {
                        let mut q = q.lock().unwrap_or_else(|p| p.into_inner());
                        let (first, rest): (Vec<_>, Vec<_>) = q.drain(..).partition(|(p, _)| want.contains(p.as_str()));
                        q.extend(first);
                        q.extend(rest);
                    }
                }
                Req::Folders(v) => folders = v,
                Req::Rename { path, new_name } if fileops::name_taken(&path, &new_name).is_some() => {
                    // Asked first, as Explorer does (Windows' own message says only that a
                    // parameter is wrong).
                    let taken = fileops::name_taken(&path, &new_name).unwrap_or(new_name.clone());
                    let free = fileops::free_name(&path, &new_name);
                    log::info!("rename {path} -> {new_name}: the name is taken; {free} offered");
                    post(Ev::NameTaken { path, taken, free });
                }
                Req::Rename { path, new_name } => {
                    let r = fileops::rename_logged(&path, &new_name, cfg.owner, cfg.no_ui);
                    log::info!("rename {path} -> {new_name}: {r:?}");
                    if let Some(d) = r.ok().and_then(|d| d.into_iter().find(|d| !d.to.is_empty())) {
                        let id = id_of(&d.to);
                        post(Ev::FileDone { op: FileOp::Renamed(FileMove::new(d.from, d.to, id)) });
                    }
                    post(Ev::Rescan);
                }
                Req::Delete { paths, recycle: true } => {
                    // Into the Recycle Bin: undoable. Each file's identity first, so an undo
                    // brings back this very file.
                    let files: Vec<(String, Option<FileId>)> = paths.iter().map(|p| (p.clone(), id_of(p))).collect();
                    let r = recycle(&files, cfg.owner, cfg.no_ui);
                    log::info!("delete {} item(s) to the Recycle Bin: {r:?}", paths.len());
                    if let Some(op) = r.filter(|o| !o.is_empty()) {
                        post(Ev::FileDone { op });
                    }
                    post(Ev::Rescan);
                }
                Req::Delete { paths, recycle: false } => {
                    // Deleted for good: not undoable.
                    let r = fileops::delete_logged(&paths, false, cfg.owner, cfg.no_ui);
                    log::info!("delete {} item(s) for good: {r:?}", paths.len());
                    post(Ev::Rescan);
                }
                Req::UndoFiles { op, undo } => {
                    // Always answered (None: nothing went through), so the history moves on or
                    // offers the same step again.
                    let done = undo_files(&op, undo, cfg.owner, cfg.no_ui);
                    let gone = done.is_none() && step_gone(&op, undo);
                    post(Ev::FileStepDone { op: done, undo, gone });
                    post(Ev::Rescan);
                }
                Req::Paste { folder, link, pt } => {
                    let (files, cut) = view::clipboard_files();
                    post(Ev::DropFiles(files.clone()));
                    let dir = folder.clone().or_else(|| cfg.dirs.first().map(|d| d.path.display().to_string()));
                    // Files: done here, so that it can be undone. (Windows' own paste left no trace:
                    // Undo took back whatever came before it.) Anything else, as Explorer does.
                    match dir.filter(|_| !link && !files.is_empty()) {
                        Some(dir) => {
                            let op = paste_files(&files, cut, &dir, cfg.owner, cfg.no_ui);
                            log::info!("paste {} file(s) cut={cut}: {} went", files.len(), op.as_ref().map_or(0, |o| o.0));
                            if let Some((n, op)) = op {
                                if cut && n == files.len() {
                                    view::clear_clipboard();
                                }
                                post(Ev::FileDone { op });
                            }
                        }
                        None => {
                            let r = view::paste(folder.as_deref(), cfg.owner, link, pt);
                            log::info!("paste link={link}: {r:?}");
                        }
                    }
                    post(Ev::Rescan);
                }
                Req::Clipboard { paths, cut } => {
                    let r = view::set_clipboard(&paths, cut);
                    log::info!("clipboard {} item(s) cut={cut}: {r:?}", paths.len());
                }
                req @ (Req::IconSize { .. } | Req::RebuildIcons) => {
                    let px = match req {
                        Req::IconSize { dip, px, explorer } => {
                            if explorer {
                                let r = view::set_desktop_icon_size(dip);
                                log::info!("desktop icon size {dip}: {r:?}");
                            } else {
                                log::info!("icon size {dip} (not the real desktop: Explorer's left as it is)");
                            }
                            px
                        }
                        _ => {
                            log::info!("icons: every one made again");
                            ic.px
                        }
                    };
                    ic = IconCache {
                        px,
                        thumb_exts: HashMap::new(),
                        by_sys: HashMap::new(),
                        overlays: HashMap::new(),
                        shield: None,
                        next: ic.next,
                        prefetch: HashMap::new(),
                        item_prefetch: HashMap::new(),
                    };
                    cache.clear();
                    sized.clear();
                    waiting.clear();
                    for q in picture_queues.drain(..) {
                        if let Ok(mut q) = q.lock() {
                            q.clear();
                        }
                    }
                    post(Ev::PicturesPending(false));
                    // The next scan replaces every icon (as a first scan does).
                    first = true;
                    batch.push(Req::Scan);
                }
                Req::TypesChanged => {
                    let t0 = Instant::now();
                    let exts: std::collections::HashSet<String> = cache.values().filter_map(|(e, _)| Types::of(e)).collect();
                    let n = exts.len();
                    let old = types.outdated(exts, icons::type_look);
                    log::info!("file types: {n} looked at in {:.1} ms, another icon for {old:?}", t0.elapsed().as_secs_f64() * 1000.0);
                    if !old.is_empty() {
                        for c in sized.values_mut().chain([&mut ic]) {
                            c.thumb_exts.retain(|x, _| !old.contains(x));
                        }
                        // Listed again as if they were new.
                        cache.retain(|_, (e, _)| Types::of(e).is_none_or(|x| !old.contains(&x)));
                        batch.push(Req::Scan);
                    }
                }
                Req::KeepSizedIcons(resident) => {
                    sized.retain(|_, cache| {
                        cache.by_sys.retain(|_, id| resident.contains(id));
                        !cache.by_sys.is_empty()
                    });
                }
                Req::IconsAt { px, items } => {
                    // One cache per size; icon ids come from the one counter.
                    let c = sized.entry(px).or_insert_with(|| IconCache {
                        px,
                        thumb_exts: HashMap::new(),
                        by_sys: HashMap::new(),
                        overlays: HashMap::new(),
                        shield: None,
                        next: ic.next,
                        prefetch: HashMap::new(),
                        item_prefetch: HashMap::new(),
                    });
                    c.next = c.next.max(ic.next);
                    let mut fresh = Vec::new();
                    let mut map = Vec::with_capacity(items.len());
                    c.prefetch_images(&items.iter().map(|(_, p, a)| (p.as_str(), *a)).collect::<Vec<_>>());
                    let mut folders = children::Folders::default();
                    let syss: Vec<(i32, u32)> = items.iter().map(|(_, p, _)| folders.icon(p, !per_instance_icon(p))).collect();
                    let own_icons: Vec<&str> = items
                        .iter()
                        .zip(&syss)
                        .filter(|((_, p, a), s)| (s.0 < 0 || per_instance_icon(p)) && c.image_kind(p, *a).is_none())
                        .map(|((_, p, _), _)| p.as_str())
                        .collect();
                    c.prefetch_item_icons(&own_icons);
                    for ((base, parsing, attrs), sys) in items.into_iter().zip(syss) {
                        map.push((base, c.get_with(&parsing, attrs, sys, &mut fresh)));
                    }
                    c.prefetch.clear();
                    c.item_prefetch.clear();
                    ic.next = c.next;
                    post(Ev::IconsAt { px, map, icons: fresh });
                }
                Req::InfoTip { key, path } => {
                    let text = icons::info_tip(&path).unwrap_or_default();
                    post(Ev::InfoTip { key, text });
                }
                Req::DropOnItem { target, paths, copy } => {
                    // A file-system folder: Windows' copy engine directly (verified to move; the folder's
                    // drop target returned S_OK without moving when driven from this worker).
                    // Programs, archives and other drop targets: the item's own drop target.
                    let r = if std::path::Path::new(&target).is_dir() {
                        let r = fileops::transfer_logged(&paths, &target, copy, cfg.owner, cfg.no_ui);
                        if let Ok(d) = &r {
                            let v = moves(d);
                            if !v.is_empty() {
                                post(Ev::FileDone { op: if copy { FileOp::Copied(v) } else { FileOp::Moved(v) } });
                            }
                        }
                        r.map(|_| ())
                    } else {
                        view::drop_on_item(&target, &paths, copy)
                    };
                    log::info!("drop {} item(s) on {target}: {r:?}", paths.len());
                    post(Ev::Rescan);
                }
                Req::DropWith { item, folder, paths, link } => {
                    if let Some(t) = item.as_deref().filter(|t| !std::path::Path::new(t).is_dir()) {
                        // An archive or a program: its own drop target, offered that effect alone.
                        let r = view::drop_with_effect(t, cfg.owner, &paths, link);
                        log::info!("drop {} item(s) link={link} on {t}: {r:?}", paths.len());
                    } else if let Some(dir) = item.or(folder).or_else(|| cfg.dirs.first().map(|d| d.path.display().to_string())) {
                        // A folder (an icon, a folder box's, the desktop): done here, as for
                        // DropOnItem: a folder's drop target driven from this worker returned
                        // S_OK and made nothing (2026-11-26).
                        if link {
                            let made = fileops::make_links(&paths, &dir);
                            log::info!("{} shortcut(s) made in {dir}", made.len());
                        } else {
                            let r = fileops::copy_here_logged(&paths, &dir, cfg.owner, cfg.no_ui);
                            if let Ok(d) = &r {
                                let v = moves(d);
                                if !v.is_empty() {
                                    post(Ev::FileDone { op: FileOp::Copied(v) });
                                }
                            }
                            log::info!("copy {} item(s) into {dir}: {:?}", paths.len(), r.map(|_| ()));
                        }
                    }
                    post(Ev::Rescan);
                }
            }
        }
        // Folder pictures Windows handed back flattened: their plain folder icon stands in, and a
        // later scan asks again (forgotten here, so it is made anew), after 10 s, 30 s, 2 and
        // 10 minutes; Windows is usually still building the folder's thumbnail.
        const RETRY_S: [u64; 4] = [10, 30, 120, 600];
        for p in icons::take_flat() {
            let n = flat_tries.entry(p.clone()).or_insert(0);
            if let Some(&s) = RETRY_S.get(*n) {
                *n += 1;
                cache.remove(&p);
                let at = Instant::now() + std::time::Duration::from_secs(s);
                retry_at = Some(retry_at.map_or(at, |t| t.min(at)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_types_that_look_otherwise_are_made_again() {
        let file = std::env::temp_dir().join(format!("dbx-types-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let all = || [".pdf", ".txt", ".png"].map(String::from);
        let edge = |x: &str| match x {
            ".pdf" => "msedge.exe,13||".to_string(),
            ".png" => format!("photos||{}", icons::PICTURED),
            _ => "imageres.dll,-102||".to_string(),
        };
        let viewer = |x: &str| if x == ".pdf" { "viewer.exe,1||".to_string() } else { edge(x) };
        let mut t = Types::read(file.clone());
        // Never noted (the first start that notes them): made again, but for pictures.
        assert_eq!(t.outdated(all(), edge), [".pdf", ".txt"].map(String::from).into());
        assert!(t.outdated(all(), edge).is_empty());
        // Kept between starts: an app installed meanwhile.
        let mut t = Types::read(file.clone());
        assert_eq!(t.outdated(all(), viewer), [".pdf".to_string()].into());
        assert!(t.outdated(all(), viewer).is_empty());
        // A new file shows that its type has changed; a type seen first is only noted.
        assert!(!t.made([".pdf".to_string(), ".md".to_string()], viewer));
        assert!(t.made([".pdf".to_string()], edge));
        assert!(t.outdated([".md".to_string()], viewer).is_empty());
        // Pictures no more (or now): made again.
        assert_eq!(t.outdated([".png".to_string()], |_| "photos||".into()), [".png".to_string()].into());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_paste_can_be_undone_until_its_files_are_gone() {
        deskboxes_shell::com_sta();
        let d = std::env::temp_dir().join(format!("dbx-paste-{}", std::process::id()));
        std::fs::create_dir_all(d.join("from")).unwrap();
        std::fs::create_dir_all(d.join("to")).unwrap();
        let p = |n: &str| d.join(n).display().to_string();
        std::fs::write(d.join("from/a.txt"), "a").unwrap();
        // Copied, then into its own folder (another name), then cut.
        let (n, copied) = paste_files(&[p("from\\a.txt")], false, &p("to"), 0, true).unwrap();
        assert!(n == 1 && d.join("to/a.txt").is_file() && d.join("from/a.txt").is_file());
        let (_, FileOp::Copied(own)) = paste_files(&[p("from\\a.txt")], false, &p("from"), 0, true).unwrap() else { panic!() };
        assert!(own[0].to != p("from\\a.txt") && std::path::Path::new(&own[0].to).is_file());
        assert!(paste_files(&[p("from\\a.txt")], true, &p("from"), 0, true).is_none());
        std::fs::remove_file(d.join("to/a.txt")).unwrap();
        assert!(step_gone(&copied, true) && !step_gone(&copied, false));
        let (_, moved) = paste_files(&[p("from\\a.txt")], true, &p("to"), 0, true).unwrap();
        assert!(d.join("to/a.txt").is_file() && !d.join("from/a.txt").exists() && !step_gone(&moved, true));
        assert!(undo_files(&moved, true, 0, true).is_some() && d.join("from/a.txt").is_file());
        assert!(step_gone(&moved, true));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn an_icon_of_its_own_is_not_its_types() {
        let e = |p: &str, attrs| Entry { path: p.into(), name: String::new(), attrs, size: 0, modified: 0, source: deskboxes_core::Source::User };
        assert_eq!(Types::of(&e(r"C:\d\A.PDF", 0)).as_deref(), Some(".pdf"));
        for (p, attrs) in [(r"C:\d\a.lnk", 0), (r"C:\d\a.exe", 0), (r"C:\d\folder.pdf", 0x10), (r"C:\d\README", 0)] {
            assert_eq!(Types::of(&e(p, attrs)), None, "{p}");
        }
    }

    /// Icon pictures of any size, put together as on the desktop.
    #[test]
    fn fuzz_icon_pictures() {
        deskboxes_fuzz::Fuzz::bytes("icon_pictures").seed([48, 48, 48, 32, 32, 200]).seed([1, 255, 16, 3, 9, 0]).max_len(12).run(|b| {
            let n = |i: usize| b.get(i).copied().unwrap_or(1) as u32;
            let img = |w: u32, h: u32| IconImage { w, h, bgra: (0..w * h * 4).map(|i| (i * 7 + n(5)) as u8).collect() };
            let whole = |i: &IconImage| assert_eq!(i.bgra.len(), (i.w * i.h * 4) as usize);
            let px = n(2).max(1);
            let mut icon = fit(img(n(0).max(1), n(1).max(1)), px);
            whole(&icon);
            assert!(icon.w <= px && icon.h <= px && icon.w > 0 && icon.h > 0);
            let over = img(n(3).max(1), n(4).max(1));
            composite(&mut icon, &over);
            add_shield(&mut icon, &over);
            whole(&icon);
            whole(&trim(&icon));
        });
    }
}
