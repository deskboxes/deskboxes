use super::*;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

struct Fixture {
    root: PathBuf,
    dirs: [DirSpec; 2],
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("dbx-listing-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let dirs = [DirSpec { path: root.join("local"), source: Source::Fixture }, DirSpec { path: root.join("box"), source: Source::Folder }];
        for d in &dirs {
            fs::create_dir(&d.path).unwrap();
            fs::write(d.path.join("before.txt"), b"fixture").unwrap();
        }
        Self { root, dirs }
    }
    fn lock(&self, n: usize) -> fs::File {
        // Exclusive FILE_LIST_DIRECTORY against our private fixture only; the worker's real
        // FindFirstFileExW must fail with ERROR_SHARING_VIOLATION, not with "folder gone".
        let d = &self.dirs[n];
        let h = fs::OpenOptions::new().read(true).access_mode(1).share_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(&d.path).unwrap();
        assert_eq!(fs::read_dir(&d.path).unwrap_err().raw_os_error(), Some(32));
        assert_eq!(items::scan(std::slice::from_ref(d), filters()).1, vec![d.path.clone()]);
        h
    }
    fn key(&self, n: usize) -> HashSet<String> {
        [dir_key(&self.dirs[n].path.to_string_lossy())].into()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for d in &self.dirs {
            for name in ["before.txt", "after.txt"] {
                let _ = fs::remove_file(d.path.join(name));
            }
            let _ = fs::remove_dir(&d.path);
        }
        let _ = fs::remove_dir(&self.root);
    }
}
fn filters() -> Filters {
    Filters { show_hidden: true, show_super_hidden: true }
}

#[test]
fn unrelated_changes_do_not_relist_a_blocked_folder_box() {
    let f = Fixture::new();
    let t = Instant::now();
    let mut listings = Listings::default();
    let initial = listings.refresh(&f.dirs, filters(), false, &HashSet::new(), || t);
    assert_eq!((initial.listed_now, initial.entries.len(), initial.complete), (2, 2, true));

    let held = f.lock(1);
    let known = listings.refresh(&f.dirs, filters(), true, &f.key(1), || t);
    assert_eq!((known.listed_now, known.entries.len(), known.complete, known.away), (1, 2, true, false));
    fs::write(f.dirs[0].path.join("after.txt"), b"independent local change").unwrap();
    let n: usize = (1..=12).map(|i| {
        let scan = listings.refresh(&f.dirs, filters(), true, &f.key(0), || t + Duration::from_millis(i * 5));
        assert_eq!(scan.entries.len(), 3); // new local file + both originals, including the box
        scan.listed_now
    }).sum();
    println!("12 local notifications: {n} actual directory enumerations");
    assert_eq!(n, 12, "an unrelated local notification must not also enumerate the inaccessible box");
    drop(held);

    fs::write(f.dirs[1].path.join("after.txt"), b"folder back").unwrap();
    let restored = listings.refresh(&f.dirs, filters(), true, &f.key(1), || t + Duration::from_millis(100));
    assert_eq!((restored.listed_now, restored.entries.len()), (1, 4), "a notification for the box itself recovers it immediately");
}


#[test]
fn a_never_listed_folder_recovers_on_a_due_retry() {
    let f = Fixture::new();
    let t = Instant::now();
    let mut listings = Listings::default();
    let held = f.lock(1);
    let initial = listings.refresh(&f.dirs, filters(), false, &HashSet::new(), || t);
    assert_eq!((initial.listed_now, initial.entries.len(), initial.complete, initial.away), (2, 1, true, false));
    let local = |listings: &mut Listings, secs| listings.refresh(&f.dirs, filters(), true, &f.key(0), || t + Duration::from_secs(secs));
    assert_eq!(local(&mut listings, 1).listed_now, 1);
    assert_eq!(local(&mut listings, 2).listed_now, 2); // first retry still fails
    assert_eq!(local(&mut listings, 5).listed_now, 1);
    drop(held);
    let restored = local(&mut listings, 6);
    assert_eq!((restored.listed_now, restored.entries.len()), (2, 2));
    assert_eq!(local(&mut listings, 7).listed_now, 1); // healthy unrelated box is skipped
    let held = f.lock(1);
    assert_eq!(listings.refresh(&f.dirs, filters(), true, &f.key(1), || t + Duration::from_secs(8)).listed_now, 1);
    assert_eq!(local(&mut listings, 9).listed_now, 1);
    drop(held);
    assert_eq!(local(&mut listings, 10).listed_now, 2); // success reset the cooldown to two seconds
}

#[test]
fn a_full_scan_recovers_a_folder_without_waiting() {
    let f = Fixture::new();
    let t = Instant::now();
    let mut listings = Listings::default();
    let initial = listings.refresh(&f.dirs, filters(), false, &HashSet::new(), || t);
    assert_eq!((initial.listed_now, initial.entries.len()), (2, 2));
    let held = f.lock(1);
    assert_eq!(listings.refresh(&f.dirs, filters(), true, &f.key(1), || t).listed_now, 1);
    drop(held);
    fs::write(f.dirs[1].path.join("after.txt"), b"back before retry is due").unwrap();
    let restored = listings.refresh(&f.dirs, filters(), false, &HashSet::new(), || t + Duration::from_millis(100));
    assert_eq!((restored.listed_now, restored.entries.len()), (2, 3));
}

#[test]
fn failed_folder_backoff_is_bounded() {
    let f = Fixture::new();
    let t = Instant::now();
    let mut listings = Listings::default();
    let held = f.lock(1);
    assert_eq!(listings.refresh(&f.dirs, filters(), false, &HashSet::new(), || t).listed_now, 2);
    let mut secs = 0;
    for delay in [2, 4, 8, 16, 32, 60, 60] {
        secs += delay;
        let just_before = listings.refresh(&f.dirs, filters(), true, &f.key(0), || t + Duration::from_secs(secs) - Duration::from_millis(1));
        assert_eq!(just_before.listed_now, 1);
        let due = listings.refresh(&f.dirs, filters(), true, &f.key(0), || t + Duration::from_secs(secs));
        assert_eq!(due.listed_now, 2);
        assert_eq!((due.entries.len(), due.complete, due.away), (1, true, false));
    }
    drop(held);
}

#[test]
fn a_desktop_away_still_retries_immediately_and_keeps_its_entries() {
    let f = Fixture::new();
    let t = Instant::now();
    let mut listings = Listings::default();
    let held = f.lock(0);
    let missing = listings.refresh(&f.dirs, filters(), false, &HashSet::new(), || t);
    assert_eq!((missing.listed_now, missing.entries.len(), missing.complete, missing.away), (2, 1, false, true));
    let again = listings.refresh(&f.dirs, filters(), true, &HashSet::new(), || t);
    assert_eq!((again.listed_now, again.entries.len(), again.complete, again.away), (1, 1, false, true));
    drop(held);
    let restored = listings.refresh(&f.dirs, filters(), true, &HashSet::new(), || t);
    assert_eq!((restored.listed_now, restored.entries.len(), restored.complete, restored.away), (1, 2, true, false));
    let held = f.lock(0);
    let known = listings.refresh(&f.dirs, filters(), true, &f.key(0), || t);
    assert_eq!((known.listed_now, known.entries.len(), known.complete, known.away), (1, 2, true, true));
    drop(held);
    let restored = listings.refresh(&f.dirs, filters(), true, &HashSet::new(), || t);
    assert_eq!((restored.listed_now, restored.entries.len(), restored.complete, restored.away), (1, 2, true, false));
}
