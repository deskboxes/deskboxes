//! Atomic, versioned persistence (docs/ARCHITECTURE.md §8). Files live under the user's
//! %APPDATA% / %LOCALAPPDATA% folders, never in a Desktop folder.

use crate::model::{Layout, MonitorLayout, Settings, LAYOUT_SCHEMA};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Write `bytes` to `path` atomically: temp file, flush to disk, rename over the old file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!("{name}.{}.{}.tmp", std::process::id(), seq));
    let r = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path) // MoveFileExW(MOVEFILE_REPLACE_EXISTING) on Windows
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Removes what `write_atomic` (and the wallpaper's cache) left in `dirs` when the process ended in
/// the middle of it, as at a shutdown: `<name>.<process>.<number>.tmp`, not touched for an hour.
/// Returns how many.
pub fn sweep_tmp(dirs: &[&Path]) -> usize {
    let ours = |name: &str| {
        let mut p = name.rsplit('.');
        let number = |s: Option<&str>| s.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
        p.next() == Some("tmp") && number(p.next()) && number(p.next()) && p.next().is_some()
    };
    let old = |e: &std::fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a.as_secs() >= 3600));
    let files = dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten();
    files.filter(|e| e.file_name().to_str().is_some_and(ours) && old(e)).filter(|e| std::fs::remove_file(e.path()).is_ok()).count()
}

/// A file that is there but cannot be read as this version reads it (damaged, or written by a
/// newer version) is copied aside before the defaults used instead are ever saved over it:
/// `<name>.unreadable-<unix time>.bak` next to it. Returns where it went.
pub fn keep_unreadable(path: &Path) -> Option<PathBuf> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let name = path.file_name()?.to_string_lossy().into_owned();
    let to = path.with_file_name(format!("{name}.unreadable-{secs}.bak"));
    std::fs::copy(path, &to).ok()?;
    Some(to)
}

/// Settings were there but could not be read at all (held by another program): kept aside before
/// the first save writes the defaults used instead over them.
static SETTINGS_UNREAD: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

pub fn load_settings(path: &Path) -> Settings {
    // A file another program holds for a moment (a scanner, a backup) is read again before the
    // defaults are taken: they would be saved over the user's settings.
    let mut read = std::fs::read(path);
    for _ in 0..10 {
        match &read {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                std::thread::sleep(std::time::Duration::from_millis(50));
                read = std::fs::read(path);
            }
            _ => break,
        }
    }
    let mut s: Settings = match read {
        Ok(b) => match crate::tidy::settings(&b) {
            Some((s, true)) => s,
            some => {
                keep_unreadable(path);
                some.map(|(s, _)| s).unwrap_or_default()
            }
        },
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                *SETTINGS_UNREAD.lock().unwrap_or_else(|p| p.into_inner()) = Some(path.to_path_buf());
            }
            Settings::default()
        }
    };
    if s.icons.fx_v < 2 {
        s.icons.tint_strength = 1.0;
        s.icons.fx_v = 2;
    }
    s.windows_look();
    s.telemetry.tidy();
    s
}

pub fn save_settings(path: &Path, s: &Settings) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(s).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut unread = SETTINGS_UNREAD.lock().unwrap_or_else(|p| p.into_inner());
    if unread.as_deref() == Some(path) {
        // (Still held: not written over; the save is tried again.)
        if path.exists() && keep_unreadable(path).is_none() {
            return Err(std::io::Error::other("the settings file could not be read or copied aside"));
        }
        *unread = None;
    }
    write_atomic(path, &bytes)
}

pub fn layout_path(dir: &Path, topology: &str) -> PathBuf {
    dir.join(format!("{topology}.json"))
}

/// Load the layout for a topology; None when there is none or it cannot be read.
pub fn load_layout(dir: &Path, topology: &str) -> Option<MonitorLayout> {
    load_layout_checked(dir, topology).ok().flatten()
}

/// Load the layout for a topology: Ok(None) there is none yet; Err when there is one this
/// version cannot read (damaged, or an unknown schema: not guessed at).
pub fn load_layout_checked(dir: &Path, topology: &str) -> Result<Option<MonitorLayout>, String> {
    let b = match std::fs::read(layout_path(dir, topology)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    read_layout(&b).map(Some)
}

/// A layout file's contents, read.
pub fn read_layout(b: &[u8]) -> Result<MonitorLayout, String> {
    // Escaped JSON names can also spell "widget" in a layout supplied by another tool.
    let l: Layout = if b.windows(8).any(|w| w == b"\"widget\"") || b.windows(2).any(|w| w == br"\u") {
        let mut v: serde_json::Value = serde_json::from_slice(b).map_err(|e| e.to_string())?;
        if let Some(m) = v.get_mut("monitor") {
            widgets_out_of_boxes(m);
        }
        serde_json::from_value(v).map_err(|e| e.to_string())?
    } else {
        serde_json::from_slice(b).map_err(|e| e.to_string())?
    };
    if l.schema != LAYOUT_SCHEMA {
        return Err(format!("schema {} (this version reads {LAYOUT_SCHEMA})", l.schema));
    }
    let mut m = l.monitor;
    for b in &mut m.boxes {
        b.own_folders();
    }
    for c in m.parked.values_mut() {
        for b in &mut std::sync::Arc::make_mut(c).boxes {
            b.own_folders();
        }
    }
    m.windows_look();
    m.tidy();
    Ok(m)
}

/// Deskboxes 0.1.9's test builds kept a widget as a box with a `widget` field: each such box
/// (on every page) becomes a widget where the box was, keeping its place, city, folder or
/// symbols. Nothing else changes.
fn widgets_out_of_boxes(m: &mut serde_json::Value) {
    use serde_json::{json, Value};
    let convert = |c: &mut Value| {
        let Some(boxes) = c.get_mut("boxes").and_then(|b| b.as_array_mut()) else { return };
        let (old, keep): (Vec<Value>, Vec<Value>) = std::mem::take(boxes).into_iter().partition(|b| b.get("widget").map(|w| w.is_object()).unwrap_or(false));
        *boxes = keep;
        if old.is_empty() {
            return;
        }
        let mut made: Vec<Value> = c.get("widgets").and_then(|w| w.as_array()).cloned().unwrap_or_default();
        for b in old {
            let w = &b["widget"];
            let kind = w["kind"].as_str().unwrap_or("clock").to_string();
            let mut opts = serde_json::Map::new();
            for (from, to) in [("place", "place"), ("lat", "lat"), ("lon", "lon"), ("folder", "folder"), ("tickers", "symbols"), ("city", "city"), ("tz", "tz")] {
                if let Some(s) = w["opts"][from].as_str().filter(|s| !s.is_empty()) {
                    opts.insert(to.into(), json!(s));
                }
            }
            made.push(json!({ "id": b["id"], "kind": kind, "rect": b["rect"], "opts": opts }));
        }
        c["widgets"] = Value::Array(made);
    };
    if !m.is_object() {
        return;
    }
    convert(m);
    if let Some(p) = m.get_mut("parked").and_then(|p| p.as_object_mut()) {
        for c in p.values_mut() {
            convert(c);
        }
    }
}

pub fn save_layout(dir: &Path, topology: &str, m: &MonitorLayout) -> std::io::Result<()> {
    write_atomic(&layout_path(dir, topology), &try_layout_bytes(topology, m)?)
}

/// Fallible serialization of a layout file (never silently writes an empty file on error).
pub fn try_layout_bytes(topology: &str, m: &MonitorLayout) -> std::io::Result<Vec<u8>> {
    #[derive(serde::Serialize)]
    struct LayoutRef<'a> {
        schema: u32,
        topology: &'a str,
        monitor: &'a MonitorLayout,
    }
    serde_json::to_vec_pretty(&LayoutRef { schema: LAYOUT_SCHEMA, topology, monitor: m })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// A layout file's contents (as `Layout` writes them, without copying the layout).
pub fn layout_bytes(topology: &str, m: &MonitorLayout) -> Vec<u8> {
    try_layout_bytes(topology, m).unwrap_or_default()
}

/// Civil date (UTC) from days since 1970-01-01 (H. Hinnant's algorithm).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn today() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Only canonical YYYY-MM-DD folders belong to daily backup retention.
pub fn backup_day(name: &str) -> Option<u64> {
    let b = name.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !b.iter().enumerate().all(|(i, c)| matches!(i, 4 | 7) || c.is_ascii_digit()) {
        return None;
    }
    let y: i32 = name[..4].parse().ok()?;
    let m: u32 = name[5..7].parse().ok()?;
    let d: u32 = name[8..].parse().ok()?;
    if y == 0 || !(1..=12).contains(&m) || !(1..=crate::cal::days_in_month(y, m)).contains(&d) {
        return None;
    }
    Some(y as u64 * 10_000 + m as u64 * 100 + d as u64)
}

/// First change of each day: copy the current layout files to backups/YYYY-MM-DD/ and keep the
/// newest 7 days. The copies are made in a folder of their own and only become the day's backup
/// when every one went through (a failed attempt is tried again at the next save); older days
/// are only let go after that.
pub fn backup_layouts_daily(layouts: &Path, backups: &Path) -> std::io::Result<bool> {
    let day = backups.join(today());
    if day.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(backups)?;
    let part = day.with_extension("part");
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part)?;
    let mut any = false;
    let copied = (|| -> std::io::Result<()> {
        match std::fs::read_dir(layouts) {
            Ok(rd) => {
                for e in rd {
                    let e = e?;
                    if e.path().extension().map(|x| x == "json").unwrap_or(false) {
                        std::fs::copy(e.path(), part.join(e.file_name()))?;
                        any = true;
                    }
                }
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    })();
    // A first run has no layout yet. Leave today's slot available for the
    // next save and don't retire a usable backup in exchange for an empty one.
    if copied.is_ok() && !any {
        std::fs::remove_dir(&part)?;
        return Ok(false);
    }
    if let Err(e) = copied.and_then(|_| std::fs::rename(&part, &day)) {
        let _ = std::fs::remove_dir_all(&part);
        return Err(e);
    }
    // Only finished days count (a `.part` folder left by a crash goes too).
    let mut days: Vec<PathBuf> = vec![];
    for e in std::fs::read_dir(backups)?.flatten() {
        let p = e.path();
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        if name.strip_suffix(".part").and_then(backup_day).is_some() {
            let _ = std::fs::remove_dir_all(&p);
        } else if backup_day(name).is_some() {
            days.push(p);
        }
    }
    days.sort();
    while days.len() > 7 {
        let _ = std::fs::remove_dir_all(days.remove(0));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_half_written_files_are_swept() {
        let dir = std::env::temp_dir().join(format!("dbx-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        let make = |name: &str, aged: bool| {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            if aged {
                f.set_modified(old).unwrap();
            }
        };
        for n in ["snapshot.bin.12164.3.tmp", "wallpaper.cache.7.0.tmp", "desktop.json", "my.notes.tmp", "a.b.3.tmp", "12.3.tmp"] {
            make(n, true);
        }
        make("settings.json.99.1.tmp", false);
        assert_eq!(sweep_tmp(&[&dir, &dir.join("none")]), 2);
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["12.3.tmp", "a.b.3.tmp", "desktop.json", "my.notes.tmp", "settings.json.99.1.tmp"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_material_from_a_newer_version_does_not_cost_the_layout() {
        let l = br#"{"schema":1,"topology":"desktop","monitor":{"boxes":[{"id":10,"rect":{"x":7.0,"y":2.0,"w":250.0,"h":250.0},"style":{"material":"Velvet","opacity":0.3},"tabs":[{"id":11,"title":"Fruit","items":[]}],"active_tab":0}],"loose":{}}}"#;
        let m = read_layout(l).unwrap();
        assert_eq!((m.boxes.len(), m.boxes[0].style.opacity), (1, 0.3));
    }

    #[test]
    fn backup_retention_only_counts_completed_days() {
        assert_eq!(backup_day("2024-02-29"), Some(20240229));
        for other in ["2025-02-29", "2024-13-01", "2024-04-31", "20240101", "2024-01-01.part", "ππ-01-01"] {
            assert_eq!(backup_day(other), None);
        }
        let root = std::env::temp_dir().join(format!("dbx-retention-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let layouts = root.join("layouts");
        let backups = root.join("backups");
        for day in 1..=7 {
            std::fs::create_dir_all(backups.join(format!("2000-01-{day:02}"))).unwrap();
        }
        for other in ["000-archive", "personal.part", "2000-02-31", "2000-02-02.part"] {
            std::fs::create_dir(backups.join(other)).unwrap();
        }
        assert!(!backup_layouts_daily(&layouts, &backups).unwrap());
        assert!(backups.join("2000-01-01").exists());
        save_layout(&layouts, "desktop", &MonitorLayout::default()).unwrap();
        assert!(backup_layouts_daily(&layouts, &backups).unwrap());
        assert!(load_layout(&backups.join(today()), "desktop").is_some());
        assert!(!backup_layouts_daily(&layouts, &backups).unwrap());
        for keep in ["000-archive", "personal.part", "2000-02-31", "2000-01-02"] {
            assert!(backups.join(keep).exists());
        }
        assert!(!backups.join("2000-01-01").exists());
        assert!(!backups.join("2000-02-02.part").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn layout_bytes_match_the_layout_file() {
        let mut m = MonitorLayout::default();
        m.loose.insert(crate::model::ItemKey("k".into()), crate::geom::Cell { col: 2, row: 3 });
        let l = Layout { schema: LAYOUT_SCHEMA, topology: "t".into(), monitor: m.clone() };
        assert_eq!(layout_bytes("t", &m), serde_json::to_vec_pretty(&l).unwrap());
    }
    #[test]
    fn no_usage_ping_unless_turned_on() {
        let dir = std::env::temp_dir().join(format!("dbx-core-ping-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        // New, and from a version without it: off, not asked.
        assert_eq!(load_settings(&p).telemetry, Default::default());
        std::fs::write(&p, br#"{ "schema": 1, "language": "pl" }"#).unwrap();
        let mut s = load_settings(&p);
        assert_eq!((s.telemetry.on, s.telemetry.asked, s.telemetry.id.as_str()), (false, false, ""));
        // No: asked, and nothing made.
        assert!(s.telemetry.set(false, || panic!("no ID without consent")));
        assert_eq!((s.telemetry.on, s.telemetry.asked, s.telemetry.id.as_str()), (false, true, ""));
        // Yes; the same ID as long as it stays on.
        assert!(s.telemetry.set(true, || "first-id".into()));
        assert!(!s.telemetry.set(true, || "other-id".into()));
        save_settings(&p, &s).unwrap();
        assert_eq!(load_settings(&p).telemetry.id, "first-id");
        // Off: the ID is gone from the file; on again: a new one.
        assert!(s.telemetry.set(false, || panic!("no ID without consent")));
        save_settings(&p, &s).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("first-id"));
        assert!(s.telemetry.set(true, || "second-id".into()));
        assert_eq!(s.telemetry.id, "second-id");
        // A file edited by hand: an ID without consent goes, and so does consent without an ID.
        std::fs::write(&p, br#"{ "telemetry": { "on": false, "asked": true, "id": "left" } }"#).unwrap();
        assert_eq!(load_settings(&p).telemetry.id, "");
        std::fs::write(&p, br#"{ "telemetry": { "on": true, "asked": true, "id": "" } }"#).unwrap();
        assert!(!load_settings(&p).telemetry.on);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn civil() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_776), (2026, 11, 19));
    }
    #[test]
    fn layout_roundtrip() {
        let dir = std::env::temp_dir().join(format!("dbx-core-test-{}", std::process::id()));
        let mut m = MonitorLayout::default();
        crate::layout::create_box(&mut m, crate::Rect::new(1.0, 2.0, 3.0, 4.0), "Pliki", Default::default());
        save_layout(&dir, "sig", &m).unwrap();
        assert_eq!(load_layout(&dir, "sig"), Some(m));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn widget_boxes_become_widgets() {
        let rect = serde_json::json!({ "x": 10.0, "y": 20.0, "w": 300.0, "h": 200.0 });
        let plain = serde_json::json!({ "id": 1, "rect": rect, "style": {}, "tabs": [], "active_tab": 0 });
        let mut clock = plain.clone();
        clock["id"] = 5.into();
        clock["widget"] = serde_json::json!({ "kind": "weather", "style": "bold", "opts": { "place": "Kraków", "lat": "50.06", "seconds": "1" } });
        let mut parked = clock.clone();
        parked["id"] = 7.into();
        parked["widget"]["kind"] = "photos".into();
        let mut m = serde_json::json!({ "boxes": [plain, clock], "loose": {}, "parked": { "3": { "boxes": [parked] } } });
        widgets_out_of_boxes(&mut m);
        let l: MonitorLayout = serde_json::from_value(m).unwrap();
        assert_eq!(l.boxes.len(), 1);
        assert_eq!(l.widgets.len(), 1);
        let w = &l.widgets[0];
        assert_eq!((w.id, w.kind.as_str(), w.rect.x, w.opt("place"), w.opt("lat"), w.opt("seconds")), (5, "weather", 10.0, "Kraków", "50.06", ""));
        let p = &l.parked[&3];
        assert!(p.boxes.is_empty());
        assert_eq!(p.widgets[0].kind, "photos");
    }
}
