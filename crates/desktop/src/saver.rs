//! One thread writes the layout and the icon snapshot, in the order they were made: the UI thread
//! hands over what to write (the layout copied, the snapshot's icons shared, not copied) and goes
//! on. A newer layout or snapshot waiting replaces an older one still waiting (only the newest is
//! written), and one writer means an older one can never be written over a newer one. Each write
//! is atomic (`persist::write_atomic`); the day's layout backup is made before the layout is
//! written over; `flush` waits for all of it (on quitting).

use deskboxes_core::model::MonitorLayout;
use deskboxes_core::persist;
use deskboxes_core::snapshot::SnapshotParts;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How the active layout was opened. A fallback is not the previous user's layout.
#[derive(Debug)]
pub enum LayoutAccess {
    Normal,
    Fallback(Option<PathBuf>),
}

impl LayoutAccess {
    pub fn from_read(path: &std::path::Path, read: Result<Option<MonitorLayout>, String>) -> (MonitorLayout, Self) {
        match read {
            Ok(m) => (m.unwrap_or_default(), Self::Normal),
            Err(err) => {
                let kept = persist::keep_unreadable(path);
                log::warn!("layout {} unreadable ({err}); recovery copy: {kept:?}", path.display());
                (MonitorLayout::default(), Self::Fallback(kept))
            }
        }
    }

    pub fn writable(&self) -> bool {
        !matches!(self, Self::Fallback(None))
    }

    pub fn queue(&self, job: LayoutJob) {
        if self.writable() {
            layout(job);
        }
    }
}

pub struct LayoutJob {
    pub layouts: PathBuf,
    pub backups: PathBuf,
    pub topology: String,
    pub layout: MonitorLayout,
}

pub struct SnapshotJob {
    pub path: PathBuf,
    pub snap: SnapshotParts,
}

struct Queue {
    layout: Option<LayoutJob>,
    snapshot: Option<SnapshotJob>,
    failed_layout: Option<(LayoutJob, String)>,
    failed_snapshot: Option<(SnapshotJob, String)>,
    /// The writer is writing what it took.
    busy: bool,
    started: bool,
    /// What each layout file was last written with (a save of the same layout writes nothing).
    written: Vec<(PathBuf, Vec<u8>)>,
}

static Q: Mutex<Queue> = Mutex::new(Queue { layout: None, snapshot: None, failed_layout: None, failed_snapshot: None, busy: false, started: false, written: Vec::new() });
/// Work handed over, or the writer gone idle.
static CV: Condvar = Condvar::new();

fn lock() -> MutexGuard<'static, Queue> {
    Q.lock().unwrap_or_else(|p| p.into_inner())
}

/// Write this layout (after any older one waiting, which it replaces).
pub fn layout(job: LayoutJob) {
    hand_over(|q| { q.failed_layout = None; q.layout = Some(job); });
}

/// Write this snapshot (after any older one waiting, which it replaces).
pub fn snapshot(job: SnapshotJob) {
    hand_over(|q| { q.failed_snapshot = None; q.snapshot = Some(job); });
}

fn hand_over(f: impl FnOnce(&mut Queue)) {
    let mut q = lock();
    f(&mut q);
    start_writer(q);
}

fn start_writer(mut q: MutexGuard<'static, Queue>) {
    if !q.started && !q.busy {
        q.started = true;
        if let Err(e) = std::thread::Builder::new().name("saver".into()).spawn(run) {
            // The caller is the single writer until all work handed over during this fallback drains.
            log::warn!("saver: no thread: {e}");
            q.started = false;
            while q.layout.is_some() || q.snapshot.is_some() {
                q.busy = true;
                let jobs = (q.layout.take(), q.snapshot.take());
                drop(q);
                write(jobs.0, jobs.1);
                q = lock();
            }
            q.busy = false;
        }
    }
    CV.notify_all();
}

fn run() {
    loop {
        let mut q = lock();
        while q.layout.is_none() && q.snapshot.is_none() {
            q.busy = false;
            CV.notify_all();
            q = CV.wait(q).unwrap_or_else(|p| p.into_inner());
        }
        q.busy = true;
        let jobs = (q.layout.take(), q.snapshot.take());
        drop(q);
        write(jobs.0, jobs.1);
    }
}

fn write(l: Option<LayoutJob>, s: Option<SnapshotJob>) {
    if let Some(j) = l {
        if let Err(e) = write_layout(&j) {
            log::warn!("save layout: {e}");
            let mut q = lock();
            if q.layout.is_none() { q.failed_layout = Some((j, e.to_string())); }
        }
    }
    if let Some(j) = s {
        if let Err(e) = persist::write_atomic(&j.path, &j.snap.encode()) {
            log::warn!("save snapshot: {e}");
            let mut q = lock();
            if q.snapshot.is_none() { q.failed_snapshot = Some((j, e.to_string())); }
        }
    }
}

fn write_layout(j: &LayoutJob) -> std::io::Result<()> {
    let path = persist::layout_path(&j.layouts, &j.topology);
    let bytes = persist::try_layout_bytes(&j.topology, &j.layout).map_err(std::io::Error::other)?;
    if !lock().written.iter().any(|(p, b)| *p == path && *b == bytes) {
        let _ = persist::backup_layouts_daily(&j.layouts, &j.backups);
        persist::write_atomic(&path, &bytes)?;
        let mut q = lock();
        q.written.retain(|(p, _)| *p != path);
        q.written.push((path, bytes));
    }
    Ok(())
}

/// Retry dormant failures once. A persistent error never spins the worker or counts as a save.
pub fn flush_result(limit: Duration) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let until = Instant::now() + limit;
    let mut q = lock();
    if let Some((j, _)) = q.failed_layout.take() { q.layout = Some(j); }
    if let Some((j, _)) = q.failed_snapshot.take() { q.snapshot = Some(j); }
    if q.layout.is_some() || q.snapshot.is_some() {
        start_writer(q);
        q = lock();
    }
    while q.busy || q.layout.is_some() || q.snapshot.is_some() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        q = CV.wait_timeout(q, left).unwrap_or_else(|p| p.into_inner()).0;
    }
    if let Some((_, e)) = &q.failed_layout { return Err(Error::other(format!("layout: {e}"))); }
    if let Some((_, e)) = &q.failed_snapshot { return Err(Error::other(format!("snapshot: {e}"))); }
    Ok(())
}

#[cfg(test)]
fn flush(limit: Duration) -> bool { flush_result(limit).is_ok() }

/// A layout file was written by someone else (an import): the next save writes it, same or not.
pub fn forget_written() {
    lock().written.clear();
}

#[cfg(test)]
mod audit_tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use deskboxes_core::model::Widget;
    use std::path::Path;

    // This module exercises the process-wide writer exactly as the app does.
    static SERIAL: Mutex<()> = Mutex::new(());
    fn job(root: &Path, id: u32) -> LayoutJob {
        let widget = Widget { id, ..Default::default() };
        LayoutJob { layouts: root.join("layouts"), backups: root.join("backups"), topology: "desktop".into(), layout: MonitorLayout { widgets: vec![widget], ..Default::default() } }
    }

    #[test]
    fn audit_locked_startup_preserves_layout_newer_than_daily_backup() {
        let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("dbx-audit-startup-{}", std::process::id()));
        let mut current = job(&dir, 17);
        let layouts = current.layouts.clone();
        let path = persist::layout_path(&layouts, "desktop");
        persist::save_layout(&layouts, "desktop", &job(&dir, 11).layout).unwrap();
        persist::backup_layouts_daily(&layouts, &current.backups).unwrap();
        persist::save_layout(&layouts, "desktop", &current.layout).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let read = persist::load_layout_checked(&layouts, "desktop");
        assert!(read.is_err());
        let (fallback, access) = LayoutAccess::from_read(&path, read);
        assert!(matches!(access, LayoutAccess::Fallback(None)));
        drop(lock);
        current.layout = fallback;
        access.queue(current);
        assert!(flush(Duration::from_secs(3)));
        let saved = persist::load_layout(&layouts, "desktop").unwrap().widgets;
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(saved.first().map(|w| w.id), Some(17), "must not replace unseen latest layout");
    }

    #[test]
    fn audit_new_or_safely_preserved_layout_can_still_save() {
        let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("dbx-audit-startup-control-{}", std::process::id()));
        let layouts = root.join("layouts");
        let path = persist::layout_path(&layouts, "desktop");
        let (_, new) = LayoutAccess::from_read(&path, persist::load_layout_checked(&layouts, "desktop"));
        assert!(matches!(new, LayoutAccess::Normal));
        new.queue(job(&root, 11)); assert!(flush(Duration::from_secs(3)));
        assert_eq!(persist::load_layout(&layouts,"desktop").unwrap().widgets[0].id, 11);
        std::fs::write(&path, b"future schema fixture").unwrap();
        let (_, protected) = LayoutAccess::from_read(&path, persist::load_layout_checked(&layouts, "desktop"));
        let LayoutAccess::Fallback(Some(ref copy)) = protected else { panic!("missing recovery copy") };
        assert_eq!(std::fs::read(copy).unwrap(), b"future schema fixture");
        protected.queue(job(&root, 17)); assert!(flush(Duration::from_secs(3)));
        assert_eq!(persist::load_layout(&layouts,"desktop").unwrap().widgets[0].id, 17);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn audit_snapshot_failure_is_retained_and_superseded_by_newer_snapshot() {
        let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("dbx-audit-snapshot-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("parent"), b"keep").unwrap();
        let path = root.join("parent").join("snapshot.bin");
        snapshot(SnapshotJob { path: path.clone(), snap: SnapshotParts { source_id: "old".into(), ..Default::default() } });
        assert!(flush_result(Duration::from_secs(3)).unwrap_err().to_string().contains("snapshot"));
        std::fs::remove_file(root.join("parent")).unwrap();
        let newer = SnapshotParts { source_id: "new".into(), ..Default::default() };
        let want = newer.encode();
        snapshot(SnapshotJob { path: path.clone(), snap: newer });
        assert!(flush(Duration::from_secs(3)));
        assert_eq!(std::fs::read(path).unwrap(), want);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn audit_unwritten_save_is_not_acknowledged_and_can_retry() {
        let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("dbx-audit-saver-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("layouts"), b"not a directory").unwrap();
        layout(job(&dir, 17));
        let falsely_acknowledged = flush(Duration::from_secs(3));
        assert_eq!(std::fs::read(dir.join("layouts")).unwrap(), b"not a directory");
        std::fs::remove_file(dir.join("layouts")).unwrap();
        let retry_ok = flush(Duration::from_secs(3));
        let id = persist::load_layout(&dir.join("layouts"), "desktop").and_then(|l| l.widgets.first().map(|w| w.id));
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!((falsely_acknowledged, retry_ok, id), (false, true, Some(17)));
    }
}
