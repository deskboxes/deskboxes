//! Folder watchers share one I/O completion port and one thread. Each notification asks the
//! consumer to rescan, so there is no need to parse the individual change records.

use crate::pcw;
use std::cell::{Cell, UnsafeCell};
use std::collections::{HashMap, VecDeque};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::Win32::System::Threading::INFINITE;

type OnChange = Box<dyn Fn() + Send>;

enum Command {
    Add(usize, PathBuf, OnChange),
    Remove(usize),
    /// A watch that ended unexpectedly, opened again (its try).
    Retry(usize, PathBuf, OnChange, u32),
}

/// Tries for a watch that keeps ending 2, 4, 8, ... s apart; after them, one every five minutes
/// (a network drive that comes back in the afternoon).
const RETRIES: u32 = 6;

/// Open `dir` again after a pause, unless the watch is removed meanwhile (`retrying`).
fn retry_later(id: usize, dir: PathBuf, on_change: OnChange, attempt: u32) {
    let wait = std::time::Duration::from_secs(if attempt < RETRIES { 2u64 << attempt } else { 300 });
    if attempt <= RETRIES {
        log::info!("watch {}: trying again in {} s{}", dir.display(), wait.as_secs(), if attempt == RETRIES { ", and so on" } else { "" });
    }
    let r = std::thread::Builder::new().name("fs-watch-retry".into()).spawn(move || {
        std::thread::sleep(wait);
        if let Some(d) = DISPATCH.as_ref() {
            d.send(Command::Retry(id, dir, on_change, attempt + 1));
        }
    });
    if let Err(e) = r {
        log::warn!("watch retry: {e}");
    }
}

struct Dispatcher {
    port: OwnedHandle,
    commands: Mutex<VecDeque<Command>>,
}

static DISPATCH: LazyLock<Option<Arc<Dispatcher>>> = LazyLock::new(|| match Dispatcher::start() {
    Ok(service) => Some(service),
    Err(e) => {
        log::warn!("folder watches unavailable: {e}");
        None
    }
});
static NEXT: AtomicUsize = AtomicUsize::new(1);

impl Dispatcher {
    fn start() -> std::io::Result<Arc<Self>> {
        let handle = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, None, 0, 1) }.map_err(std::io::Error::other)?;
        let service = Arc::new(Self {
            port: unsafe { OwnedHandle::from_raw_handle(handle.0) },
            commands: Mutex::new(VecDeque::new()),
        });
        let worker = service.clone();
        std::thread::Builder::new().name("fs-watch".into()).spawn(move || worker.run())?;
        Ok(service)
    }

    fn send(&self, command: Command) -> bool {
        let mut commands = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        if commands.is_empty() {
            if let Err(e) = unsafe { PostQueuedCompletionStatus(HANDLE(self.port.as_raw_handle()), 0, 0, None) } {
                log::warn!("folder watch command: {e}");
                return false;
            }
        }
        commands.push_back(command);
        true
    }

    fn run(&self) {
        let port = HANDLE(self.port.as_raw_handle());
        let mut active = HashMap::<usize, Box<Pending>>::new();
        // Watches waiting to be opened again (removed meanwhile: not opened).
        let mut retrying = std::collections::HashSet::<usize>::new();
        // (Ended unexpectedly: taken out and tried again later.)
        let end = |active: &mut HashMap<usize, Box<Pending>>, retrying: &mut std::collections::HashSet<usize>, id: usize, attempt: u32| {
            if let Some(w) = active.remove(&id) {
                let Pending { dir, on_change, .. } = *w;
                retrying.insert(id);
                retry_later(id, dir, on_change, attempt);
            }
        };
        let mut tries = HashMap::<usize, u32>::new();
        loop {
            let (mut bytes, mut key, mut ov) = (0, 0, std::ptr::null_mut());
            let result = unsafe { GetQueuedCompletionStatus(port, &mut bytes, &mut key, &mut ov, INFINITE) };
            if ov.is_null() {
                if let Err(e) = result {
                    log::warn!("folder watch port: {e}");
                    for watch in active.values() {
                        watch.cancel();
                        // The operation may still own the memory even if the port has failed.
                        let _ = unsafe { GetOverlappedResult(watch.file(), watch.ov.get(), &mut bytes, true) };
                    }
                    break;
                }
                let commands = std::mem::take(&mut *self.commands.lock().unwrap_or_else(|e| e.into_inner()));
                for command in commands {
                    match command {
                        Command::Retry(id, dir, on_change, attempt) => {
                            if !retrying.remove(&id) {
                                continue;
                            }
                            tries.insert(id, attempt);
                            match Pending::open(port, id, &dir, on_change) {
                                Ok(watch) => {
                                    let watch = active.entry(id).or_insert_with(|| Box::new(watch));
                                    if let Err(e) = watch.read(port, id) {
                                        log::warn!("watch {}: {e}", dir.display());
                                        end(&mut active, &mut retrying, id, attempt);
                                    } else {
                                        log::info!("watch {}: watching again", dir.display());
                                        // (What changed meanwhile went unseen.)
                                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (watch.on_change)()));
                                    }
                                }
                                // (The folder not there for now: later.)
                                Err((e, on_change)) => {
                                    if attempt <= RETRIES {
                                        log::warn!("watch {}: {e}", dir.display());
                                    }
                                    retrying.insert(id);
                                    retry_later(id, dir, on_change, attempt);
                                }
                            }
                        }
                        Command::Add(id, dir, on_change) => match Pending::open(port, id, &dir, on_change) {
                            Ok(watch) => {
                                let watch = active.entry(id).or_insert_with(|| Box::new(watch));
                                if let Err(e) = watch.read(port, id) {
                                    log::warn!("watch {}: {e}", dir.display());
                                    end(&mut active, &mut retrying, id, 0);
                                }
                            }
                            // (Not there yet: a drive that connects after sign-in.)
                            Err((e, on_change)) => {
                                log::warn!("watch {}: {e}", dir.display());
                                retrying.insert(id);
                                retry_later(id, dir, on_change, 0);
                            }
                        },
                        Command::Remove(id) => {
                            retrying.remove(&id);
                            tries.remove(&id);
                            if let Some(watch) = active.get(&id) {
                                watch.cancel();
                            }
                        }
                    }
                }
                continue;
            }

            let Some(watch) = active.get(&key) else { continue };
            if watch.stopping.get() {
                active.remove(&key);
                continue;
            }
            if let Err(e) = result {
                if e.code() != ERROR_NOTIFY_ENUM_DIR.to_hresult() {
                    log::warn!("watch {} ended: {e}", watch.dir.display());
                    let attempt = tries.get(&key).copied().unwrap_or(0);
                    end(&mut active, &mut retrying, key, attempt);
                    continue;
                }
            }
            // (Working: a later failure starts its tries afresh.)
            tries.remove(&key);
            // A buffer overflow also requires a scan. The notification buffer is deliberately
            // small, since the callback just asks the desktop to list the directory again.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (watch.on_change)())).is_err() {
                log::warn!("watch {} ended: callback panicked", watch.dir.display());
                active.remove(&key);
                continue;
            }
            if let Err(e) = watch.read(port, key) {
                log::warn!("watch {} ended: {e}", watch.dir.display());
                end(&mut active, &mut retrying, key, 0);
            }
        }
    }
}

/// Boxed before issuing I/O. Only Windows touches the two cells until the completion is dequeued.
struct Pending {
    dir: PathBuf,
    file: OwnedHandle,
    ov: UnsafeCell<OVERLAPPED>,
    buf: UnsafeCell<[u32; 1024]>,
    on_change: OnChange,
    stopping: Cell<bool>,
}

impl Pending {
    /// (Failing, the callback comes back with the error, for another try.)
    fn open(port: HANDLE, id: usize, dir: &Path, on_change: OnChange) -> Result<Self, (windows::core::Error, OnChange)> {
        unsafe {
            let path = HSTRING::from(dir.as_os_str());
            let file = match CreateFileW(pcw(&path), FILE_LIST_DIRECTORY.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, None) {
                Ok(f) => f,
                Err(e) => return Err((e, on_change)),
            };
            let file = OwnedHandle::from_raw_handle(file.0);
            if let Err(e) = CreateIoCompletionPort(HANDLE(file.as_raw_handle()), Some(port), id, 0) {
                return Err((e, on_change));
            }
            Ok(Self {
                dir: dir.to_owned(),
                file,
                ov: UnsafeCell::new(OVERLAPPED::default()),
                buf: UnsafeCell::new([0; 1024]),
                on_change,
                stopping: Cell::new(false),
            })
        }
    }

    fn file(&self) -> HANDLE {
        HANDLE(self.file.as_raw_handle())
    }

    /// The previous read, if any, has finished and its completion has been consumed.
    fn read(&self, port: HANDLE, id: usize) -> windows::core::Result<()> {
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_ATTRIBUTES |
            FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        unsafe {
            self.ov.get().write(OVERLAPPED::default());
            match ReadDirectoryChangesW(self.file(), self.buf.get().cast(), 4096, false, filter, None, Some(self.ov.get()), None) {
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => Ok(()),
                Err(e) if e.code() == ERROR_NOTIFY_ENUM_DIR.to_hresult() => {
                    // This overflow did not queue a read. Process it like a zero-byte completion.
                    PostQueuedCompletionStatus(port, 0, id, Some(self.ov.get()))
                }
                result => result,
            }
        }
    }

    fn cancel(&self) {
        if !self.stopping.replace(true) {
            // An already-completed read may still have a packet waiting in the port. In either
            // case the dispatcher keeps this object until that packet has been dequeued.
            let _ = unsafe { CancelIoEx(self.file(), Some(self.ov.get())) };
        }
    }
}

fn add(dir: PathBuf, on_change: OnChange) -> Option<usize> {
    let service = DISPATCH.as_ref()?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    service.send(Command::Add(id, dir, on_change)).then_some(id)
}

/// An active watch. Dropping it requests cancellation of its outstanding read.
pub struct Watch(Option<usize>);

impl Watch {
    pub fn cancel(&self) {
        if let (Some(id), Some(service)) = (self.0, DISPATCH.as_ref()) {
            service.send(Command::Remove(id));
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub fn watch_one(dir: PathBuf, on_change: impl Fn() + Send + 'static) -> Watch {
    Watch(add(dir, Box::new(on_change)))
}

/// The desktop folders are watched for the lifetime of the process.
pub fn watch(dirs: Vec<PathBuf>, on_change: impl Fn(&Path) + Send + Sync + Clone + 'static) {
    for dir in dirs {
        let cb = on_change.clone();
        let watched = dir.clone();
        add(dir, Box::new(move || cb(&watched)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, SystemTime};

    #[test]
    fn a_folder_that_comes_later_is_watched() {
        let dir = std::env::temp_dir().join(format!("dbx-watch-late-{}", std::process::id()));
        let (tx, rx) = std::sync::mpsc::channel();
        let watch = watch_one(dir.clone(), move || { let _ = tx.send(()); });
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        std::fs::create_dir(&dir).unwrap();
        // (Tried again after 2 s, and told of at once: something may be in it.)
        let seen = rx.recv_timeout(Duration::from_secs(10)).is_ok();
        drop(watch);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(seen);
    }

    #[test]
    fn dispatches_several_folders_and_cancels_one_independently() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("dbx-watch-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let paths = ["first", "second", "barrier"].map(|name| root.join(name));
        for dir in &paths {
            std::fs::create_dir(dir).unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let add_watch = |i: usize| {
            let tx = tx.clone();
            watch_one(paths[i].clone(), move || { let _ = tx.send(i); })
        };
        let first = add_watch(0);
        let second = add_watch(1);
        let touch = |i: usize| {
            std::fs::write(paths[i].join("probe.txt"), b"change").unwrap();
        };
        let seen = |want: &[usize]| {
            let until = Instant::now() + Duration::from_secs(3);
            let mut got = [false; 3];
            while Instant::now() < until {
                for &i in want {
                    if !got[i] {
                        touch(i);
                    }
                }
                if let Ok(i) = rx.recv_timeout(Duration::from_millis(40)) {
                    got[i] = true;
                }
                if want.iter().all(|&i| got[i]) {
                    break;
                }
            }
            got
        };
        let both_changed = seen(&[0, 1]);
        drop(first);
        let barrier = add_watch(2);
        let newer_watch_started = seen(&[2])[2];
        while rx.try_recv().is_ok() {}
        touch(0);
        let after_cancel = seen(&[1]);
        let cancelled_notified = after_cancel[0] || rx.try_iter().any(|i| i == 0);
        drop(barrier);
        drop(second);
        for dir in &paths {
            let _ = std::fs::remove_file(dir.join("probe.txt"));
            let _ = std::fs::remove_dir(dir);
        }
        let _ = std::fs::remove_dir(root);

        assert!(both_changed[0] && both_changed[1]);
        assert!(newer_watch_started);
        assert!(after_cancel[1]);
        assert!(!cancelled_notified);
    }
}
