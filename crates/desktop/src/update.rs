//! Updates (Settings › General › Updates). An installed copy looks once a day for
//! `latest.json` in the newest release of the public `deskboxes/deskboxes` repository (until
//! 0.1.3: `deskboxes/releases`, which got 0.1.4 too so those copies moved over):
//!
//! ```json
//! { "version": "0.2.0", "url": "https://github.com/deskboxes/deskboxes/releases/download/v0.2.0/DeskboxesSetup.exe",
//!   "sha256": "…64 hex…", "size": 22000000 }
//! ```
//!
//! A newer version is taken only when `signature` (in the file since 0.2.0 beta 5) is the release
//! key's (`UPDATE_KEY`; ECDSA P-256, made by `tools\signing-key.ps1` and kept off GitHub) over
//! `"deskboxes-update-v1\n{version}\n{url}\n{sha256}\n{size}"`: a changed feed on GitHub alone
//! can't make copies install something else. It is downloaded in the background into
//! `%LOCALAPPDATA%\Deskboxes\update`, and kept only if its size and SHA-256 match. The next time Deskboxes starts (or at once with
//! "Install now") the core starts that installer with `--quiet --update` and exits; the installer
//! closes what is left of Deskboxes, replaces the files and starts it again. A failed install is
//! tried twice at most. Copies that are not installed (a build folder) never update themselves.
//! Only HTTPS to github.com (redirects to GitHub's download hosts are followed by WinHTTP);
//! `DBX_UPDATE_FEED` points tests at a local feed (plain http only on 127.0.0.1).
//!
//! Settings › Updates also shows what changed: the newest release's notes, read from GitHub's
//! API with each check (best effort, kept in `state.json` for offline use; `DBX_UPDATE_NOTES`
//! points tests at a local copy).
//!
//! Betas (Settings › Updates › "Get beta updates"): versions such as `0.2.0-beta.1`, shown as
//! "0.2.0 beta 1", published by `tools\release.ps1` as GitHub *pre-releases*, which GitHub's
//! "latest" never points at. With betas on, a check reads the list of releases from GitHub's API
//! instead and takes the newest version there, a beta or not (its own `latest.json` and notes),
//! so a beta copy still gets the stable release that follows. See AGENTS.md › Versions and releases.
//!
//! The day's automatic check goes by way of our own address (`COUNTER`), which adds one to that
//! day's checks of this version and sends the request on to GitHub: about how many copies are in
//! use, without an ID (docs/PRIVACY.md). It says nothing GitHub isn't told anyway. If it does not
//! answer, GitHub is asked itself; "Check now" always asks GitHub. A changed answer could do no
//! more than GitHub's could: what is installed is signed.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const FEED: &str = "https://github.com/deskboxes/deskboxes/releases/latest/download/latest.json";
/// The newest release (its notes): GitHub's REST API.
const NOTES: &str = "https://api.github.com/repos/deskboxes/deskboxes/releases/latest";
/// The newest releases, pre-releases (betas) too: GitHub's REST API (60 requests an hour without
/// a sign-in; a check a day reads it once).
const RELEASES: &str = "https://api.github.com/repos/deskboxes/deskboxes/releases?per_page=20";
/// Counts the day's check and sends it on to `FEED` ("latest.json") or `RELEASES` ("releases").
const COUNTER: &str = "https://deskboxes-telemetry.n0tfuzzs.workers.dev/update/";
const DAY: u64 = 24 * 3600;
const MAX_SETUP: u64 = 200 * 1024 * 1024;

#[derive(Deserialize)]
struct Feed {
    version: String,
    url: String,
    sha256: String,
    size: u64,
    /// Base64 of the release key's signature (r and s, 64 bytes).
    #[serde(default)]
    signature: String,
}

/// The release key's public half: x, then y (P-256). See `tools\signing-key.ps1`. (A new one since
/// 0.2.0 beta 9: the first was lost with a Windows reinstall, 2026-12-19, so betas 5 to 8 take no
/// later version by themselves.)
const UPDATE_KEY: &str = "0caa3ed292785988e35e4fe8395ba8f34067c62fabf2ca98d2083cb987a068390609fd76e7d34f1d0a17b68fc2ee3f0f47996533ab292143ad313dba7b2554da";

impl Feed {
    fn signed_text(&self) -> String {
        format!("deskboxes-update-v1\n{}\n{}\n{}\n{}", self.version, self.url, self.sha256.to_ascii_lowercase(), self.size)
    }

    /// Signed with the release key. (A test feed on this PC, `DBX_UPDATE_FEED`, in a build not
    /// made for release, needs no signature.)
    fn verified(&self) -> Result<(), String> {
        if dev_build() && std::env::var_os("DBX_UPDATE_FEED").is_some() && self.signature.is_empty() {
            return Ok(());
        }
        let sig = base64(&self.signature).ok_or("latest.json: no signature")?;
        if verify_p256(UPDATE_KEY, self.signed_text().as_bytes(), &sig) {
            Ok(())
        } else {
            Err("latest.json: the signature is not the release key's".into())
        }
    }
}

pub(crate) fn base64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let s = s.trim().trim_end_matches('=').as_bytes();
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0);
    for &c in s {
        acc = (acc << 6) | val(c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Whether `sig` (r and s) is `key`'s (hex x and y) ECDSA P-256 signature of SHA-256(`data`).
fn verify_p256(key: &str, data: &[u8], sig: &[u8]) -> bool {
    use windows::Win32::Security::Cryptography::*;
    let Some(xy) = (0..key.len()).step_by(2).map(|i| u8::from_str_radix(key.get(i..i + 2)?, 16).ok()).collect::<Option<Vec<u8>>>() else { return false };
    if xy.len() != 64 || sig.len() != 64 {
        return false;
    }
    let mut blob = Vec::with_capacity(8 + 64);
    blob.extend_from_slice(&BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob.extend_from_slice(&32u32.to_le_bytes());
    blob.extend_from_slice(&xy);
    let mut h = sha256::Sha256::new();
    h.update(data);
    let hash = h.finish();
    unsafe {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_ECDSA_P256_ALGORITHM, None, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).is_err() {
            return false;
        }
        let mut k = BCRYPT_KEY_HANDLE::default();
        let ok = BCryptImportKeyPair(alg, None, BCRYPT_ECCPUBLIC_BLOB, &mut k, &blob, 0).is_ok() && BCryptVerifySignature(k, None, &hash, sig, BCRYPT_FLAGS(0)).is_ok();
        if !k.is_invalid() {
            let _ = BCryptDestroyKey(k);
        }
        let _ = BCryptCloseAlgorithmProvider(alg, 0);
        ok
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct State {
    /// When the feed was last read successfully (Unix seconds).
    last_check: u64,
    /// The last day (UTC, since 1970) whose check was counted.
    counted: u64,
    /// A downloaded, verified installer waiting for the next start.
    pending: Option<Pending>,
    /// Install attempts of the pending version (2 at most).
    attempts: u32,
    /// The newest release's notes, from the last check that could read them.
    notes: Option<Notes>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct Notes {
    version: String,
    body: String,
    /// "2026-11-19" (from GitHub's published_at).
    date: String,
}

/// GitHub's release object: only what is used.
#[derive(Deserialize, Clone)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize, Clone)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct Pending {
    version: String,
    file: String,
    sha256: String,
}

/// What Settings shows. `state`: "" (not checked yet), "checking", "uptodate", "downloading",
/// "ready", "error", "dev" (not an installed copy).
#[derive(Clone, Default, Serialize, PartialEq, Debug)]
pub struct Status {
    pub state: String,
    /// As shown ("0.2.0 beta 1").
    pub latest: String,
    pub checked: u64,
    pub error: String,
    /// While downloading: 0..1.
    pub progress: f64,
    /// What changed in the newest release (Markdown as written on GitHub), its version and date.
    pub notes: String,
    pub notes_version: String,
    pub notes_date: String,
}

static STATUS: Mutex<Option<Status>> = Mutex::new(None);
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static STATE_LOCK: Mutex<()> = Mutex::new(());
static AUTO: AtomicBool = AtomicBool::new(true);
/// Betas wanted (Settings › Updates).
static BETA: AtomicBool = AtomicBool::new(false);
/// (forced_check, config_changed)
static WAKE: (Mutex<(bool, bool)>, Condvar) = (Mutex::new((false, false)), Condvar::new());

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A build not published: any but the one `tools\release.ps1 -Publish` makes for GitHub (it
/// sets DBX_RELEASE=1). It takes its own version's release as an update.
pub fn dev_build() -> bool {
    option_env!("DBX_RELEASE").is_none_or(|v| v != "1")
}

/// A beta: a published pre-release (`0.2.0-beta.1`) or a build not published (Settings shows
/// "BETA" by its title for both).
pub fn beta() -> bool {
    dev_build() || current().contains('-')
}

/// A version as shown: "0.2.0", "0.2.0 beta 1" (`0.2.0-beta.1`), "0.2.0-rc.1" as it is.
pub fn shown(v: &str) -> String {
    let v = v.trim_start_matches('v');
    match v.split_once("-beta.") {
        Some((core, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => format!("{core} beta {n}"),
        _ => v.to_string(),
    }
}

/// This version as shown: "0.2.0", "0.2.0 beta 1", or (not published) "0.2.0 beta".
pub fn version_text() -> String {
    if dev_build() && !current().contains('-') { format!("{} beta", current()) } else { shown(current()) }
}

/// Whether release `v` is an update for this build: newer, or (not published) the same version
/// released.
pub fn wanted(v: &str) -> bool {
    wanted_over(v, current(), dev_build())
}

/// `wanted`, and of the kind asked for: a beta only while betas are on.
fn taken(v: &str) -> bool {
    wanted(v) && (BETA.load(Ordering::SeqCst) || !v.contains('-'))
}

fn wanted_over(v: &str, cur: &str, dev: bool) -> bool {
    newer(v, cur) || (dev && !newer(cur, v))
}

/// Of GitHub's releases, the newest version with a `latest.json` (a beta or not; no drafts).
fn newest_release(list: &[Release]) -> Option<&Release> {
    list.iter()
        .filter(|r| !r.draft && r.assets.iter().any(|a| a.name == "latest.json"))
        .fold(None, |best: Option<&Release>, r| match best {
            Some(b) if !newer(&r.tag_name, &b.tag_name) => Some(b),
            _ => Some(r),
        })
}

fn notes_of(rel: &Release) -> Notes {
    Notes {
        version: shown(&rel.tag_name),
        body: rel.body.clone().unwrap_or_default().chars().take(20_000).collect(),
        date: rel.published_at.clone().unwrap_or_default().chars().take(10).collect(),
    }
}

/// Compare release versions, accepting a leading `v` and omitted trailing zeroes.
pub fn newer(a: &str, than: &str) -> bool {
    use std::cmp::Ordering::*;
    fn parts(version: &str) -> (Vec<u64>, Option<&str>) {
        let version = version.trim_start_matches('v').split('+').next().unwrap_or("");
        let (core, pre) = version.split_once('-').map_or((version, None), |(core, pre)| (core, Some(pre)));
        (core.split('.').map(|x| x.parse().unwrap_or(0)).collect(), pre)
    }
    let ((x, earlier), (y, other_earlier)) = (parts(a), parts(than));
    for i in 0..x.len().max(y.len()) {
        let (u, v) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if u != v {
            return u > v;
        }
    }
    let (a, b) = match (earlier, other_earlier) {
        (None, Some(_)) => return true,
        (Some(a), Some(b)) => (a, b),
        _ => return false,
    };
    let mut b = b.split('.');
    for a in a.split('.') {
        let Some(b) = b.next() else { return true };
        let precedence = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => Less,
            (Err(_), Ok(_)) => Greater,
            _ => a.cmp(b),
        };
        if precedence != Equal {
            return precedence == Greater;
        }
    }
    false
}

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Deskboxes";

fn feed_url() -> String {
    std::env::var("DBX_UPDATE_FEED").unwrap_or_else(|_| FEED.to_string())
}

/// A check a day: none on this one (UTC) yet. (By the date, not 24 hours after the last: a PC
/// used in the evening one day and at noon the next checks on both.)
fn due(last_check: u64, now: u64) -> bool {
    last_check / DAY != now / DAY
}

/// `path` at our counter, or at a test one on this PC (`DBX_UPDATE_COUNTER`, http://127.0.0.1
/// only). None with a test feed.
fn counter(path: &str) -> Option<String> {
    let base = match std::env::var("DBX_UPDATE_COUNTER") {
        Ok(u) if u.starts_with("http://127.0.0.1:") => u,
        _ if std::env::var_os("DBX_UPDATE_FEED").is_some() => return None,
        _ => COUNTER.to_string(),
    };
    Some(base + path)
}

/// The JSON at `direct`, by way of the counter (`by`) if there is one to ask; whatever goes wrong
/// on that way, `direct` itself is asked. Also returns whether the counter was reached.
fn ask<T: serde::de::DeserializeOwned>(direct: &str, by: Option<String>, max: u64, what: &str) -> (Result<T, String>, bool) {
    let read = |url: &str| -> Result<T, String> {
        let mut body = Vec::new();
        http::get(url, max, &mut |b| {
            body.extend_from_slice(b);
            Ok(())
        })?;
        serde_json::from_slice(&body).map_err(|e| format!("{what}: {e}"))
    };
    let mut reached = false;
    if let Some(url) = by {
        match read(&url) {
            Ok(v) => return (Ok(v), true),
            Err(e) => {
                reached = e.starts_with("HTTP ") || e.starts_with(what);
                log::info!("update check: GitHub is asked itself ({e})");
            }
        }
    }
    (read(direct).map_err(none_yet), reached)
}

/// Runs from the folder the installer put it in (or a test feed is set).
pub fn installed_copy() -> bool {
    if std::env::var_os("DBX_UPDATE_FEED").is_some() {
        return true;
    }
    let Some(loc) = deskboxes_shell::reg::get_string(UNINSTALL_KEY, "InstallLocation") else { return false };
    let me = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
    me.to_string_lossy().trim_end_matches('\\').eq_ignore_ascii_case(loc.trim_end_matches('\\'))
}

pub fn status() -> Status {
    STATUS.lock().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_default()
}

fn set_status(f: impl FnOnce(&mut Status)) {
    {
        let mut s = STATUS.lock().unwrap_or_else(|p| p.into_inner());
        f(s.get_or_insert_with(Status::default));
    }
    crate::events::post(crate::events::Ev::Update);
}

fn load_state(dir: &Path) -> State {
    let mut st: State = std::fs::read(dir.join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Setup writes a fresh exe. A cached release of the same version from before
    // that install would immediately replace a manually installed dev build.
    // Let a fresh feed check offer it again, with its own two attempts.
    if dev_build() && st.pending.as_ref().is_some_and(|p| !newer(&p.version, current()) && !newer(current(), &p.version)) {
        let installed = std::env::current_exe().and_then(std::fs::metadata).and_then(|m| m.modified());
        if installed.is_ok_and(|t| st.last_check < t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()) {
            st.pending = None;
            st.attempts = 0;
        }
    }
    st
}

fn save_state(dir: &Path, s: &State) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?;
    deskboxes_core::persist::write_atomic(&dir.join("state.json"), &bytes)
}

fn pending_on_disk<'a>(dir: &Path, st: &'a State) -> Option<&'a Pending> {
    st.pending.as_ref().filter(|p| taken(&p.version) && dir.join(&p.file).is_file())
}

fn ready_pending<'a>(dir: &Path, st: &'a State) -> Option<&'a Pending> {
    pending_on_disk(dir, st).filter(|_| st.attempts < 2)
}

fn pending_status(s: &mut Status, version: &str, can_install: bool) {
    s.latest = shown(version);
    s.state = if can_install { "ready" } else { "error" }.into();
    s.error = if can_install { "" } else { "other" }.into();
}

/// Start the background checks (installed copies only).
pub fn start(dir: PathBuf, auto: bool, beta: bool) {
    AUTO.store(auto, Ordering::SeqCst);
    BETA.store(beta, Ordering::SeqCst);
    if !installed_copy() {
        set_status(|s| s.state = "dev".into());
        return;
    }
    *DIR.lock().unwrap() = Some(dir.clone());
    let st = {
        let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        load_state(&dir)
    };
    set_status(|s| {
        s.checked = st.last_check;
        if let Some(n) = &st.notes {
            s.notes = n.body.clone();
            s.notes_version = n.version.clone();
            s.notes_date = n.date.clone();
        }
        if let Some(p) = pending_on_disk(&dir, &st) {
            pending_status(s, &p.version, st.attempts < 2);
        } else if st.last_check > 0 {
            // The last check found nothing newer, or found this version (now installed).
            s.state = "uptodate".into();
        }
    });
    let first = std::env::var("DBX_UPDATE_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(120u64);
    std::thread::Builder::new()
        .name("update".into())
        .spawn(move || {
            let mut forced = wait(Some(Duration::from_secs(first)));
            loop {
                let last_check = {
                    let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
                    load_state(&dir).last_check
                };
                let due = AUTO.load(Ordering::SeqCst) && due(last_check, now());
                if due || forced {
                    check(&dir, due);
                }
                crate::telemetry::daily(&dir);
                let idle = !AUTO.load(Ordering::SeqCst) && !crate::telemetry::enabled();
                forced = wait((!idle).then_some(Duration::from_secs(3600)));
            }
        })
        .ok();
}

/// Sleep up to `d` (or indefinitely when `None`); true when "Check now" woke us.
fn wait(d: Option<Duration>) -> bool {
    let (m, cv) = &WAKE;
    let g = m.lock().unwrap_or_else(|p| p.into_inner());
    let mut g = match d {
        Some(d) => cv.wait_timeout_while(g, d, |w| !w.0 && !w.1).unwrap_or_else(|p| p.into_inner()).0,
        None => cv.wait_while(g, |w| !w.0 && !w.1).unwrap_or_else(|p| p.into_inner()),
    };
    let (forced, _) = std::mem::replace(&mut *g, (false, false));
    forced
}

pub(crate) fn notify_config() {
    let (m, cv) = &WAKE;
    m.lock().unwrap_or_else(|p| p.into_inner()).1 = true;
    cv.notify_all();
}

/// Betas on or off. Looked for at once when turned on; turned off, a regular version is, and a
/// beta already downloaded is not installed any more (`taken`; the check deletes it).
pub fn set_beta(on: bool) {
    if BETA.swap(on, Ordering::SeqCst) != on {
        check_now();
    }
}

/// Whether betas are on, for `install_pending` before the checks start.
pub fn set_channel(beta: bool) {
    BETA.store(beta, Ordering::SeqCst);
}

pub fn set_auto(on: bool) {
    AUTO.store(on, Ordering::SeqCst);
    if on {
        notify_config();
    }
}

pub fn check_now() {
    if DIR.lock().unwrap().is_none() {
        return;
    }
    let (m, cv) = &WAKE;
    m.lock().unwrap_or_else(|p| p.into_inner()).0 = true;
    cv.notify_all();
}

/// `daily`: the day's automatic one (it is counted), not one asked for with "Check now".
fn check(dir: &Path, daily: bool) {
    set_status(|s| {
        s.state = "checking".into();
        s.error.clear();
        s.progress = 0.0;
    });
    match check_inner(dir, daily) {
        Ok(()) => {}
        Err(e) => {
            log::warn!("update check failed: {e}");
            // A download that is already here stays ready; otherwise say what kind of trouble it was.
            // (Only one whose file is really there: a "ready" without an installer is no use.)
            let pending = {
                let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
                let st = load_state(dir);
                ready_pending(dir, &st).cloned()
            };
            set_status(|s| match pending {
                Some(p) => {
                    s.state = "ready".into();
                    s.latest = shown(&p.version);
                    s.error.clear();
                }
                None => {
                    s.state = "error".into();
                    s.error = error_kind(&e).into();
                }
            });
        }
    }
}

/// What Settings says about a failed check (the details go to the log): "net" (no connection),
/// "none" (nothing published yet), "server" (an HTTP error), "file" (the feed or the download
/// did not check out) or "other".
fn error_kind(e: &str) -> &'static str {
    if e.contains("(404)") {
        "none"
    } else if e.starts_with("HTTP ") {
        "server"
    } else if e.contains("0x80072E") || e.contains("0x80072F") || e.starts_with("connect ") {
        "net"
    } else if e.contains("SHA-256") || e.starts_with("size ") || e.starts_with("latest.json") || e.contains("larger than") || e.contains("signature") {
        "file"
    } else {
        "other"
    }
}

/// `latest.json`, and the notes of that release when already known: the stable feed's, or (betas
/// on) the newest release's own. The first thing read goes by the counter when `daily`, once a day.
fn feed_and_notes(dir: &Path, daily: bool) -> Result<(Feed, Option<Notes>), String> {
    let today = now() / DAY;
    let count = daily && {
        let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        load_state(dir).counted != today
    };
    let counted = |reached: bool| {
        if reached {
            let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            let mut st = load_state(dir);
            st.counted = today;
            if let Err(e) = save_state(dir, &st) {
                log::info!("update check: the counted day is not kept ({e})");
            }
        }
    };
    if !BETA.load(Ordering::SeqCst) || std::env::var_os("DBX_UPDATE_FEED").is_some() {
        let (f, reached) = ask(&feed_url(), if count { counter("latest.json") } else { None }, 64 * 1024, "latest.json");
        counted(reached);
        return Ok((f?, None));
    }
    let (list, reached) = ask::<Vec<Release>>(RELEASES, if count { counter("releases") } else { None }, 4 << 20, "releases");
    counted(reached);
    let list = list?;
    let rel = newest_release(&list).ok_or("no release published yet (404)")?;
    let url = rel.assets.iter().find(|a| a.name == "latest.json").map(|a| a.browser_download_url.clone()).unwrap_or_default();
    Ok((ask(&url, None, 64 * 1024, "latest.json").0?, Some(notes_of(rel))))
}

/// The feed (or the release list) not there: nothing is published yet. (A download's 404 stays
/// a server error.)
fn none_yet(e: String) -> String {
    if e == "HTTP 404" {
        "no release published yet (404)".into()
    } else {
        e
    }
}

fn check_inner(dir: &Path, daily: bool) -> Result<(), String> {
    // Downloads cut short (the PC shut down, the app ended): each version has its own .part,
    // and none is being written now.
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.path().extension().is_some_and(|x| x == "part") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let (f, known_notes) = feed_and_notes(dir, daily)?;
    let checked = now();
    log::info!("update feed: newest {} (this is {}{})", f.version, current(), if known_notes.is_some() { ", betas on" } else { "" });
    let fresh_notes = match known_notes {
        Some(n) => {
            set_status(|s| {
                s.notes = n.body.clone();
                s.notes_version = n.version.clone();
                s.notes_date = n.date.clone();
            });
            Some(n)
        }
        None => {
            let mut notes_holder = State::default();
            read_notes(&mut notes_holder);
            notes_holder.notes
        }
    };
    if !wanted(&f.version) {
        {
            let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            let mut st = load_state(dir);
            st.last_check = checked;
            if let Some(n) = fresh_notes {
                st.notes = Some(n);
            }
            clear_pending(dir, &mut st);
            save_state(dir, &st).map_err(|e| e.to_string())?;
        }
        set_status(|s| {
            s.state = "uptodate".into();
            s.latest = shown(&f.version);
            s.checked = checked;
        });
        return Ok(());
    }
    f.verified()?;
    let want = f.sha256.to_ascii_lowercase();
    if want.len() != 64 || f.size == 0 || f.size > MAX_SETUP {
        return Err("latest.json: bad sha256 or size".into());
    }
    let file = format!("DeskboxesSetup-{}.exe", f.version.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect::<String>());
    let path = dir.join(&file);
    // Already here from an earlier check?
    let have = {
        let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let st = load_state(dir);
        st.pending.as_ref().map(|p| p.version == f.version && p.sha256 == want && sha256_file(&path).as_deref() == Some(want.as_str())).unwrap_or(false)
    };
    let mut downloaded = None;
    if !have {
        set_status(|s| {
            s.state = "downloading".into();
            s.latest = shown(&f.version);
        });
        // An installer downloaded before stays until this one is verified and recorded.
        let _ = std::fs::create_dir_all(dir);
        let part = dir.join(format!("{file}.part"));
        let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut h = sha256::Sha256::new();
        let mut n = 0u64;
        let mut shown = 0u64;
        let r = http::get(&f.url, f.size + 1, &mut |b| {
            n += b.len() as u64;
            // Settings' progress bar: whole percents.
            let pct = (n * 100 / f.size).min(100);
            if pct != shown {
                shown = pct;
                set_status(|s| s.progress = pct as f64 / 100.0);
            }
            h.update(b);
            out.write_all(b).map_err(|e| e.to_string())
        });
        drop(out);
        let got = sha256::hex(&h.finish());
        if let Err(e) = r.and_then(|_| if n != f.size { Err(format!("size {n}, expected {}", f.size)) } else if got != want { Err("SHA-256 does not match".into()) } else { Ok(()) }) {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        downloaded = Some((part, n));
    }
    let ready = {
        let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let mut st = load_state(dir);
        st.last_check = checked;
        if let Some(n) = fresh_notes {
            st.notes = Some(n);
        }
        let mut old = None;
        // (Betas turned off while it was downloaded: the next check, already asked for, looks again.)
        if !taken(&f.version) {
            if let Some((part, _)) = &downloaded {
                let _ = std::fs::remove_file(part);
            }
            return Ok(());
        }
        if let Some((part, n)) = downloaded {
            std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
            let pending = Pending { version: f.version.clone(), file, sha256: want };
            old = st.pending.replace(pending);
            st.attempts = 0;
            log::info!("update {} downloaded and verified ({n} bytes)", f.version);
        }
        save_state(dir, &st).map_err(|e| e.to_string())?;
        if let Some(old) = old.filter(|old| !st.pending.as_ref().is_some_and(|p| old.file.eq_ignore_ascii_case(&p.file))) {
            let _ = std::fs::remove_file(dir.join(&old.file));
        }
        ready_pending(dir, &st).is_some()
    };
    set_status(|s| {
        pending_status(s, &f.version, ready);
        s.checked = checked;
    });
    Ok(())
}

/// The newest release's notes into `st` and Settings (best effort: a check does not fail for them).
fn read_notes(st: &mut State) {
    let url = match (std::env::var("DBX_UPDATE_NOTES"), std::env::var_os("DBX_UPDATE_FEED")) {
        (Ok(u), _) => u,
        (Err(_), Some(_)) => return, // a test feed and no test notes
        (Err(_), None) => NOTES.to_string(),
    };
    let mut body = Vec::new();
    let r = http::get(&url, 1 << 20, &mut |b| {
        body.extend_from_slice(b);
        Ok(())
    })
    .and_then(|_| serde_json::from_slice::<Release>(&body).map_err(|e| format!("release: {e}")));
    match r {
        Ok(rel) => {
            let n = notes_of(&rel);
            set_status(|s| {
                s.notes = n.body.clone();
                s.notes_version = n.version.clone();
                s.notes_date = n.date.clone();
            });
            st.notes = Some(n);
        }
        Err(e) => log::info!("release notes not read: {e}"),
    }
}

fn clear_pending(dir: &Path, st: &mut State) {
    if let Some(p) = st.pending.take() {
        let _ = std::fs::remove_file(dir.join(&p.file));
    }
    st.attempts = 0;
}

/// A downloaded update may wait to be installed. (Asked before the settings are read, so whether
/// betas are on is left to `install_pending`.)
pub fn has_pending(dir: &Path) -> bool {
    let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let st = load_state(dir);
    st.attempts < 2 && st.pending.is_some_and(|p| wanted(&p.version) && dir.join(&p.file).is_file())
}

/// A verified, newer installer is waiting: start it (`--quiet --update`, and `--launch` when
/// Deskboxes should come back afterwards) and return true; the caller then exits.
pub fn install_pending(dir: &Path, relaunch: bool) -> bool {
    let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut st = load_state(dir);
    let Some(p) = st.pending.clone() else { return false };
    if !taken(&p.version) {
        log::info!("update {}: {}; removing the downloaded installer", p.version, if wanted(&p.version) { "betas are off" } else { "installed" });
        clear_pending(dir, &mut st);
        if let Err(e) = save_state(dir, &st) {
            log::warn!("update state: {e}");
        }
        return false;
    }
    // The installer only updates a registered install (even with a test feed).
    if !installed_copy() || deskboxes_shell::reg::get_string(UNINSTALL_KEY, "InstallLocation").is_none() {
        return false;
    }
    if st.attempts >= 2 {
        log::warn!("update {}: installing failed twice; waiting for a newer one", p.version);
        set_status(|s| pending_status(s, &p.version, false));
        return false;
    }
    let path = dir.join(&p.file);
    if sha256_file(&path).as_deref() != Some(p.sha256.as_str()) {
        log::warn!("update {}: the downloaded installer changed; downloading again later", p.version);
        clear_pending(dir, &mut st);
        if let Err(e) = save_state(dir, &st) {
            log::warn!("update state: {e}");
        }
        set_status(|s| {
            pending_status(s, &p.version, false);
            s.error = "file".into();
        });
        return false;
    }
    st.attempts += 1;
    if let Err(e) = save_state(dir, &st) {
        log::warn!("update state: {e}");
        set_status(|s| pending_status(s, &p.version, false));
        return false;
    }
    let mut cmd = std::process::Command::new(&path);
    cmd.arg("--quiet").arg("--update");
    if relaunch {
        cmd.arg("--launch");
    }
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x8;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    match cmd.current_dir(dir).creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP).spawn() {
        Ok(c) => {
            log::info!("installing update {} (installer pid {}, relaunch={relaunch})", p.version, c.id());
            true
        }
        Err(e) => {
            log::warn!("cannot start the update installer: {e}");
            set_status(|s| pending_status(s, &p.version, false));
            false
        }
    }
}

/// `install_pending` asked from Settings: on a thread of its own (the installer is read whole for
/// its checksum), once at a time; the UI hears how it went (`Ev::Installing`) and exits only once
/// the installer started.
pub fn install_pending_soon(dir: PathBuf, relaunch: bool) {
    static INSTALLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if INSTALLING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        log::info!("update: already being installed");
        return;
    }
    let job = move || {
        let had = {
            let _g = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            load_state(&dir).pending.is_some_and(|p| taken(&p.version)) && installed_copy()
        };
        let started = install_pending(&dir, relaunch);
        if !started {
            INSTALLING.store(false, std::sync::atomic::Ordering::Release);
        }
        crate::events::post(crate::events::Ev::Installing { started, relaunch, failed: had && !started });
    };
    if let Err(e) = std::thread::Builder::new().name("install".into()).spawn(job) {
        log::warn!("update: no thread to install with: {e}");
        INSTALLING.store(false, std::sync::atomic::Ordering::Release);
    }
}

fn sha256_file(p: &Path) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = sha256::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(sha256::hex(&h.finish()))
}

/// A small HTTPS GET for the widgets (weather, stocks): the body (at most 2 MB) of `url`,
/// which must be on one of `hosts`.
pub fn web_get(url: &str, hosts: &[&str]) -> Result<Vec<u8>, String> {
    web_get_with(url, hosts, "")
}

/// `web_get` with request headers ("Name: value\r\n" each; a key, say). Never redirected (what
/// is sent goes to `url`'s host only), and no cookies kept. It says which app asks and where it
/// is from (MET Norway turns away requests that do not).
pub fn web_get_with(url: &str, hosts: &[&str], headers: &str) -> Result<Vec<u8>, String> {
    widget_request(url, hosts, headers, None)
}

/// GitHub's GraphQL API takes a POST even for a query.
pub fn github_graphql(headers: &str, query: &[u8]) -> Result<Vec<u8>, String> {
    widget_request("https://api.github.com/graphql", &["api.github.com"], headers, Some(query))
}

fn widget_request(url: &str, hosts: &[&str], headers: &str, payload: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let mut body = vec![];
    let ok = |h: &str| hosts.iter().any(|a| h.eq_ignore_ascii_case(a));
    let agent = format!("Deskboxes/{} (+https://github.com/deskboxes/deskboxes)", current());
    http::fetch(url, &ok, &agent, headers, payload, false, 2 << 20, &mut |b| {
        body.extend_from_slice(b);
        Ok(())
    })?;
    Ok(body)
}

/// WinHTTP GET: the body in pieces to `sink`, at most `max` bytes.
mod http {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    /// Reuse one WinHTTP session handle per User-Agent (thread-safe per Microsoft docs; enables
    /// TLS/TCP connection pooling and caches proxy auto-detection instead of tearing it down on
    /// every poll).
    fn session_for(agent: &str) -> Result<*mut core::ffi::c_void, String> {
        use std::collections::HashMap;
        use std::sync::{Mutex, OnceLock};
        static SESSIONS: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
        let map = SESSIONS.get_or_init(|| Mutex::new(HashMap::new()));
        let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&ptr) = g.get(agent) {
            return Ok(ptr as *mut core::ffi::c_void);
        }
        unsafe {
            let ua = HSTRING::from(agent);
            let s = WinHttpOpen(PCWSTR(ua.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
            if s.is_null() {
                return Err(format!("WinHttpOpen: {}", windows::core::Error::from_thread()));
            }
            let _ = WinHttpSetTimeouts(s, 15_000, 15_000, 30_000, 60_000);
            g.insert(agent.to_string(), s as usize);
            Ok(s)
        }
    }

    pub fn get(url: &str, max: u64, sink: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
        let ours = super::COUNTER.trim_start_matches("https://").split('/').next().unwrap_or_default();
        let github = |h: &str| h.eq_ignore_ascii_case(ours) || h.eq_ignore_ascii_case("github.com") || h.eq_ignore_ascii_case("api.github.com") || h.to_ascii_lowercase().ends_with(".githubusercontent.com");
        fetch(url, &github, &format!("Deskboxes-Updater/{}", super::current()), "", None, true, max, sink)
    }

    /// GET or POST (with a payload) over HTTPS, on a host `allowed` takes, and
    /// redirects followed or not (when not, no cookies are kept either).
    pub fn fetch(url: &str, allowed: &dyn Fn(&str) -> bool, agent: &str, headers: &str, payload: Option<&[u8]>, redirects: bool, max: u64, sink: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
        let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r)
        } else {
            return Err("not an http(s) address".into());
        };
        let (hostport, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "bad port")?),
            None => (hostport, if secure { 443 } else { 80 }),
        };
        let local = host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost");
        if !secure && !local {
            return Err("only downloaded over HTTPS".into());
        }
        if !local && !allowed(host) {
            return Err(format!("not an address allowed here: {host}"));
        }
        let s = session_for(agent)?;
        unsafe {
            let hh = HSTRING::from(host);
            let c = H(WinHttpConnect(s, PCWSTR(hh.as_ptr()), port, 0));
            if c.0.is_null() {
                return Err(format!("connect {host}: {}", windows::core::Error::from_thread()));
            }
            let hp = HSTRING::from(path.as_str());
            let verb = if payload.is_some() { windows::core::w!("POST") } else { windows::core::w!("GET") };
            let r = H(WinHttpOpenRequest(c.0, verb, PCWSTR(hp.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) }));
            if r.0.is_null() {
                return Err(format!("request: {}", windows::core::Error::from_thread()));
            }
            if !redirects {
                let off = (WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS).to_ne_bytes();
                WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&off)).map_err(|e| format!("options: {e}"))?;
            }
            let h: Vec<u16> = headers.encode_utf16().collect();
            let len = payload.map_or(0, |p| p.len() as u32);
            WinHttpSendRequest(r.0, (!h.is_empty()).then_some(&h[..]), payload.map(|p| p.as_ptr() as *const _), len, len, 0).map_err(|e| format!("send: {e}"))?;
            WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|e| format!("receive: {e}"))?;
            let mut code = 0u32;
            let mut len = 4u32;
            WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as *mut _), &mut len, std::ptr::null_mut()).map_err(|e| format!("status: {e}"))?;
            if code != 200 {
                return Err(format!("HTTP {code}"));
            }
            let mut total = 0u64;
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let mut n = 0u32;
                WinHttpReadData(r.0, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut n).map_err(|e| format!("read: {e}"))?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > max {
                    return Err("download larger than expected".into());
                }
                sink(&buf[..n as usize])?;
            }
            Ok(())
        }
    }
}

/// SHA-256 (FIPS 180-4), small and dependency-free.
mod sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    pub struct Sha256 {
        h: [u32; 8],
        buf: Vec<u8>,
        len: u64,
    }

    impl Sha256 {
        pub fn new() -> Self {
            Sha256 { h: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19], buf: Vec::with_capacity(64), len: 0 }
        }

        pub fn update(&mut self, mut d: &[u8]) {
            self.len += d.len() as u64;
            if !self.buf.is_empty() {
                let take = (64 - self.buf.len()).min(d.len());
                self.buf.extend_from_slice(&d[..take]);
                d = &d[take..];
                if self.buf.len() == 64 {
                    let b: [u8; 64] = self.buf[..].try_into().unwrap();
                    self.block(&b);
                    self.buf.clear();
                }
            }
            while d.len() >= 64 {
                self.block(d[..64].try_into().unwrap());
                d = &d[64..];
            }
            self.buf.extend_from_slice(d);
        }

        pub fn finish(mut self) -> [u8; 32] {
            let bits = self.len.wrapping_mul(8);
            let mut pad = vec![0x80u8];
            while (self.buf.len() + pad.len()) % 64 != 56 {
                pad.push(0);
            }
            pad.extend_from_slice(&bits.to_be_bytes());
            let len = self.len;
            self.update(&pad);
            self.len = len;
            let mut out = [0u8; 32];
            for (i, w) in self.h.iter().enumerate() {
                out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
            }
            out
        }

        fn block(&mut self, b: &[u8; 64]) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
            }
            let [mut a, mut bb, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ (!e & g);
                let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & bb) ^ (a & c) ^ (bb & c);
                let t2 = s0.wrapping_add(maj);
                h = g;
                g = f;
                f = e;
                e = d.wrapping_add(t1);
                d = c;
                c = bb;
                bb = a;
                a = t1.wrapping_add(t2);
            }
            for (x, y) in self.h.iter_mut().zip([a, bb, c, d, e, f, g, h]) {
                *x = x.wrapping_add(y);
            }
        }
    }

    pub fn hex(d: &[u8]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reinstall_ignores_only_stale_same_version_updates() {
        let dir = std::env::temp_dir().join(format!("dbx-update-reinstall-{}-{}", std::process::id(), now()));
        std::fs::create_dir(&dir).unwrap();
        let file = "setup.exe";
        std::fs::write(dir.join(file), b"fixture").unwrap();
        let mut st = State {
            last_check: 1,
            pending: Some(Pending { version: current().into(), file: file.into(), sha256: String::new() }),
            attempts: 1,
            ..Default::default()
        };
        save_state(&dir, &st).unwrap();
        assert!(!has_pending(&dir));
        assert!(pending_on_disk(&dir, &load_state(&dir)).is_none());

        // A successful check after setup can still offer this version to a dev build.
        st.last_check = now();
        save_state(&dir, &st).unwrap();
        assert_eq!(has_pending(&dir), dev_build());

        // A newer release stays ready even if the user reinstalled in the meantime.
        st.last_check = 1;
        st.pending.as_mut().unwrap().version = "9999.0.0".into();
        save_state(&dir, &st).unwrap();
        assert!(has_pending(&dir));
        std::fs::remove_file(dir.join(file)).unwrap();
        std::fs::remove_file(dir.join("state.json")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn a_downloaded_beta_is_dropped_when_betas_are_off() {
        // (Betas are off in tests: nothing turns them on.)
        let dir = std::env::temp_dir().join(format!("dbx-update-beta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pend = |v: &str| {
            std::fs::write(dir.join("setup.exe"), b"x").unwrap();
            save_state(&dir, &State { pending: Some(Pending { version: v.into(), file: "setup.exe".into(), sha256: String::new() }), ..Default::default() }).unwrap();
        };
        pend("9999.0.0-beta.1");
        assert!(pending_on_disk(&dir, &load_state(&dir)).is_none());
        assert!(!install_pending(&dir, false));
        assert!(load_state(&dir).pending.is_none() && !dir.join("setup.exe").exists());
        pend("9999.0.0");
        assert!(pending_on_disk(&dir, &load_state(&dir)).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_check_a_day_by_the_date() {
        let noon = 20_000 * DAY + 12 * 3600;
        assert!(due(0, noon));
        assert!(!due(noon, noon + 11 * 3600), "the same day");
        assert!(due(noon + 6 * 3600, noon + DAY), "18 hours later, on the next day");
        assert!(due(noon + DAY, noon), "the clock was set back");
    }

    /// The counter, then GitHub, played by a server here: (its answers in turn, what was asked).
    fn played(answers: &'static [&'static str]) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            answers
                .iter()
                .map(|a| {
                    let (mut s, _) = l.accept().unwrap();
                    let mut b = [0u8; 2048];
                    let n = s.read(&mut b).unwrap();
                    s.write_all(a.as_bytes()).unwrap();
                    String::from_utf8_lossy(&b[..n]).into_owned()
                })
                .collect()
        });
        (at, h)
    }

    #[test]
    fn a_check_is_sent_on_by_the_counter() {
        let (at, h) = played(&["HTTP/1.1 302 Found\r\nLocation: /direct\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n[7]"]);
        let (r, reached) = ask::<Vec<u32>>("http://127.0.0.1:1/never", Some(format!("{at}counter")), 100, "list");
        assert_eq!((r, reached), (Ok(vec![7]), true));
        let asked = h.join().unwrap();
        assert!(asked[0].starts_with("GET /counter ") && asked[1].starts_with("GET /direct "), "{asked:?}");
        // All it is told: this version, by the name GitHub hears too.
        assert!(asked[0].contains(&format!("User-Agent: Deskboxes-Updater/{}\r\n", current())), "{}", asked[0]);
        assert!(!asked[0].to_ascii_lowercase().contains("cookie"), "{}", asked[0]);
    }

    #[test]
    fn github_is_asked_itself_when_the_counter_fails() {
        let (at, h) = played(&["HTTP/1.1 503 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n[7]"]);
        let (r, reached) = ask::<Vec<u32>>(&format!("{at}direct"), Some(format!("{at}counter")), 100, "list");
        assert_eq!((r, reached), (Ok(vec![7]), true));
        assert!(h.join().unwrap()[1].starts_with("GET /direct "));
        // Not there at all: not counted, so the next one of the day is.
        let (at, h) = played(&["HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n[7]"]);
        let (r, reached) = ask::<Vec<u32>>(&format!("{at}direct"), Some("http://127.0.0.1:1/counter".into()), 100, "list");
        assert_eq!((r, reached), (Ok(vec![7]), false));
        assert!(h.join().unwrap()[0].starts_with("GET /direct "));
    }

    #[test]
    fn feed_signature() {
        let mut f = Feed {
            version: "0.0.1".into(),
            url: "https://github.com/deskboxes/deskboxes/releases/download/v0.0.1/DeskboxesSetup.exe".into(),
            sha256: "0".repeat(64),
            size: 1,
            signature: "ZDUPf2zhx8ylKESv9AW8himP820L1fUdbvNOQptbdGspbhT0bie6W/G7JL969SeP4ghVEl+z4EARW79mfVncJA==".into(),
        };
        assert!(f.verified().is_ok());
        f.size = 2;
        assert!(f.verified().is_err());
        f.size = 1;
        f.url.push('x');
        assert!(f.verified().is_err());
        f.url.pop();
        f.signature.clear();
        assert!(std::env::var_os("DBX_UPDATE_FEED").is_some() || f.verified().is_err());
    }

    #[test]
    fn sha256_vectors() {
        let h = |s: &[u8]| {
            let mut x = sha256::Sha256::new();
            x.update(s);
            sha256::hex(&x.finish())
        };
        assert_eq!(h(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(h(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(h(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        // In pieces of odd sizes, as a download arrives.
        let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut x = sha256::Sha256::new();
        for c in data.chunks(997) {
            x.update(c);
        }
        assert_eq!(sha256::hex(&x.finish()), h(&data));
    }

    #[test]
    fn versions() {
        assert!(newer("0.2.0", "0.1.0"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("v1.0", "0.99.99"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
        assert!(newer("0.2.0", "0.2.0-rc.1"));
        assert!(!newer("0.2.0-rc.1", "0.2.0"));
        assert!(newer("0.2.0-rc.10", "0.2.0-rc.2"));
        // Betas: 0.2.0-beta.1 < 0.2.0-beta.2 < 0.2.0, and after 0.1.9.
        assert!(newer("0.2.0-beta.2", "0.2.0-beta.1"));
        assert!(newer("0.2.0-beta.10", "0.2.0-beta.9"));
        assert!(newer("0.2.0", "0.2.0-beta.3"));
        assert!(newer("0.2.0-beta.1", "0.1.9"));
        assert!(!newer("0.2.0-beta.1", "0.2.0"));
        assert_eq!(shown("v0.2.0-beta.3"), "0.2.0 beta 3");
        assert_eq!(shown("0.2.0"), "0.2.0");
        assert_eq!(shown("0.2.0-rc.1"), "0.2.0-rc.1");
        assert!(!newer("0.2.0+build.2", "0.2.0+build.1"));
        // A beta takes its own version's release; a release doesn't take itself again.
        assert!(wanted_over("0.1.9", "0.1.9", true));
        assert!(!wanted_over("0.1.9", "0.1.9", false));
        assert!(!wanted_over("0.1.8", "0.1.9", true));
        assert!(wanted_over("0.2.0", "0.1.9", false));
    }

    #[test]
    fn newest_release_takes_betas_and_skips_drafts() {
        let r = |tag: &str, draft: bool, feed: bool| Release {
            tag_name: tag.into(),
            body: None,
            published_at: None,
            draft,
            assets: if feed { vec![Asset { name: "latest.json".into(), browser_download_url: format!("https://github.com/x/releases/download/{tag}/latest.json") }] } else { vec![] },
        };
        let list = vec![r("v0.1.9", false, true), r("v0.2.0-beta.2", false, true), r("v0.2.0-beta.3", true, true), r("v0.2.0-beta.1", false, true), r("v0.3.0", false, false)];
        assert_eq!(newest_release(&list).map(|x| x.tag_name.as_str()), Some("v0.2.0-beta.2"));
        let list = vec![r("v0.2.0-beta.2", false, true), r("v0.2.0", false, true)];
        assert_eq!(newest_release(&list).map(|x| x.tag_name.as_str()), Some("v0.2.0"));
        assert!(newest_release(&[]).is_none());
    }

    #[test]
    fn error_kinds() {
        assert_eq!(error_kind("send: 0x80072EFD"), "net");
        assert_eq!(error_kind("connect github.com: 0x80072EE7"), "net");
        assert_eq!(error_kind("no release published yet (404)"), "none");
        assert_eq!(error_kind("HTTP 500"), "server");
        assert_eq!(error_kind("SHA-256 does not match"), "file");
        assert_eq!(error_kind("latest.json: expected value"), "file");
        assert_eq!(error_kind("something odd"), "other");
    }

    #[test]
    fn fuzz_release_list() {
        let seed = r#"[{"tag_name":"v0.2.0-beta.8","body":"Notes","published_at":"2026-12-20T10:00:00Z","draft":false,"assets":[{"name":"latest.json","browser_download_url":"https://github.com/x"}]},{"tag_name":"v0.1.10","assets":[{"name":"latest.json","browser_download_url":"u"}]},{"tag_name":"v0.2.0","body":null,"assets":[]}]"#;
        deskboxes_fuzz::Fuzz::json("release_list").seed(seed).words(&["v0.2.0-beta.10", "0.2.0-rc.1", "0.2", "1.0.0+build", "latest.json", "-beta.", "v", "0.2.0-beta.99999999999999999999"]).run(|b| {
            let Ok(list) = serde_json::from_slice::<Vec<Release>>(b) else { return };
            for r in &list {
                let n = notes_of(r);
                assert!(n.date.chars().count() <= 10);
            }
            let v: Vec<&str> = list.iter().map(|r| r.tag_name.as_str()).take(6).collect();
            for a in &v {
                assert!(!newer(a, a), "{a:?} is newer than itself");
                for b in &v {
                    assert!(!(newer(a, b) && newer(b, a)), "{a:?} and {b:?} are each newer");
                    for c in &v {
                        assert!(!(newer(a, b) && newer(b, c)) || newer(a, c), "{a:?} > {b:?} > {c:?}");
                    }
                }
            }
            if let Some(best) = newest_release(&list) {
                assert!(list.iter().filter(|r| !r.draft && r.assets.iter().any(|a| a.name == "latest.json")).all(|r| !newer(&r.tag_name, &best.tag_name)), "not the newest");
            }
        });
    }

    #[test]
    fn fuzz_update_feed() {
        let seed = r#"{"version":"0.2.0-beta.9","url":"https://github.com/deskboxes/deskboxes/releases/download/v0.2.0-beta.9/DeskboxesSetup.exe","sha256":"00","size":1,"signature":"AAAA"}"#;
        deskboxes_fuzz::Fuzz::json("update_feed").seed(seed).words(&["==", "+/", "..\\", "0.2.0"]).run(|b| {
            if let Ok(f) = serde_json::from_slice::<Feed>(b) {
                if let Some(sig) = base64(&f.signature) {
                    assert!(!verify_p256(UPDATE_KEY, f.signed_text().as_bytes(), &sig), "taken without the key");
                }
                wanted(&f.version);
                shown(&f.version);
            }
            let _ = serde_json::from_slice::<State>(b);
        });
    }

    /// The digest does not depend on the pieces the data comes in, and is Windows' own.
    #[test]
    fn fuzz_sha256() {
        use windows::Win32::Security::Cryptography::*;
        deskboxes_fuzz::Fuzz::bytes("sha256").seed([5u8; 130]).max_len(400).run(|b| {
            let mut h = sha256::Sha256::new();
            for piece in b.chunks(1 + b.first().copied().unwrap_or(0) as usize) {
                h.update(piece);
            }
            let mut theirs = [0u8; 32];
            assert!(unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut theirs) }.is_ok());
            assert_eq!(h.finish()[..], theirs[..]);
        });
    }
}
