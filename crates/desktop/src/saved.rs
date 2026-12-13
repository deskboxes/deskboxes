//! Saved layouts (Settings › Saved layouts; Deskboxes › Saved layouts): keep how the boxes are
//! arranged now and go back to it later, or back to one of the daily backups. Only our layout
//! files are written (never a Desktop folder); restoring is one step that Undo takes back.

use crate::app::App;
use deskboxes_core::*;
use std::path::PathBuf;

/// A layout that can be restored: its id (YYYYMMDDHHMMSS, or YYYYMMDD for a daily backup), when
/// it is from (as shown) and how many boxes it has.
pub struct SavedLayout {
    pub id: u64,
    pub when: String,
    pub boxes: usize,
    /// The name it was given (Settings › Saved layouts › Rename), or "".
    pub name: String,
    /// Its boxes' places on the main screen, as fractions of the screen (for a small picture).
    pub rects: Vec<[f32; 4]>,
}

/// What Settings shows of a layout file: how many boxes, and where (see `SavedLayout::rects`).
pub type SavedInfo = (usize, Vec<[f32; 4]>);

/// The names given to saved layouts, by id, in `names.json` beside them.
fn names_path(dir: &std::path::Path) -> PathBuf {
    dir.join("names.json")
}

fn read_names(dir: &std::path::Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read(names_path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn local_stamp() -> u64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    ((t.wYear as u64 * 100 + t.wMonth as u64) * 100 + t.wDay as u64) * 1_000_000 + (t.wHour as u64 * 100 + t.wMinute as u64) * 100 + t.wSecond as u64
}

/// Until 0.1.3 the layout file was named after the main screen's size ("primary-2560x1440-96");
/// now one file ("desktop") holds every screen's pages. The first start after that copies the
/// saved layouts across (the old ones stay where they were, for an older version).
pub fn copy_legacy_saved(paths: &crate::Paths, legacy: &str, now: &str) {
    let root = paths.layouts.parent().map(|p| p.join("saved")).unwrap_or_else(|| paths.layouts.join("saved"));
    let (from, to) = (root.join(legacy), root.join(now));
    if to.exists() || !from.is_dir() {
        return;
    }
    let mut n = 0;
    if std::fs::create_dir_all(&to).is_ok() {
        for e in std::fs::read_dir(&from).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "json") && std::fs::copy(e.path(), to.join(e.file_name())).is_ok() {
                n += 1;
            }
        }
    }
    log::info!("saved layouts: {n} copied from {legacy} to {now}");
}

/// "2026-11-20 04:15" (saved) or "2026-11-20" (a day's backup).
pub fn shown(id: u64) -> String {
    if id >= 10_000_000_000_000 {
        let (d, t) = (id / 1_000_000, id % 1_000_000);
        format!("{:04}-{:02}-{:02} {:02}:{:02}", d / 10_000, d / 100 % 100, d % 100, t / 10_000, t / 100 % 100)
    } else {
        format!("{:04}-{:02}-{:02}", id / 10_000, id / 100 % 100, id % 100)
    }
}

impl App {
    pub fn saved_dir(&self) -> PathBuf {
        self.paths.layouts.parent().map(|p| p.join("saved")).unwrap_or_else(|| self.paths.layouts.join("saved")).join(&self.topology)
    }

    /// Saved layouts of this screen setup, newest first (each read, for its box count).
    pub fn saved_layouts(&self) -> Vec<SavedLayout> {
        let names = read_names(&self.saved_dir());
        let mut v: Vec<SavedLayout> = std::fs::read_dir(self.saved_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let id: u64 = e.path().file_stem()?.to_str()?.parse().ok()?;
                let (boxes, rects) = self.box_count(&self.saved_dir(), &id.to_string())?;
                let name = names.get(&id.to_string()).cloned().unwrap_or_default();
                Some(SavedLayout { id, when: shown(id), boxes, name, rects })
            })
            .collect();
        v.sort_by(|a, b| b.id.cmp(&a.id));
        v
    }

    /// The daily backups that have this screen setup's layout, newest first.
    pub fn backup_layouts(&self) -> Vec<SavedLayout> {
        let mut v: Vec<SavedLayout> = std::fs::read_dir(&self.paths.backups)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let day = e.file_name().to_str()?.to_string();
                let id: u64 = day.replace('-', "").parse().ok()?;
                let p = e.path();
                let (boxes, rects) = self.box_count(&p, &self.topology).or_else(|| self.box_count(&p, &self.legacy_topology))?;
                Some(SavedLayout { id, when: shown(id), boxes, name: String::new(), rects })
            })
            .collect();
        v.sort_by(|a, b| b.id.cmp(&a.id));
        v
    }

    /// How many boxes the layout file `name` in `dir` has (None: none there, or unreadable).
    /// Read once per version of the file: Settings lists every saved layout and backup on each
    /// refresh, and reading them all each time was the slow part of it.
    fn box_count(&self, dir: &std::path::Path, name: &str) -> Option<SavedInfo> {
        let file = persist::layout_path(dir, name);
        let md = std::fs::metadata(&file).ok()?;
        let stamp = (md.modified().ok(), md.len());
        if let Some((s, n)) = self.saved_meta.borrow().get(&file) {
            if *s == stamp {
                return n.clone();
            }
        }
        let (sw, sh) = (self.size_dip.0.max(1.0), self.size_dip.1.max(1.0));
        let n = persist::load_layout(dir, name).map(|l| {
            let rects = l.boxes.iter().take(40).map(|b| [b.rect.x / sw, b.rect.y / sh, b.rect.w / sw, b.rect.h / sh].map(|v| v.clamp(0.0, 1.0))).collect();
            (l.boxes.len(), rects)
        });
        self.saved_meta.borrow_mut().insert(file, (stamp, n.clone()));
        n
    }

    /// The layout in a day's backup folder (a backup from before 0.1.4 has it under the old name).
    fn backup_of(&self, day: &std::path::Path) -> Option<MonitorLayout> {
        persist::load_layout(day, &self.topology).or_else(|| persist::load_layout(day, &self.legacy_topology))
    }

    pub fn save_layout_now(&mut self) {
        if let Err(e) = self.try_save_layout_now() {
            let body = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SaveFailed).replace("{error}", &e.to_string());
            self.info_dialog(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SavedTitle), &body);
        }
    }

    /// The layout as it is now, kept under Saved layouts (written and read back).
    pub fn try_save_layout_now(&mut self) -> std::io::Result<()> {
        let id = local_stamp();
        let dir = self.saved_dir();
        let r = std::fs::create_dir_all(&dir).and_then(|_| persist::save_layout(&dir, &id.to_string(), &self.layout)).and_then(|_| {
            persist::load_layout(&dir, &id.to_string()).map(|_| ()).ok_or_else(|| std::io::Error::other("it could not be read back"))
        });
        if let Err(e) = &r {
            log::warn!("save layout {id}: {e}");
        }
        self.saved_changed();
        r
    }

    /// Go back to a saved layout (or a day's backup): one step, Undo takes it back.
    pub fn restore_layout(&mut self, id: u64) {
        let m = if id >= 10_000_000_000_000 {
            persist::load_layout(&self.saved_dir(), &id.to_string())
        } else {
            let day = shown(id);
            self.backup_of(&self.paths.backups.join(day))
        };
        let Some(m) = m else {
            log::warn!("restore layout {id}: not found");
            self.saved_changed();
            self.info_dialog(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SavedTitle), deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SavedGone));
            return;
        };
        self.scroll.clear();
        self.replace_saved_layout(m);
        self.hist.label_last("layout");
        self.offer_undo("layout");
        log::info!("restored layout {id}");
    }

    /// Give saved layout `id` a name ("": none, its date shows).
    pub fn rename_saved_layout(&mut self, id: u64, name: &str) {
        let dir = self.saved_dir();
        let mut names = read_names(&dir);
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
        if name.is_empty() {
            names.remove(&id.to_string());
        } else {
            names.insert(id.to_string(), name);
        }
        let r = serde_json::to_vec_pretty(&names).map_err(std::io::Error::other).and_then(|b| std::fs::write(names_path(&dir), b));
        if let Err(e) = r {
            log::warn!("rename saved layout {id}: {e}");
            let body = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SaveFailed).replace("{error}", &e.to_string());
            self.info_dialog(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SavedTitle), &body);
        }
        self.saved_changed();
    }

    pub fn delete_saved_layout(&mut self, id: u64) {
        let p = persist::layout_path(&self.saved_dir(), &id.to_string());
        if let Ok(bytes) = std::fs::read(&p) {
            self.settings_undo = Some(crate::app::SettingsUndo::Saved(p.clone(), bytes));
        }
        if let Err(e) = std::fs::remove_file(&p).or_else(|e| if p.exists() { Err(e) } else { Ok(()) }) {
            log::warn!("delete saved layout {id}: {e}");
            let body = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::ExportFailed).replace("{error}", &e.to_string());
            self.info_dialog(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SavedTitle), &body);
        }
        self.saved_changed();
    }

    /// The list in Settings changed.
    pub(crate) fn saved_changed(&mut self) {
        if self.host.is_some() {
            self.send_settings(false, None);
        }
    }
}
