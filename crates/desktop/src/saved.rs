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

/// Is `id` one a layout is saved under (YYYYMMDDHHMMSS)?
pub fn is_id(id: &str) -> bool {
    id.len() == 14 && id.bytes().all(|b| b.is_ascii_digit())
}

fn write_names(dir: &std::path::Path, names: &std::collections::BTreeMap<String, String>) -> std::io::Result<()> {
    persist::write_atomic(&names_path(dir), &serde_json::to_vec_pretty(names).map_err(std::io::Error::other)?)
}

/// Names that came with imported layouts (the ones here stay as they are).
pub fn add_names(dir: &std::path::Path, new: std::collections::BTreeMap<String, String>) {
    if new.is_empty() {
        return;
    }
    let mut names = read_names(dir);
    for (id, n) in new {
        names.entry(id).or_insert_with(|| n.chars().filter(|c| !c.is_control()).take(60).collect());
    }
    if let Err(e) = write_names(dir, &names) {
        log::warn!("names of imported layouts: {e}");
    }
}

pub fn read_names(dir: &std::path::Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read(names_path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn local_stamp() -> u64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    ((t.wYear as u64 * 100 + t.wMonth as u64) * 100 + t.wDay as u64) * 1_000_000 + (t.wHour as u64 * 100 + t.wMinute as u64) * 100 + t.wSecond as u64
}

/// Manual saves and automatic pre-import saves share a directory. Keep the
/// existing numeric id format, even when two saves land in the same second.
fn unused_stamp(dir: &std::path::Path, mut stamp: u64, undo: Option<&PathBuf>) -> std::io::Result<u64> {
    loop {
        let path = persist::layout_path(dir, &stamp.to_string());
        if undo != Some(&path) && !path.try_exists()? {
            return Ok(stamp);
        }
        let day = stamp / 1_000_000;
        let time = stamp % 1_000_000;
        let seconds = (time / 10_000) * 3600 + (time / 100 % 100) * 60 + time % 100 + 1;
        if seconds == 86_400 {
            let days = cal::days((day / 10_000) as i32, (day / 100 % 100) as u32, (day % 100) as u32);
            let (y, m, d) = cal::date(days + 1);
            stamp = (y as u64 * 10_000 + m as u64 * 100 + d as u64) * 1_000_000;
        } else {
            stamp = day * 1_000_000 + seconds / 3600 * 10_000 + seconds / 60 % 60 * 100 + seconds % 60;
        }
    }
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
        let dir = self.saved_dir();
        let names = read_names(&dir);
        let mut v: Vec<SavedLayout> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let file = e.file_name();
                let stem = file.to_str()?.strip_suffix(".json")?;
                let id: u64 = stem.parse().ok()?;
                if !(10_000_000_000_000..=99_999_999_999_999).contains(&id) || stem.len() != 14 {
                    return None;
                }
                let (boxes, rects) = self.box_count(&dir, stem)?;
                let name = names.get(stem).cloned().unwrap_or_default();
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
                let id = persist::backup_day(e.file_name().to_str()?)?;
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
        let dir = self.saved_dir();
        let reserved = match &self.settings_undo {
            Some(crate::app::SettingsUndo::Saved(path, _)) => Some(path),
            _ => None,
        };
        let id = unused_stamp(&dir, local_stamp(), reserved)?;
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
        if let Err(e) = write_names(&dir, &names) {
            log::warn!("rename saved layout {id}: {e}");
            let body = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SaveFailed).replace("{error}", &e.to_string());
            self.info_dialog(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SavedTitle), &body);
        }
        self.saved_changed();
    }

    pub fn delete_saved_layout(&mut self, id: u64) {
        let p = persist::layout_path(&self.saved_dir(), &id.to_string());
        // The confirmation bar offers Undo immediately. Never remove the
        // layout if we can't keep a copy, or undo an unrelated earlier action.
        self.settings_undo = None;
        match std::fs::read(&p).and_then(|bytes| std::fs::remove_file(&p).map(|_| bytes)) {
            Ok(bytes) => self.offer_settings_undo(crate::app::SettingsUndo::Saved(p, bytes)),
            Err(e) => {
                log::warn!("delete saved layout {id}: {e}");
                let body = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::DeleteLayoutFailed).replace("{error}", &e.to_string());
                self.info_dialog(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SavedTitle), &body);
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_saves_preserve_the_previous_layout_and_roll_over_midnight() {
        let dir = std::env::temp_dir().join(format!("dbx-same-second-{}-{}", std::process::id(), local_stamp()));
        std::fs::create_dir(&dir).unwrap();
        for stamp in [20261231235959_u64, 20270101000000] {
            std::fs::write(persist::layout_path(&dir, &stamp.to_string()), b"original").unwrap();
        }
        assert_eq!(unused_stamp(&dir, 20261231235959, None).unwrap(), 20270101000001);
        assert_eq!(unused_stamp(&dir, 20261231235958, None).unwrap(), 20261231235958);
        let reserved = persist::layout_path(&dir, "20261231235958");
        assert_eq!(unused_stamp(&dir, 20261231235958, Some(&reserved)).unwrap(), 20270101000001);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
