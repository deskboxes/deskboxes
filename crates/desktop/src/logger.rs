//! Plain file logger: %LOCALAPPDATA%\Deskboxes\logs\deskboxes.log (one previous file kept),
//! milliseconds since process start on every line.
//!
//! The file is opened on a thread: at sign-in that takes a tenth of a second or more, and the
//! desktop must not wait for it. Lines from before are kept and written then.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct Out {
    file: Option<File>,
    /// Being opened: what is said until then.
    early: Option<Vec<u8>>,
    /// The file's size: the core runs for weeks, so it is started again past `ROLL` (the last
    /// one kept as deskboxes.1.log).
    size: u64,
    dir: std::path::PathBuf,
}

const ROLL: u64 = 2 << 20;

struct L {
    out: Mutex<Out>,
    opened: Condvar,
    t0: Instant,
}

impl L {
    fn out(&self) -> MutexGuard<'_, Out> {
        self.out.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn set(&self, file: Option<File>) {
        let mut o = self.out();
        o.size = file.as_ref().and_then(|f| f.metadata().ok()).map(|m| m.len()).unwrap_or(0);
        o.file = file;
        let early = o.early.take().unwrap_or_default();
        if let Some(f) = &mut o.file {
            let _ = f.write_all(&early);
        }
        self.opened.notify_all();
    }
}

impl log::Log for L {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        let line = format!("{:>9.1} {:<5} {}\n", self.t0.elapsed().as_secs_f64() * 1000.0, r.level(), r.args());
        let mut o = self.out();
        if let Some(early) = &mut o.early {
            early.extend_from_slice(line.as_bytes());
        } else if let Some(f) = &mut o.file {
            let _ = f.write_all(line.as_bytes());
            o.size += line.len() as u64;
            if o.size > ROLL {
                o.file = None;
                let file = open(&o.dir);
                o.size = file.as_ref().and_then(|f| f.metadata().ok()).map(|m| m.len()).unwrap_or(0);
                o.file = file;
            }
        }
    }
    fn flush(&self) {
        let until = Instant::now() + Duration::from_secs(5);
        let mut o = self.out();
        while o.early.is_some() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            o = self.opened.wait_timeout(o, left).map(|r| r.0).unwrap_or_else(|p| p.into_inner().0);
        }
        if let Some(f) = &o.file {
            let _ = f.sync_data();
        }
    }
}

fn open(dir: &Path) -> Option<File> {
    let _ = std::fs::create_dir_all(dir);
    let p = dir.join("deskboxes.log");
    if std::fs::metadata(&p).map(|m| m.len() > 1 << 20).unwrap_or(false) {
        let _ = std::fs::remove_file(dir.join("deskboxes.1.log"));
        let _ = std::fs::rename(&p, dir.join("deskboxes.1.log"));
    }
    std::fs::OpenOptions::new().create(true).append(true).open(&p).ok()
}

/// Log to `dir`; `now`: the file is open when this returns.
pub fn init(dir: &Path, t0: Instant, now: bool) {
    let l: &'static L = Box::leak(Box::new(L { out: Mutex::new(Out { file: None, early: Some(vec![]), size: 0, dir: dir.to_path_buf() }), opened: Condvar::new(), t0 }));
    if log::set_logger(l).is_err() {
        return;
    }
    log::set_max_level(log::LevelFilter::Info);
    let d = dir.to_path_buf();
    if now || std::thread::Builder::new().name("log".into()).spawn(move || l.set(open(&d))).is_err() {
        l.set(open(dir));
    }
}
