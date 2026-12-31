//! Screen time production-path regressions using fake samples and private scratch files.
//! No screenshots, real activity, WinEvent hooks, or user profile are accessed.

use super::*;
use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const TODAY: i64 = 20_800;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "deskboxes-screentime-audit-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("cannot create test fixture: {e}"),
            }
        }
    }

    fn file(&self) -> PathBuf { self.0.join("screentime.json") }

    fn seed(&self) {
        let saved = History::from([
            (date(TODAY), Apps::from([("app-a.exe".into(), app("A", 12_345))])),
            (date(TODAY - 2), Apps::from([("earlier.exe".into(), app("Earlier", 3_000))])),
            (date(TODAY - 7), Apps::from([("expired.exe".into(), app("Expired", 99))])),
        ]);
        assert!(store(&self.file(), &saved));
    }

    fn lock(&self) -> File {
        let held = OpenOptions::new().read(true).share_mode(0).open(self.file()).unwrap();
        assert_eq!(fs::read(self.file()).unwrap_err().raw_os_error(), Some(32), "fixture needs a real Windows sharing violation");
        held
    }

    fn disk(&self) -> History { serde_json::from_slice(&fs::read(self.file()).unwrap()).unwrap() }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.file());
        let _ = fs::remove_dir(&self.0);
    }
}

fn app(name: &str, millis: u64) -> AppTotal { AppTotal { name: name.into(), millis, app: None } }
fn credit(totals: &mut Totals, key: &str, name: &str, amount: u64) {
    let at = |t| Sample { tick: t, input: t, day: TODAY, day_ms: t, active: true };
    totals.add(&(key.into(), name.into()), at(100), at(100 + amount));
}
fn millis(h: &History, day: i64, key: &str) -> Option<u64> {
    h.get(&date(day))?.get(key).map(|total| total.millis)
}

#[test]
fn locked_startup_keeps_previous_days_and_merges_sampled_time_once() {
    let f = Fixture::new();
    f.seed();
    let held = f.lock();
    let mut totals = Totals::open(&f.file(), TODAY);
    credit(&mut totals, "app-b.exe", "B", 700);
    credit(&mut totals, "app-a.exe", "A", 250);
    assert!(!totals.flush(&f.file(), TODAY), "never report a successful save while inaccessible");
    drop(held);

    assert!(totals.flush(&f.file(), TODAY));
    assert!(totals.flush(&f.file(), TODAY)); // idle checkpoint must not credit the same interval again
    let disk = f.disk();
    assert_eq!(millis(&disk, TODAY, "app-b.exe"), Some(700));
    assert_eq!(millis(&disk, TODAY, "app-a.exe"), Some(12_595));
    assert_eq!(millis(&disk, TODAY - 2, "earlier.exe"), Some(3_000));
    assert!(!disk.contains_key(&date(TODAY - 7)), "still bound history to seven days");
    credit(&mut totals, "app-b.exe", "B", 100);
    assert!(totals.flush(&f.file(), TODAY));
    assert_eq!(millis(&f.disk(), TODAY, "app-b.exe"), Some(800));
}

#[test]
fn unreadable_startup_recovers_even_without_a_new_sample() {
    let f = Fixture::new();
    f.seed();
    let held = f.lock();
    let mut totals = Totals::open(&f.file(), TODAY);
    drop(held);
    assert!(totals.flush(&f.file(), TODAY));
    assert_eq!(millis(&totals.history, TODAY, "app-a.exe"), Some(12_345));
}

#[test]
fn corrupt_existing_file_is_not_empty_and_delayed_delta_is_recoverable() {
    let f = Fixture::new();
    let original = b"{broken JSON";
    fs::write(f.file(), original).unwrap();
    let mut totals = Totals::open(&f.file(), TODAY);
    credit(&mut totals, "app-b.exe", "B", 700);
    let ok = totals.flush(&f.file(), TODAY);
    assert_eq!(fs::read(f.file()).unwrap(), original);
    assert!(!ok, "unreadable history must not be reported saved");
    f.seed(); // simulate the file being repaired/replaced by its owner
    assert!(totals.flush(&f.file(), TODAY));
    let disk = f.disk();
    assert_eq!(millis(&disk, TODAY, "app-a.exe"), Some(12_345));
    assert_eq!(millis(&disk, TODAY, "app-b.exe"), Some(700));
}

#[test]
fn denied_write_after_recovery_does_not_double_count_on_retry() {
    let f = Fixture::new();
    f.seed();
    let held = f.lock();
    let mut totals = Totals::open(&f.file(), TODAY);
    credit(&mut totals, "app-a.exe", "A", 250);
    drop(held);
    let read_only = OpenOptions::new().read(true).share_mode(1).open(f.file()).unwrap();
    assert!(fs::read(f.file()).is_ok()); // allow the base read but not replacing the target
    assert!(!totals.flush(&f.file(), TODAY));
    assert_eq!(millis(&f.disk(), TODAY, "app-a.exe"), Some(12_345));
    drop(read_only);
    assert!(totals.flush(&f.file(), TODAY));
    assert_eq!(millis(&f.disk(), TODAY, "app-a.exe"), Some(12_595));
}

#[test]
fn absent_and_healthy_files_still_record_normally() {
    let f = Fixture::new();
    let mut initial = Totals::open(&f.file(), TODAY);
    assert!(initial.flush(&f.file(), TODAY));
    assert!(!f.file().exists(), "no active time, no new file");
    credit(&mut initial, "app-a.exe", "A", 250);
    assert!(initial.flush(&f.file(), TODAY));

    let mut restarted = Totals::open(&f.file(), TODAY);
    credit(&mut restarted, "app-a.exe", "A", 700);
    assert!(restarted.flush(&f.file(), TODAY));
    assert_eq!(millis(&f.disk(), TODAY, "app-a.exe"), Some(950));
}

#[test]
fn unavailable_hook_can_recover_in_same_widget_lifetime() {
    let (mut tries, mut reports, mut delays) = (0, 0, Vec::new());
    let hook = acquire_hook(
        || { tries += 1; (tries == 3).then_some("fake handle") },
        || reports += 1,
        |delay| { delays.push(delay); delays.len() <= 2 },
    );
    assert_eq!(hook, Some("fake handle"));
    assert_eq!((tries, reports, delays.len()), (3, 1, 2));
    assert!(delays[0] > Duration::ZERO && delays[1] >= delays[0]);
}

#[test]
fn hook_retry_is_bounded_and_stops_immediately_when_receiver_closes() {
    let (mut tries, mut reports, mut delays) = (0, 0, Vec::new());
    let hook: Option<()> = acquire_hook(
        || { tries += 1; None },
        || reports += 1,
        |delay| { delays.push(delay); delays.len() < 12 },
    );
    assert!(hook.is_none());
    assert_eq!((tries, reports, delays.len()), (12, 1, 12));
    assert!(delays.windows(2).all(|p| p[0] <= p[1]));
    assert!(delays.iter().all(|d| *d >= Duration::from_secs(1) && *d <= Duration::from_secs(60)));
    assert_eq!(delays[10], delays[11], "must cap backoff");
}

#[test]
fn good_hook_starts_at_once_without_warning_or_wait() {
    let hook = acquire_hook(|| Some(42), || panic!("unexpected warning"), |_| panic!("unexpected delay"));
    assert_eq!(hook, Some(42));
}

#[test]
fn disabling_tracking_cancels_the_wait_before_a_second_hook_attempt() {
    let (send, receive) = mpsc::channel::<()>();
    let (mut tries, mut waits) = (0, 0);
    let hook: Option<()> = acquire_hook(
        || { tries += 1; None },
        || drop(send), // last widget removed while the sensor is unavailable
        |delay| {
            waits += 1;
            matches!(receive.recv_timeout(delay), Err(mpsc::RecvTimeoutError::Timeout))
        },
    );
    assert_eq!((hook, tries, waits), (None, 1, 1));
}
