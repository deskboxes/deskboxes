//! The opt-in usage ping (docs/PRIVACY.md): one small HTTPS POST a day with a random install ID
//! and the version, and one when the user turns it on in setup. Off unless the user turned it on;
//! callers enforce that choice before sending. With beta versions on (which turns it on: their
//! condition), it also says how many times each part crashed since the last one (`count_crash`).

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

/// Production endpoint for usage pings. An empty URL disables sending.
pub const URL: &str = "https://deskboxes-telemetry.n0tfuzzs.workers.dev/ping";

/// Setup's answer (HKCU key, text value), taken over by Deskboxes when it starts: the install ID
/// if the user turned the ping on, "" if not.
pub const SETUP_VALUE: (&str, &str) = (crate::nilesoft::SETUP_VALUE.0, "Telemetry");

/// `URL`, or a test server on this PC (`DBX_TELEMETRY_URL`, http://127.0.0.1 only).
fn url() -> String {
    match std::env::var("DBX_TELEMETRY_URL") {
        Ok(u) if u.starts_with("http://127.0.0.1:") => u,
        _ => URL.to_string(),
    }
}

/// A random install ID (UUID version 4). Empty if Windows can't make one.
pub fn new_id() -> String {
    let Ok(g) = windows::core::GUID::new() else { return String::new() };
    let h = format!("{:032x}", g.to_u128());
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// Looks like `new_id`'s (an answer read back from the registry).
pub fn is_id(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}

/// What is sent, exactly. Settings › General › See what's sent shows this very text. `crashes`
/// (beta versions on): how many times each part crashed since the last ping.
pub fn payload(id: &str, version: &str, installed: bool, crashes: Option<Crashes>) -> String {
    let (id, version) = (serde_json::json!(id), serde_json::json!(version));
    let crashed = crashes.map_or(String::new(), |[d, m, s, w]| format!(",\"crashes\":{{\"desktop\":{d},\"menus\":{m},\"settings\":{s},\"widgets\":{w}}}"));
    if installed {
        format!("{{\"id\":{id},\"version\":{version},\"event\":\"installed\"{crashed}}}")
    } else {
        format!("{{\"id\":{id},\"version\":{version}{crashed}}}")
    }
}

/// Send one ping. Ok(false): there is no endpoint, nothing was sent. Blocks (15 s at most per
/// step): never call it on a window's thread.
pub fn send(id: &str, version: &str, installed: bool, crashes: Option<Crashes>) -> Result<bool, String> {
    let u = url();
    if u.is_empty() || id.is_empty() {
        return Ok(false);
    }
    post(&u, &payload(id, version, installed, crashes)).map(|_| true)
}

// ------------------------------------------------------------------ crashes (beta versions)

/// Crashes since the last ping that told of them: the desktop (the core: restarted by the
/// watchdog after it crashed or hung), the menus and Settings (the shell host ending badly, with
/// Settings open in it or not), the widgets (their process ended by itself, or was ended because it
/// did not answer).
pub type Crashes = [u32; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Desktop,
    Menus,
    Settings,
    Widgets,
}

/// The core's exit code when it asks its watchdog to start it again on purpose (after importing
/// a layout): not a crash, so not counted as one.
pub const RESTART_EXIT: u32 = 75;

const PARTS: [(Part, &str); 4] =
    [(Part::Desktop, "crashes-desktop"), (Part::Menus, "crashes-menus"), (Part::Settings, "crashes-settings"), (Part::Widgets, "crashes-widgets")];

/// Where Deskboxes keeps them, as the watchdog finds it (the core's own update folder: the same
/// one in an installed copy).
pub fn crash_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Deskboxes").join("update")
}

fn read_count(path: &std::path::Path) -> u32 {
    std::fs::read_to_string(path).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// One more crash of `part`. (Each part's file has one writer: the watchdog the desktop's, the
/// core the others'.)
pub fn count_crash(dir: &std::path::Path, part: Part) {
    let Some((_, name)) = PARTS.iter().find(|(p, _)| *p == part) else { return };
    let path = dir.join(name);
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(&path, read_count(&path).saturating_add(1).min(9999).to_string());
}

pub fn crashes(dir: &std::path::Path) -> Crashes {
    PARTS.map(|(_, name)| read_count(&dir.join(name)).min(1000))
}

/// The ones a ping told of are forgotten (not those that came meanwhile); `None`: all of them.
pub fn forget_crashes(dir: &std::path::Path, told: Option<Crashes>) {
    for (k, (_, name)) in PARTS.iter().enumerate() {
        let path = dir.join(name);
        let left = told.map_or(0, |t| read_count(&path).saturating_sub(t[k]));
        if left == 0 {
            let _ = std::fs::remove_file(&path);
        } else {
            let _ = std::fs::write(&path, left.to_string());
        }
    }
}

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

/// POST `body` as JSON: HTTPS only (plain http to this PC, for tests), no cookies, no sign-in,
/// and no redirects (what is sent goes to `URL` and nowhere else).
fn post(url: &str, body: &str) -> Result<(), String> {
    let (secure, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(r), _) => (true, r),
        (_, Some(r)) => (false, r),
        _ => return Err("not an http(s) address".into()),
    };
    let (hostport, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "bad port")?),
        None => (hostport, if secure { 443 } else { 80 }),
    };
    if !secure && host != "127.0.0.1" {
        return Err("only sent over HTTPS".into());
    }
    unsafe {
        let last = |what: &str| format!("{what}: {}", windows::core::Error::from_thread());
        // (The same agent for every version: the version is only in the body.)
        let s = H(WinHttpOpen(w!("Deskboxes"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() {
            return Err(last("WinHttpOpen"));
        }
        let _ = WinHttpSetTimeouts(s.0, 15_000, 15_000, 15_000, 15_000);
        let hh = HSTRING::from(host);
        let c = H(WinHttpConnect(s.0, PCWSTR(hh.as_ptr()), port, 0));
        if c.0.is_null() {
            return Err(last("connect"));
        }
        let hp = HSTRING::from(path.as_str());
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = H(WinHttpOpenRequest(c.0, w!("POST"), PCWSTR(hp.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
        if r.0.is_null() {
            return Err(last("request"));
        }
        let off = (WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION).to_ne_bytes();
        WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&off)).map_err(|e| format!("options: {e}"))?;
        let headers: Vec<u16> = "Content-Type: application/json\r\n".encode_utf16().collect();
        WinHttpSendRequest(r.0, Some(&headers), Some(body.as_ptr() as _), body.len() as u32, body.len() as u32, 0).map_err(|e| format!("send: {e}"))?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|e| format!("receive: {e}"))?;
        let mut code = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as *mut _), &mut len, std::ptr::null_mut()).map_err(|e| format!("status: {e}"))?;
        if (200..300).contains(&code) {
            Ok(())
        } else {
            Err(format!("HTTP {code}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_random_v4_uuids() {
        let (a, b) = (new_id(), new_id());
        assert!(is_id(&a) && is_id(&b), "{a} {b}");
        assert_ne!(a, b);
        assert_eq!(&a[14..15], "4");
        assert!(!is_id("") && !is_id("not an id") && !is_id(&a[1..]));
    }

    #[test]
    fn payload_is_the_id_and_the_version_only() {
        assert_eq!(payload("x", "0.1.9", false, None), r#"{"id":"x","version":"0.1.9"}"#);
        assert_eq!(payload("x", "0.1.9", true, None), r#"{"id":"x","version":"0.1.9","event":"installed"}"#);
        let v: serde_json::Value = serde_json::from_str(&payload("x", "0.1.9", false, None)).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 2);
    }

    #[test]
    fn a_beta_says_how_often_each_part_crashed() {
        let p = payload("x", "0.2.0-beta.1", false, Some([1, 0, 2, 3]));
        assert_eq!(p, r#"{"id":"x","version":"0.2.0-beta.1","crashes":{"desktop":1,"menus":0,"settings":2,"widgets":3}}"#);
        let v: serde_json::Value = serde_json::from_str(&p).unwrap();
        assert_eq!(v["crashes"]["settings"], 2);
    }

    #[test]
    fn crashes_are_counted_and_forgotten_once_told() {
        let dir = std::env::temp_dir().join(format!("dbx-crashes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(crashes(&dir), [0, 0, 0, 0]);
        count_crash(&dir, Part::Desktop);
        count_crash(&dir, Part::Settings);
        count_crash(&dir, Part::Settings);
        let told = crashes(&dir);
        assert_eq!(told, [1, 0, 2, 0]);
        // One more while the ping was on its way: kept for the next one.
        count_crash(&dir, Part::Settings);
        forget_crashes(&dir, Some(told));
        assert_eq!(crashes(&dir), [0, 0, 1, 0]);
        forget_crashes(&dir, None);
        assert_eq!(crashes(&dir), [0, 0, 0, 0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_sent_without_an_endpoint_or_an_id() {
        if std::env::var_os("DBX_TELEMETRY_URL").is_none() && URL.is_empty() {
            assert_eq!(send("x", "0.1.9", false, None), Ok(false));
        }
        assert_eq!(send("", "0.1.9", false, None), Ok(false));
        assert!(post("http://example.com/", "{}").is_err());
        assert!(post("ftp://example.com/", "{}").is_err());
    }

    /// One whole request, as a server on this PC gets it.
    #[test]
    fn the_request_holds_nothing_else() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            while !got.ends_with(b"}") {
                let n = s.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            s.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8(got).unwrap()
        });
        post(&format!("http://127.0.0.1:{port}/ping"), &payload("x", "0.1.9", false, None)).unwrap();
        let got = server.join().unwrap();
        let (head, body) = got.split_once("\r\n\r\n").unwrap();
        assert_eq!(body, r#"{"id":"x","version":"0.1.9"}"#);
        let mut lines = head.lines();
        assert_eq!(lines.next(), Some("POST /ping HTTP/1.1"));
        let mut names: Vec<String> = lines.map(|h| h.split(':').next().unwrap().to_ascii_lowercase()).collect();
        names.sort();
        assert_eq!(names, ["connection", "content-length", "content-type", "host", "user-agent"]);
        assert!(head.contains("User-Agent: Deskboxes\r\n"), "{head}");
    }
}
