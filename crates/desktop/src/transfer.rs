//! Moving to another PC (Settings › Saved layouts): everything — settings, the boxes, pages and
//! rules of every screen, the saved layouts — into one file, and back from it.
//!
//! Icons are known by their file IDs, which another PC does not share, so the file also keeps
//! each icon's file name: importing matches icons by name, moves paths under the old user folder
//! to this PC's, and the old main screen to this one's. Importing keeps what there was under
//! Saved layouts first, then starts Deskboxes again on the imported files.

use crate::app::App;
use deskboxes_core::screens as scr;
use deskboxes_core::*;
use deskboxes_i18n::{t, S};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub const FORMAT: &str = "deskboxes-export";
pub const EXT: &str = "deskboxes";

/// Started again after an import, without the watchdog to do it (a test window).
static RESPAWN: AtomicBool = AtomicBool::new(false);

/// The export file.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Export {
    pub format: String,
    pub version: u32,
    /// The Deskboxes version that wrote it.
    pub app: String,
    /// When (local time, "2026-11-24 15:30").
    pub exported: String,
    /// The user folder it was exported from (`C:\Users\name`).
    pub profile: String,
    /// The main screen there (its id in the layout).
    pub main_screen: String,
    /// Icon key -> its file name, for matching icons on another PC.
    pub items: BTreeMap<String, ExportItem>,
    pub settings: Value,
    pub layout: Value,
    /// Saved layouts by id.
    #[serde(default)]
    pub saved: BTreeMap<String, Value>,
    /// The names given to them, by id.
    #[serde(default)]
    pub saved_names: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ExportItem {
    /// The file's name, lowercase.
    pub name: String,
    /// On the public desktop (all users).
    #[serde(default)]
    pub public: bool,
}

/// What changes from the exporting PC to this one, string by string (icon keys, the main
/// screen, paths under the user folder). Each string is mapped once: no chain of replacements.
#[derive(Default, Debug)]
pub struct Remap {
    pub keys: HashMap<String, String>,
    pub screen: Option<(String, String)>,
    pub profile: Option<(String, String)>,
}

impl Remap {
    pub fn string(&self, s: &str) -> String {
        if let Some(n) = self.keys.get(s) {
            return n.clone();
        }
        if let Some((o, n)) = &self.screen {
            if s == o {
                return n.clone();
            }
        }
        if let Some((o, n)) = &self.profile {
            // A path ("C:\Users\old\Documents\x"), or a path key ("p:c:\users\old\desktop\x").
            let (pre, rest) = match s.strip_prefix("p:") {
                Some(r) => ("p:", r),
                None => ("", s),
            };
            let head = rest.get(..o.len());
            let tail = rest.get(o.len()..).unwrap_or("");
            if head.is_some_and(|h| h.eq_ignore_ascii_case(o)) && (tail.is_empty() || tail.starts_with('\\')) {
                let n = if pre.is_empty() { n.clone() } else { n.to_lowercase() };
                return format!("{pre}{n}{tail}");
            }
        }
        s.to_string()
    }

    /// Every string in `v`, object keys too.
    pub fn value(&self, v: Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.string(&s)),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| self.value(x)).collect()),
            Value::Object(m) => Value::Object(m.into_iter().map(|(k, x)| (self.string(&k), self.value(x))).collect()),
            other => other,
        }
    }
}

/// The exported icons' keys -> the keys of the icons here with the same file name (on the same
/// desktop, the user's or the public one, where both have one). Each icon here is taken once.
pub fn match_keys(old: &BTreeMap<String, ExportItem>, here: &[(String, String, bool)]) -> HashMap<String, String> {
    let mut by_name: HashMap<&str, Vec<(&str, bool)>> = HashMap::new();
    for (k, name, public) in here {
        by_name.entry(name.as_str()).or_default().push((k.as_str(), *public));
    }
    let mut taken: HashSet<&str> = HashSet::new();
    let mut out = HashMap::new();
    // Same desktop first, then any.
    for same in [true, false] {
        for (k, it) in old {
            if out.contains_key(k) {
                continue;
            }
            let Some(c) = by_name.get(it.name.as_str()) else { continue };
            if let Some((nk, _)) = c.iter().find(|(nk, p)| !taken.contains(nk) && (!same || *p == it.public)) {
                taken.insert(nk);
                out.insert(k.clone(), nk.to_string());
            }
        }
    }
    out.retain(|k, v| k != v);
    out
}

pub fn read(path: &Path) -> Result<Export, String> {
    parse(&std::fs::read(path).map_err(|e| e.to_string())?)
}

fn parse(b: &[u8]) -> Result<Export, String> {
    let e: Export = serde_json::from_slice(b).map_err(|e| e.to_string())?;
    if e.format != FORMAT || e.version != 1 {
        return Err(format!("format {} {}", e.format, e.version));
    }
    serde_json::from_value::<MonitorLayout>(e.layout.clone()).map_err(|e| format!("layout: {e}"))?;
    Ok(e)
}

/// Start Deskboxes again after an import when there is no watchdog to (a test window).
pub fn respawn_if_wanted() {
    if !RESPAWN.load(Ordering::Acquire) {
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--first-run-template").collect();
    match std::env::current_exe().map(|exe| std::process::Command::new(exe).args(&args).spawn()) {
        Ok(Ok(_)) => log::info!("import: started again"),
        Ok(Err(e)) | Err(e) => log::warn!("import: cannot start again: {e}"),
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

impl App {
    fn main_screen_id(&self) -> String {
        match self.screens.first() {
            Some(s) => s.mon.id.clone(),
            None => scr::current(&self.layout).to_string(),
        }
    }

    /// Everything into the file at `path`.
    pub fn export_all(&mut self, path: &Path) -> Result<(), String> {
        let items = self
            .items
            .iter()
            .filter(|(_, it)| matches!(it.source, Source::User | Source::Public | Source::Fixture))
            .filter_map(|(k, it)| {
                let name = Path::new(&it.parsing_name).file_name()?.to_string_lossy().to_lowercase();
                Some((k.0.to_string(), ExportItem { name, public: it.source == Source::Public }))
            })
            .collect();
        // (Notes, to-dos and events left out when Settings › Saved layouts says so.)
        let personal = self.settings.saved.export_personal;
        let mut layout = self.layout.clone();
        if !personal {
            clear_personal(&mut layout);
        }
        let mut saved = BTreeMap::new();
        for e in std::fs::read_dir(self.saved_dir()).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json") {
                let id = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                if !crate::saved::is_id(&id) {
                    continue;
                }
                if let Some(mut m) = persist::load_layout(&self.saved_dir(), &id) {
                    if !personal {
                        clear_personal(&mut m);
                    }
                    saved.insert(id, serde_json::to_value(&m).map_err(|e| e.to_string())?);
                }
            }
        }
        let e = Export {
            format: FORMAT.into(),
            version: 1,
            app: env!("CARGO_PKG_VERSION").into(),
            exported: crate::saved::shown(crate::saved::local_stamp()),
            profile: std::env::var("USERPROFILE").unwrap_or_default(),
            main_screen: self.main_screen_id(),
            items,
            // (Without this PC's usage ping ID and answer, and the user's keys for data sources.)
            settings: serde_json::to_value(Settings {
                telemetry: Default::default(),
                sources: self.settings.sources.without_keys(),
                github_token: String::new(),
                calendar: CalendarSettings { events: if personal { self.settings.calendar.events.clone() } else { vec![] }, ..self.settings.calendar.clone() },
                ..self.settings.clone()
            }).map_err(|e| e.to_string())?,
            layout: serde_json::to_value(&layout).map_err(|e| e.to_string())?,
            saved_names: crate::saved::read_names(&self.saved_dir()).into_iter().filter(|(id, _)| saved.contains_key(id)).collect(),
            saved,
        };
        let bytes = serde_json::to_vec_pretty(&e).map_err(|e| e.to_string())?;
        persist::write_atomic(path, &bytes).map_err(|e| e.to_string())?;
        log::info!("exported to {}: {} icons, {} saved layouts", path.display(), e.items.len(), e.saved.len());
        Ok(())
    }

    /// Settings › Export: where to, then the file, then what happened.
    pub fn exported(&mut self, path: &Path) {
        let l = self.lang;
        let (title, body) = match self.export_all(path) {
            Ok(()) => (t(l, S::ExportDoneTitle).to_string(), t(l, S::ExportDoneBody).replace("{file}", &file_name(path))),
            Err(e) => {
                log::warn!("export to {}: {e}", path.display());
                (t(l, S::ExportPickTitle).to_string(), t(l, S::ExportFailed).replace("{error}", &e))
            }
        };
        self.info_dialog(&title, &body);
    }

    /// Settings › Import: the file chosen; ask first.
    pub fn ask_import(&mut self, path: PathBuf) {
        let l = self.lang;
        match read(&path) {
            Ok(e) => {
                let body = serde_json::json!({
                    "kind": "confirm",
                    "title": t(l, S::ImportTitle).replace("{file}", &file_name(&path)),
                    "body": t(l, S::ImportBody).replace("{when}", &e.exported),
                    "ok": t(l, S::ImportOk),
                    "cancel": t(l, S::Cancel),
                });
                self.open_dialog(crate::pages::Ask::Import(path), body);
            }
            Err(e) => {
                log::warn!("import {}: {e}", path.display());
                self.info_dialog(t(l, S::ImportPickTitle), t(l, S::ImportBad));
            }
        }
    }

    /// A message with only OK.
    pub fn info_dialog(&mut self, title: &str, body: &str) {
        let body = serde_json::json!({ "kind": "confirm", "title": title, "body": body, "ok": t(self.lang, S::Ok), "cancel": "" });
        self.open_dialog(crate::pages::Ask::Info, body);
    }

    /// Import the file at `path` (asked): what there is now goes to Saved layouts, the files
    /// are written, and Deskboxes starts again on them.
    pub fn import_all(&mut self, path: &Path) {
        let e = match read(path) {
            Ok(e) => e,
            Err(err) => {
                log::warn!("import {}: {err}", path.display());
                return self.info_dialog(t(self.lang, S::ImportPickTitle), t(self.lang, S::ImportBad));
            }
        };
        if !self.layout_access.writable() {
            return self.info_dialog(t(self.lang, S::ImportPickTitle), t(self.lang, S::LayoutReadOnly));
        }
        if let Err(err) = self.try_save_layout_now() {
            let body = t(self.lang, S::ImportNoBackup).replace("{error}", &err.to_string());
            return self.info_dialog(t(self.lang, S::ImportPickTitle), &body);
        }
        let here: Vec<(String, String, bool)> = self
            .items
            .iter()
            .filter(|(_, it)| matches!(it.source, Source::User | Source::Public | Source::Fixture))
            .filter_map(|(k, it)| Some((k.0.to_string(), Path::new(&it.parsing_name).file_name()?.to_string_lossy().to_lowercase(), it.source == Source::Public)))
            .collect();
        let profile_now = std::env::var("USERPROFILE").unwrap_or_default();
        let remap = Remap {
            keys: match_keys(&e.items, &here),
            screen: Some((e.main_screen.clone(), self.main_screen_id())).filter(|(o, n)| !o.is_empty() && o != n),
            profile: Some((e.profile.clone(), profile_now)).filter(|(o, n)| !o.is_empty() && !n.is_empty() && !o.eq_ignore_ascii_case(n)),
        };
        log::info!("import {} (from {}, {}): {} of {} icons matched by name", path.display(), e.app, e.exported, remap.keys.len(), e.items.len());
        let mut layout: MonitorLayout = match serde_json::from_value(remap.value(e.layout)) {
            Ok(l) => l,
            Err(err) => {
                log::warn!("import layout: {err}");
                return self.info_dialog(t(self.lang, S::ImportPickTitle), t(self.lang, S::ImportBad));
            }
        };
        // (Exported before boxes had Windows' look: as when updating.)
        layout.windows_look();
        layout.make_room_for_titles(&self.grid, self.work);
        let mut settings: Settings = serde_json::from_value(e.settings).unwrap_or_else(|_| self.settings.clone());
        settings.windows_look();
        // (This PC's own: Deskboxes is on here.)
        settings.enabled = self.settings.enabled;
        settings.telemetry = self.settings.telemetry.clone();
        // (Betas and automatic updates are this PC's own answers: betas turn the usage ping on,
        // which needs this PC's yes after their warning.)
        settings.update.beta = self.settings.update.beta;
        settings.update.auto = self.settings.update.auto;
        settings.sources.twelvedata_key = self.settings.sources.twelvedata_key.clone();
        settings.sources.finnhub_key = self.settings.sources.finnhub_key.clone();
        settings.github_token = self.settings.github_token.clone();
        let mut incoming = Vec::new();
        for (id, v) in e.saved {
            if !crate::saved::is_id(&id) { continue; }
            match serde_json::from_value::<MonitorLayout>(remap.value(v)) {
                Ok(mut m) => {
                    m.windows_look();
                    m.make_room_for_titles(&self.grid, self.work);
                    incoming.push((id.clone(), m, e.saved_names.get(&id).cloned()));
                }
                Err(err) => log::warn!("import saved layout {id}: {err}"),
            }
        }
        let written = crate::saver::flush_result(std::time::Duration::from_secs(15)).and_then(|()|
            publish_import(&self.paths.layouts, &self.topology, &self.saved_dir(), &self.paths.settings,
                &layout, &settings, incoming));
        if let Err(err) = written {
            log::warn!("import: {err}");
            let body = t(self.lang, S::ImportNotWritten).replace("{error}", &err.to_string());
            return self.info_dialog(t(self.lang, S::ImportPickTitle), &body);
        }
        self.settings = settings;
        self.settings_dirty = false;
        self.settings_written();
        self.layout = layout;
        crate::saver::forget_written();
        // Start again on the imported files: the watchdog does it (as after an Explorer restart
        // with nothing on screen); a test window starts itself.
        let watched = crate::guard::watched(&self.args);
        if !watched {
            RESPAWN.store(true, Ordering::Release);
        }
        let code = if watched { deskboxes_shell::telemetry::RESTART_EXIT as i32 } else { 0 };
        log::info!("import: starting again (exit {code})");
        unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(code) };
    }
}

/// Publish a complete new named layout without replacing a pre-existing one. MoveFileW is
/// same-directory and does not replace existing files (unlike std::fs::rename on Windows).
fn publish_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::{fs, io::{self, Write}, sync::atomic::AtomicU64};
    use windows::core::HSTRING;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() { fs::create_dir_all(dir)?; }
    let tmp = path.with_extension(format!("import.{}.{}.tmp", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    let result = result.and_then(|_| unsafe {
        windows::Win32::Storage::FileSystem::MoveFileW(&HSTRING::from(tmp.as_os_str()), &HSTRING::from(path.as_os_str()))
            .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xffff))
    });
    if result.is_err() { let _ = fs::remove_file(tmp); }
    result
}

/// Commit on this process's writer thread boundary. On a recoverable error, undo only this
/// import's writes, in reverse order. This isn't a transaction across power loss.
fn publish_import(
    layouts: &Path, topology: &str, dir: &Path, settings_path: &Path,
    layout: &MonitorLayout, settings: &Settings, incoming: Vec<(String, MonitorLayout, Option<String>)>,
) -> std::io::Result<()> {
    use std::{fs, io::{self, Error, ErrorKind}};
    fn original(path: &Path) -> io::Result<Option<Vec<u8>>> {
        match fs::read(path) {
            Ok(b) => Ok(Some(b)), Err(e) if e.kind() == ErrorKind::NotFound => Ok(None), Err(e) => Err(e),
        }
    }
    let active = persist::layout_path(layouts, topology);
    let prior = original(&active)?;
    let names_path = crate::saved::names_path(dir);
    let mut undo: Vec<(PathBuf, Option<Vec<u8>>)> = Vec::new();
    let result: io::Result<()> = (|| {
        let mut added = BTreeMap::new();
        for (id, m, name) in incoming {
            if !crate::saved::is_id(&id) { continue; }
            let path = persist::layout_path(dir, &id);
            let bytes = persist::try_layout_bytes(&id, &m).map_err(Error::other)?;
            match publish_new(&path, &bytes) {
                Ok(()) => undo.push((path, None)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
            if let Some(name) = name { added.insert(id, name); }
        }
        if !added.is_empty() {
            let previous = original(&names_path)?;
            let mut names: BTreeMap<String, String> = match previous.as_deref() {
                Some(b) => serde_json::from_slice(b).map_err(|e| Error::new(ErrorKind::InvalidData, e))?,
                None => BTreeMap::new(),
            };
            for (id, name) in added {
                names.entry(id).or_insert_with(|| name.chars().filter(|c| !c.is_control()).take(60).collect());
            }
            crate::saved::write_names(dir, &names)?;
            undo.push((names_path, previous));
        }
        persist::save_layout(layouts, topology, layout)?;
        undo.push((active, prior));
        // Last fallible operation. Keep the existing unreadable-settings safeguard.
        persist::save_settings(settings_path, settings)
    })();
    if let Err(cause) = result {
        let mut errors = Vec::new();
        for (path, old) in undo.into_iter().rev() {
            let restore = match old {
                Some(b) => persist::write_atomic(&path, &b),
                None => fs::remove_file(&path),
            };
            if let Err(e) = restore { errors.push(format!("{}: {e}", path.display())); }
        }
        if errors.is_empty() { return Err(cause); }
        return Err(Error::other(format!("{cause}; rollback: {}", errors.join("; "))));
    }
    Ok(())
}

/// What was written into notes and to-do lists, out of an export.
fn clear_personal(layout: &mut MonitorLayout) {
    let clear = |widgets: &mut [deskboxes_core::Widget]| {
        for w in widgets.iter_mut() {
            w.opts.remove("note");
            w.opts.remove("items");
            // (Their titles are written by the person too; another widget's is a label.)
            if matches!(w.kind.as_str(), "notes" | "todo") {
                w.opts.remove("title");
            }
        }
    };
    clear(&mut layout.widgets);
    clear(&mut layout.sidebar.widgets);
    for page in layout.parked.values_mut() {
        clear(&mut std::sync::Arc::make_mut(page).widgets);
    }
}

/// Windows' Save dialog for an export file, over `owner`.
pub fn pick_save(owner: windows::Win32::Foundation::HWND, title: &str, kind: &str, name: &str) -> Option<PathBuf> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let (n, spec) = (HSTRING::from(kind), HSTRING::from(format!("*.{EXT}")));
        let _ = d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }]);
        let _ = d.SetDefaultExtension(&HSTRING::from(EXT));
        let _ = d.SetFileName(&HSTRING::from(name));
        let _ = d.SetTitle(&HSTRING::from(title));
        let _ = d.SetOptions(d.GetOptions().unwrap_or_default() | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);
        d.Show(Some(owner)).ok()?;
        item_path(&d.GetResult().ok()?)
    }
}

/// Windows' Open dialog for an export file, over `owner`.
pub fn pick_open(owner: windows::Win32::Foundation::HWND, title: &str, kind: &str) -> Option<PathBuf> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let (n, spec) = (HSTRING::from(kind), HSTRING::from(format!("*.{EXT}")));
        let _ = d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }]);
        let _ = d.SetTitle(&HSTRING::from(title));
        let _ = d.SetOptions(d.GetOptions().unwrap_or_default() | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
        d.Show(Some(owner)).ok()?;
        item_path(&d.GetResult().ok()?)
    }
}

unsafe fn item_path(item: &windows::Win32::UI::Shell::IShellItem) -> Option<PathBuf> {
    let p = item.GetDisplayName(windows::Win32::UI::Shell::SIGDN_FILESYSPATH).ok()?;
    let s = p.to_string().ok();
    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
    s.map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_failed_import_does_not_publish_named_layouts_or_names() {
        use std::os::windows::fs::OpenOptionsExt;
        const ID: &str = "20261231010000";
        for blocked in ["layout","settings","none"] {
            let root = std::env::temp_dir().join(format!("dbx-audit-import-{blocked}-{}", std::process::id()));
            let (layouts, saved, settings) = (root.join("layouts"), root.join("saved"), root.join("settings.json"));
            let old = MonitorLayout::default();
            let new = MonitorLayout { widgets: vec![Widget { id: 17, ..Default::default() }], ..Default::default() };
            persist::save_layout(&layouts,"desktop",&old).unwrap();
            persist::save_settings(&settings,&Settings::default()).unwrap();
            let path = persist::layout_path(&layouts,"desktop");
            let lock = (blocked != "none").then(|| std::fs::OpenOptions::new().read(true).share_mode(0)
                .open(if blocked=="layout" { &path } else { &settings }).unwrap());
            let result = publish_import(&layouts,"desktop",&saved,&settings,&new,&Settings::default(),
                vec![(ID.into(),new.clone(),Some("Imported".into()))]);
            drop(lock);
            let accepted = blocked=="none";
            let actual=(result.is_ok(), persist::layout_path(&saved,ID).is_file(),
                crate::saved::read_names(&saved).contains_key(ID),persist::load_layout(&layouts,"desktop")==Some(if accepted {new} else {old}));
            std::fs::remove_dir_all(&root).unwrap();
            assert_eq!(actual,(accepted,accepted,accepted,true),"locked {blocked}");
        }
    }

    #[test]
    fn audit_import_keeps_existing_named_bytes_and_restores_missing_active() {
        use std::{fs, os::windows::fs::OpenOptionsExt};
        let root = std::env::temp_dir().join(format!("dbx-import-control-{}", std::process::id()));
        let (layouts, saved, settings) = (root.join("layouts"), root.join("saved"), root.join("settings.json"));
        fs::create_dir_all(&saved).unwrap();
        let m = MonitorLayout::default();
        let (existing, new) = ("20261231010001", "20261231010002");
        let existing_path = persist::layout_path(&saved, existing);
        fs::write(&existing_path, b"don't replace").unwrap();
        let names = saved.join("names.json");
        let old_names = br#"{  "20261231010001" : "Original"  }"#;
        fs::write(&names, old_names).unwrap();
        persist::save_settings(&settings, &Settings::default()).unwrap();
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&settings).unwrap();
        let r = publish_import(&layouts, "desktop", &saved, &settings, &m, &Settings::default(),
            vec![(existing.into(), m.clone(), Some("Overwrite".into())),(new.into(),m.clone(), Some("New".into()))]);
        drop(lock);
        assert!(r.is_err());
        assert_eq!(fs::read(&existing_path).unwrap(), b"don't replace");
        assert_eq!(fs::read(&names).unwrap(), old_names);
        assert!(!persist::layout_path(&layouts, "desktop").exists() && !persist::layout_path(&saved, new).exists());
        assert_eq!(fs::read_dir(&saved).unwrap().count(), 2);
        // The same import now succeeds. The existing named layout and its display name aren't overwritten.
        publish_import(&layouts, "desktop", &saved, &settings, &m, &Settings::default(),
            vec![(existing.into(), m.clone(), Some("Overwrite".into())),(new.into(),m.clone(), Some("New".into()))]).unwrap();
        assert_eq!(fs::read(&existing_path).unwrap(), b"don't replace");
        assert_eq!(crate::saved::read_names(&saved)[existing], "Original");
        assert_eq!(crate::saved::read_names(&saved)[new], "New");
        fs::remove_dir_all(&root).unwrap();
    }

    fn item(name: &str, public: bool) -> ExportItem {
        ExportItem { name: name.into(), public }
    }

    #[test]
    fn icons_match_by_name_and_desktop() {
        let mut old = BTreeMap::new();
        old.insert("f:1:a".to_string(), item("notes.txt", false));
        old.insert("f:1:b".to_string(), item("game.lnk", true));
        old.insert("f:1:c".to_string(), item("gone.txt", false));
        old.insert("f:1:d".to_string(), item("same.lnk", false));
        old.insert("f:1:e".to_string(), item("same.lnk", true));
        let here = vec![
            ("f:2:a".to_string(), "notes.txt".to_string(), false),
            ("f:2:b".to_string(), "game.lnk".to_string(), true),
            ("f:2:e".to_string(), "same.lnk".to_string(), true),
            ("f:2:d".to_string(), "same.lnk".to_string(), false),
        ];
        let m = match_keys(&old, &here);
        assert_eq!(m.get("f:1:a").map(String::as_str), Some("f:2:a"));
        assert_eq!(m.get("f:1:b").map(String::as_str), Some("f:2:b"));
        assert_eq!(m.get("f:1:d").map(String::as_str), Some("f:2:d"));
        assert_eq!(m.get("f:1:e").map(String::as_str), Some("f:2:e"));
        assert!(!m.contains_key("f:1:c"));
    }

    #[test]
    fn an_export_without_personal_data_has_none() {
        let widget = |kind: &str| {
            let mut w = deskboxes_core::Widget { kind: kind.into(), ..Default::default() };
            for k in ["note", "items", "title"] {
                w.opts.insert(k.into(), "private".into());
            }
            w
        };
        let mut l = MonitorLayout { widgets: vec![widget("notes"), widget("todo"), widget("clock")], ..Default::default() };
        clear_personal(&mut l);
        assert!(l.widgets[0].opts.is_empty() && l.widgets[1].opts.is_empty());
        assert_eq!(l.widgets[2].opt("title"), "private");
    }

    #[test]
    fn remap_is_one_pass() {
        let mut r = Remap::default();
        // a -> b and b -> c: "a" becomes "b", not "c".
        r.keys.insert("f:a".into(), "f:b".into());
        r.keys.insert("f:b".into(), "f:c".into());
        r.screen = Some(("DISPLAY-OLD".into(), "DISPLAY-NEW".into()));
        r.profile = Some((r"C:\Users\Old".into(), r"C:\Users\new".into()));
        let v = serde_json::json!({
            "loose": { "f:a": [1, 2], "f:b": [3, 4] },
            "folder": r"C:\Users\old\Documents\Games",
            "other": r"C:\Users\Oldest\x",
            "key": r"p:c:\users\old\desktop\x.txt",
            "shown": { "DISPLAY-OLD": 2 }
        });
        let out = r.value(v);
        assert_eq!(out["loose"]["f:b"], serde_json::json!([1, 2]));
        assert_eq!(out["loose"]["f:c"], serde_json::json!([3, 4]));
        assert_eq!(out["folder"], serde_json::json!(r"C:\Users\new\Documents\Games"));
        assert_eq!(out["other"], serde_json::json!(r"C:\Users\Oldest\x"));
        assert_eq!(out["key"], serde_json::json!(r"p:c:\users\new\desktop\x.txt"));
        assert_eq!(out["shown"]["DISPLAY-NEW"], serde_json::json!(2));
    }

    /// An export file, from anyone: what importing it writes can be read again.
    #[test]
    fn fuzz_export_file() {
        let layout = serde_json::json!({ "boxes": [{ "id": 2, "rect": { "x": 1, "y": 2, "w": 300, "h": 200 }, "style": {}, "active_tab": 0, "folder": "C:\\Users\\old\\Docs", "tabs": [{ "id": 3, "title": "T", "items": ["f:1", "p:c:\\users\\old\\desktop\\b.txt"] }] }], "loose": { "f:2": { "col": 0, "row": 1 } }, "widgets": [{ "id": 4, "kind": "ai", "opts": { "aiClaude": "1" } }] });
        let file = serde_json::json!({ "format": FORMAT, "version": 1, "app": "0.2.0", "exported": "2026-11-24 15:30", "profile": r"C:\Users\old", "main_screen": "A", "items": { "f:1": { "name": "a.txt", "public": false }, "f:2": { "name": "b.txt", "public": true } }, "settings": Settings::default(), "layout": layout, "saved": { "20261124153000": layout }, "saved_names": { "20261124153000": "Mine" } });
        let here = [("f:9".to_string(), "a.txt".to_string(), false), ("f:8".to_string(), "b.txt".to_string(), false)];
        deskboxes_fuzz::Fuzz::json("export_file").seed(file.to_string()).words(&["f:1", "f:9", r"C:\Users\old", "p:", "A", "..\\x"]).run(|b| {
            let Ok(e) = parse(b) else { return };
            let remap = Remap { keys: match_keys(&e.items, &here), screen: Some((e.main_screen.clone(), "B".into())), profile: Some((e.profile.clone(), r"C:\Users\nowa".into())).filter(|(o, _)| !o.is_empty()) };
            let mut taken: Vec<&String> = remap.keys.values().collect();
            taken.sort_unstable();
            assert!(taken.windows(2).all(|w| w[0] != w[1]), "two icons became one");
            let Ok(mut l) = serde_json::from_value::<MonitorLayout>(remap.value(e.layout)) else { return };
            clear_personal(&mut l);
            assert!(persist::read_layout(&persist::layout_bytes("desktop", &l)).is_ok(), "the imported layout cannot be read");
            for id in e.saved.keys().filter(|id| crate::saved::is_id(id)) {
                assert!(!id.contains(['\\', '/', '.', ':']));
                crate::saved::shown(id.parse().unwrap());
            }
        });
    }
}
