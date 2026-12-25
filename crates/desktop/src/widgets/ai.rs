//! AI usage from Claude Code, the Claude desktop app, and Codex.

use super::{
    data::{post_widget, Got},
    gfx::{self, Face},
    on, size_of, Look, Part,
};
use crate::app::App;
use deskboxes_core::{cal, Rect, Widget};
use deskboxes_render::{self as r, rgba, Color, Dc};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Service {
    Claude,
    Codex,
}

impl Service {
    pub(super) const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    pub(super) fn opt(self) -> &'static str {
        match self {
            Self::Claude => "aiClaude",
            Self::Codex => "aiCodex",
        }
    }

    /// On unless it was turned off in Settings (it shows only when signed in to on this PC).
    pub(super) fn wanted(self, w: &Widget) -> bool {
        on(w, self.opt(), true)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Claude => "wClaude",
            Self::Codex => "wCodex",
        }
    }

    fn sign_in(self) -> &'static str {
        match self {
            Self::Claude => "wClaudeSignIn",
            Self::Codex => "wCodexSignIn",
        }
    }

    fn expired(self) -> &'static str {
        match self {
            Self::Claude => "wClaudeExpired",
            Self::Codex => "wCodexExpired",
        }
    }

    fn cli_file(self) -> Option<PathBuf> {
        let home = PathBuf::from(std::env::var_os("USERPROFILE")?);
        Some(home.join(match self {
            Self::Claude => ".claude/.credentials.json",
            Self::Codex => ".codex/auth.json",
        }))
    }

    fn history_file(self) -> Option<PathBuf> {
        match self {
            Self::Claude => Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Claude/plan-usage-history.json")),
            Self::Codex => None,
        }
    }

    fn bar_color(self, percent: f64, look: &Look) -> Color {
        // (Not `look.down`: that is a color for small numbers, nearly white as a thick line.)
        if percent >= 90.0 {
            if look.light { rgba(196, 43, 28, 1.0) } else { rgba(255, 99, 88, 1.0) }
        } else if percent >= 75.0 {
            if look.light {
                rgba(162, 97, 0, 1.0)
            } else {
                rgba(247, 185, 74, 1.0)
            }
        } else {
            match self {
                Self::Claude => CLAUDE_CLAY,
                Self::Codex => look.accent,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum WindowKind {
    Session,
    Week,
    Opus,
    Hours(u64),
}

impl WindowKind {
    /// Its column: the hours, the week, Opus's own week.
    fn rank(self) -> u8 {
        match self {
            Self::Session | Self::Hours(_) => 0,
            Self::Week => 1,
            Self::Opus => 2,
        }
    }
}

/// "team" as "Team".
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// A Store app's install folder, by its package name's start (the newest installed).
fn package_root(prefixes: &[&str]) -> Option<PathBuf> {
    const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    let name = deskboxes_shell::reg::subkeys(PACKAGES).into_iter().filter(|k| prefixes.iter().any(|p| k.starts_with(p))).max()?;
    deskboxes_shell::reg::get_string(&format!(r"{PACKAGES}\{name}"), "PackageRootFolder").map(PathBuf::from)
}

/// A service's own logo as its app shows it: the Claude app's icon (its own installer or the
/// Store's), the Codex app's cloud with a prompt (in the app's bundle: its Store tiles are
/// OpenAI's knot). None: the app is not installed (the drawn mark instead).
fn logo_image(service: Service) -> Option<deskboxes_core::snapshot::IconImage> {
    match service {
        Service::Claude => {
            let ico = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AnthropicClaude").join("app.ico");
            let file = if ico.is_file() {
                ico
            } else {
                let root = package_root(&["Claude_", "AnthropicPBC.Claude_", "Anthropic.Claude_"])?;
                ["assets", "Assets", "images", "Images"].iter().find_map(|d| {
                    ["Square44x44Logo.targetsize-256_altform-unplated.png", "Square44x44Logo.png"].iter().map(|f| root.join(d).join(f)).find(|p| p.is_file())
                })?
            };
            super::data::decode_icon(&file, 64).ok()
        }
        Service::Codex => {
            let asar = package_root(&["OpenAI.Codex_"])?.join("app").join("resources").join("app.asar");
            let png = asar_file(&asar, b"\"codex-app-ga-logo.", 1 << 20)?;
            super::data::decode_bytes(&png, (64, 64)).ok()
        }
    }
}

/// A file from an Electron app's bundle (`.asar`: an 16-byte head, its index as JSON, then the
/// files), the first whose name starts with `name` (`"` and its start). The index is searched,
/// not read as JSON: it is megabytes, the file one entry.
fn asar_file(asar: &Path, name: &[u8], max: u64) -> Option<Vec<u8>> {
    file_in(std::fs::File::open(asar).ok()?, name, max)
}

fn file_in(mut f: impl std::io::Read + std::io::Seek, name: &[u8], max: u64) -> Option<Vec<u8>> {
    let mut head = [0u8; 16];
    f.read_exact(&mut head).ok()?;
    let word = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]) as u64;
    let (index_size, json_len) = (word(4), word(12));
    if json_len > 64 << 20 || json_len + 8 > index_size + 8 {
        return None;
    }
    let mut index = vec![0u8; json_len as usize];
    f.read_exact(&mut index).ok()?;
    let at = index.windows(name.len()).position(|w| w == name)?;
    // The entry after the name: {"size":N,"offset":"M",...} (in either order).
    let rest = &index[at..(at + 400).min(index.len())];
    // (Cut off in the middle of a letter, maybe.)
    let rest = String::from_utf8_lossy(rest);
    let entry = rest.split_once('{')?.1.split_once('}')?.0;
    let num = |key: &str| -> Option<u64> {
        let s = &entry[entry.find(key)? + key.len()..];
        let s = s.trim_start_matches([':', '"', ' ']);
        s[..s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len())].parse().ok()
    };
    let (size, offset) = (num("\"size\"")?, num("\"offset\"")?);
    if size == 0 || size > max {
        return None;
    }
    f.seek(std::io::SeekFrom::Start(offset.checked_add(8 + index_size)?)).ok()?;
    let mut out = vec![0u8; size as usize];
    f.read_exact(&mut out).ok()?;
    Some(out)
}

const CLAUDE_CLAY: Color = Color { r: 217.0 / 255.0, g: 119.0 / 255.0, b: 87.0 / 255.0, a: 1.0 };
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 24 * HOUR_MS;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Limit {
    kind: WindowKind,
    percent: f64,
    reset: Option<u64>,
}

#[derive(Default)]
struct Usage {
    limits: Vec<Limit>,
    plan: String,
    sampled_at_ms: Option<u64>,
}

impl Usage {
    /// Told more than a day ago.
    fn old(&self, now_ms: u64) -> bool {
        self.sampled_at_ms.is_some_and(|t| now_ms.saturating_sub(t) > DAY_MS)
    }

    fn percent(&self, limit: &Limit, now_ms: u64) -> Option<f64> {
        let max_age = match limit.kind {
            WindowKind::Session => 5 * HOUR_MS,
            WindowKind::Week => 7 * DAY_MS,
            _ => return Some(limit.percent),
        };
        let stale = self.sampled_at_ms.is_some_and(|t| now_ms.saturating_sub(t) > max_age);
        (!stale).then_some(limit.percent)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Failed {
    SignIn,
    Expired,
    RateLimited,
    Request,
    History,
}

struct Reading {
    result: Result<Usage, Failed>,
    // A readable fallback must still respect the CLI endpoint's retry delay.
    retry_delay: Option<Duration>,
}

pub(crate) struct Response {
    service: Service,
    gen: u64,
    exists: bool,
    usage: Option<Reading>,
}

#[derive(Default)]
struct Poll {
    enabled: bool,
    exists: bool,
    stop: Option<Arc<AtomicBool>>,
    gen: u64,
    next: Option<Instant>,
    usage: Option<Reading>,
}

#[derive(Default)]
pub(super) struct State([Poll; 2]);

impl State {
    pub(super) fn found(&self) -> [bool; 2] {
        [self.0[0].exists, self.0[1].exists]
    }

    /// Whether it is being looked for, for the first time.
    fn looking(&self, service: Service) -> bool {
        let poll = &self.0[service as usize];
        poll.stop.is_some() && !poll.exists && poll.usage.is_none()
    }

    pub(super) fn due(&mut self, present: bool, enabled: [bool; 2], now: Instant) -> Option<Instant> {
        for service in Service::ALL {
            let i = service as usize;
            let poll = &mut self.0[i];
            if !present && poll.stop.is_none() && poll.next.is_none() && !poll.exists && poll.usage.is_none() {
                continue;
            }
            if !present || poll.enabled != enabled[i] {
                if let Some(stop) = poll.stop.take() {
                    stop.store(true, Ordering::Release);
                }
                poll.gen += 1;
                poll.enabled = enabled[i];
                poll.next = None;
                poll.usage = None;
                if !present {
                    poll.exists = false;
                    continue;
                }
            }
            if poll.stop.is_none() && poll.next.is_none_or(|t| t <= now) {
                let stop = Arc::new(AtomicBool::new(false));
                poll.stop = Some(stop.clone());
                poll.next = None;
                let (gen, enabled) = (poll.gen, poll.enabled);
                std::thread::spawn(move || {
                    // (Whether they are there. One turned off in Settings is not opened.)
                    let cli = service.cli_file().filter(|path| path.is_file());
                    let history = service.history_file().filter(|path| path.is_file());
                    let exists = cli.is_some() || history.is_some();
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    let usage = (enabled && exists).then(|| read_usage(service, cli.as_deref(), history.as_deref(), &stop));
                    if !stop.load(Ordering::Acquire) {
                        post_widget(Got::Ai(Response { service, gen, exists, usage }));
                    }
                });
            }
        }
        self.0.iter().filter_map(|p| p.next).min()
    }

    pub(super) fn got(&mut self, response: Response) {
        let poll = &mut self.0[response.service as usize];
        if poll.gen != response.gen {
            return;
        }
        poll.stop = None;
        poll.exists = response.exists;
        let delay = response.usage.as_ref().and_then(|reading| reading.retry_delay);
        poll.next = Some(Instant::now() + delay.unwrap_or(Duration::from_secs(300)));
        poll.usage = response.usage;
    }

    fn refresh(&mut self, widget: &Widget) {
        for service in Service::ALL.into_iter().filter(|s| s.wanted(widget)) {
            let poll = &mut self.0[service as usize];
            if poll.usage.as_ref().is_none_or(|reading| reading.retry_delay.is_none()) {
                poll.next = None;
            }
        }
    }
}

fn now_epoch() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn now_epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn read_usage(service: Service, cli: Option<&Path>, history: Option<&Path>, stop: &AtomicBool) -> Reading {
    let result = cli.ok_or(Failed::SignIn).and_then(|path| fetch(service, path, stop));
    let retry_delay = match result {
        Err(Failed::RateLimited) => Some(Duration::from_secs(900)),
        Err(Failed::Request) => Some(Duration::from_secs(600)),
        _ => None,
    };
    let result = result.or_else(|failed| {
        let Some(path) = history.filter(|_| !stop.load(Ordering::Acquire)) else { return Err(failed) };
        let bytes = std::fs::read(path).map_err(|_| Failed::History)?;
        let usage = claude_history(&bytes).ok_or(Failed::History)?;
        // (The app can stop writing it: last week's share is not today's. What it takes is said instead.)
        if usage.old(now_epoch_ms()) { Err(failed) } else { Ok(usage) }
    });
    Reading { result, retry_delay }
}

fn auth_value(text: &str) -> Option<&str> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic())).then_some(text)
}

fn fetch(service: Service, path: &Path, stop: &AtomicBool) -> Result<Usage, Failed> {
    let bytes = std::fs::read(path).map_err(|_| Failed::SignIn)?;
    let auth: Value = serde_json::from_slice(&bytes).map_err(|_| Failed::SignIn)?;
    let now = now_epoch();
    let (url, host, token, additional) = match service {
        Service::Claude => {
            let oauth = &auth["claudeAiOauth"];
            if !oauth.is_object() {
                return Err(Failed::SignIn);
            }
            let expiry = oauth["expiresAt"].as_u64().unwrap_or(0);
            let ended = oauth.get("loginEnded").is_some() || oauth["accessToken"].as_str().is_none_or(str::is_empty);
            if ended || expiry <= now_epoch_ms() {
                return Err(Failed::Expired);
            }
            (
                "https://api.anthropic.com/api/oauth/usage",
                "api.anthropic.com",
                oauth["accessToken"].as_str(),
                "anthropic-beta: oauth-2025-04-20\r\n".to_string(),
            )
        }
        Service::Codex => {
            let tokens = &auth["tokens"];
            let token = tokens["access_token"].as_str().ok_or(Failed::SignIn)?;
            if jwt_expiry(token).is_some_and(|exp| exp <= now) {
                return Err(Failed::Expired);
            }
            let account = tokens["account_id"].as_str().and_then(auth_value).ok_or(Failed::SignIn)?;
            ("https://chatgpt.com/backend-api/wham/usage", "chatgpt.com", Some(token), format!("ChatGPT-Account-Id: {account}\r\n"))
        }
    };
    let token = token.and_then(auth_value).ok_or(Failed::SignIn)?;
    if stop.load(Ordering::Acquire) {
        return Err(Failed::Request);
    }
    let headers = format!("Authorization: Bearer {token}\r\n{additional}");
    let bytes = crate::update::web_get_with(url, &[host], &headers).map_err(|e| match e.as_str() {
        "HTTP 429" => Failed::RateLimited,
        "HTTP 401" | "HTTP 403" => Failed::Expired,
        _ => Failed::Request,
    })?;
    let body: Value = serde_json::from_slice(&bytes).map_err(|_| Failed::Request)?;
    match service {
        Service::Claude => claude(&body),
        Service::Codex => codex(&body, now_epoch()),
    }
    .ok_or(Failed::Request)
}

// Only the JWT payload's expiry is read. The service validates the token itself.
fn jwt_expiry(token: &str) -> Option<u64> {
    let (_, rest) = token.split_once('.')?;
    let (payload, _) = rest.split_once('.')?;
    let mut bits = 0u32;
    let mut used = 0;
    let mut bytes = Vec::new();
    for byte in payload.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        used += 6;
        if used >= 8 {
            used -= 8;
            bytes.push((bits >> used) as u8);
        }
    }
    serde_json::from_slice::<Value>(&bytes).ok()?["exp"].as_u64()
}

fn iso_epoch(s: &str) -> Option<u64> {
    if !s.is_ascii() {
        return None;
    }
    let (date, time) = s.split_once('T')?;
    let (y, m, d) = cal::parse_date(date)?;
    let day = cal::days(y, m, d);
    if cal::date(day) != (y, m, d) || time.get(2..3)? != ":" || time.get(5..6)? != ":" {
        return None;
    }
    let (h, min, sec): (i64, i64, i64) = (time.get(..2)?.parse().ok()?, time.get(3..5)?.parse().ok()?, time.get(6..8)?.parse().ok()?);
    if !(0..24).contains(&h) || !(0..60).contains(&min) || !(0..60).contains(&sec) {
        return None;
    }
    let tz = time.get(8..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match tz.as_bytes() {
        b"Z" => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let (h, m): (i64, i64) = (tz[1..3].parse().ok()?, tz[4..6].parse().ok()?);
            if !(0..24).contains(&h) || !(0..60).contains(&m) {
                return None;
            }
            (h * 3600 + m * 60) * if *sign == b'+' { 1 } else { -1 }
        }
        _ => return None,
    };
    u64::try_from(day * 86_400 + h * 3600 + min * 60 + sec - offset).ok()
}

fn claude(body: &Value) -> Option<Usage> {
    let limits: Vec<_> = [("five_hour", WindowKind::Session), ("seven_day", WindowKind::Week), ("seven_day_opus", WindowKind::Opus)]
        .into_iter()
        .filter_map(|(key, kind)| {
            let window = &body[key];
            Some(Limit { kind, percent: window["utilization"].as_f64()?, reset: window["resets_at"].as_str().and_then(iso_epoch) })
        })
        .collect();
    (!limits.is_empty()).then_some(Usage { limits, ..Usage::default() })
}

fn claude_history(bytes: &[u8]) -> Option<Usage> {
    let body: Value = serde_json::from_slice(bytes).ok()?;
    if body["version"].as_u64() != Some(2) {
        return None;
    }
    let (sampled_at_ms, sample) = body["samples"]
        .as_array()?
        .iter()
        .filter_map(|sample| Some((sample["t"].as_u64().filter(|&t| t > 0)?, sample)))
        .max_by_key(|&(t, _)| t)?;
    let limits: Vec<_> = [("fh", WindowKind::Session), ("sd", WindowKind::Week)]
        .into_iter()
        .filter_map(|(key, kind)| {
            let percent = sample["u"][key].as_f64().filter(|p| (0.0..=100.0).contains(p))?;
            Some(Limit { kind, percent, reset: None })
        })
        .collect();
    (!limits.is_empty()).then_some(Usage { limits, sampled_at_ms: Some(sampled_at_ms), ..Usage::default() })
}

fn codex(body: &Value, now: u64) -> Option<Usage> {
    let limits: Vec<_> = ["primary_window", "secondary_window"]
        .into_iter()
        .enumerate()
        .filter_map(|(i, key)| {
            let window = &body["rate_limit"][key];
            let kind = match window["limit_window_seconds"].as_u64() {
                Some(604_800) => WindowKind::Week,
                Some(s) if s != 18_000 && s >= 3600 => WindowKind::Hours(s / 3600),
                None if i == 1 => WindowKind::Week,
                _ => WindowKind::Session,
            };
            let reset = window["reset_at"].as_u64().filter(|&t| t > 0).or_else(|| now.checked_add(window["reset_after_seconds"].as_u64()?));
            Some(Limit { kind, percent: window["used_percent"].as_f64()?, reset })
        })
        .collect();
    (!limits.is_empty()).then(|| Usage {
        limits,
        plan: body["plan_type"].as_str().unwrap_or("").to_string(),
        ..Usage::default()
    })
}

/// `at` cut into `n` equal parts one under the other, or side by side with `gap` between them.
fn part(at: Rect, n: usize, i: usize, across: bool, gap: f32) -> Rect {
    let (n, i) = (n.max(1) as f32, i as f32);
    if across {
        let w = (at.w - gap * (n - 1.0)) / n;
        Rect::new(at.x + i * (w + gap), at.y, w, at.h)
    } else {
        let h = (at.h - gap * (n - 1.0)) / n;
        Rect::new(at.x, at.y + i * (h + gap), at.w, h)
    }
}

/// Bar `i` of `n` one under the other in the middle of `at`: near each other however high it is.
fn stacked(at: Rect, n: usize, i: usize) -> Rect {
    let step = (at.h / n.max(1) as f32).min(56.0);
    Rect::new(at.x, at.y + (at.h - step * n as f32) / 2.0 + step * i as f32, at.w, step)
}

/// Under the heading, between the margins.
fn body_of(rc: Rect) -> Rect {
    Rect::new(12.0, 42.0, rc.w - 24.0, rc.h - 50.0)
}

/// How wide the service's logo, name and plan are, left of its limits.
const WHO: f32 = 98.0;
/// A bar with its label, and with when it resets.
const BAR: f32 = 22.0;
const BAR_RESET: f32 = 38.0;

/// Where a service's own part and its limits go in its row.
fn row_parts(row: Rect, whole: bool) -> (Rect, Rect) {
    if whole {
        // (Alone on the large one: over its rings.)
        (Rect::new(row.x, row.y, row.w, 40.0), Rect::new(row.x, row.y + 44.0, row.w, row.h - 44.0))
    } else {
        (Rect::new(row.x, row.y, WHO, row.h), Rect::new(row.x + WHO + 12.0, row.y, row.w - WHO - 12.0, row.h))
    }
}

impl App {
    /// The services shown: those signed in to on this PC, but for any turned off in Settings.
    fn ai_shown(&self, w: &Widget) -> Vec<Service> {
        Service::ALL.into_iter().filter(|s| s.wanted(w) && self.wid.ai.found()[*s as usize]).collect()
    }

    pub(super) fn ai_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        // (Both turned off: its settings.)
        let off = !Service::ALL.iter().any(|s| s.wanted(w));
        vec![(rc, if off { Part::Setup } else { Part::Tool(2) })]
    }

    pub(super) fn ai_click(&mut self, w: &Widget, part: Part) {
        if part == Part::Setup {
            self.widget_customize(w.id);
        } else if part == Part::Tool(2) {
            if self.moves(w) {
                self.anim_start(w.id, "refresh", 0.4);
            }
            self.wid.ai.refresh(w);
            self.widget_tick();
        }
    }

    pub(super) fn paint_ai(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let services = self.ai_shown(w);
        let right = rc.w - if services.is_empty() { 12.0 } else { 34.0 };
        self.widget_heading(dc, "wAi", "\u{E945}", right, look)?;
        let compact = size_of(w) == "s";
        let body = Rect::new(0.0, 39.0, rc.w, rc.h - 39.0);
        if services.is_empty() {
            return self.paint_ai_none(dc, w, body, look);
        }

        // The entire tile refreshes on click. Hint at that action on hover.
        let hot = self.widget_hot(w.id, Part::Tool(2));
        let show = hot.max(1.0 - super::ease_in_out(self.anim_t(w.id, "refresh")));
        if show > 0.0 {
            self.widget_refresh(dc, w.id, rc.w - 20.0, 21.0, gfx::alpha(look.fg, show))?;
        }

        let now_ms = now_epoch_ms();
        let (body, count) = (body_of(rc), services.len());
        // The limits any of them has, in this order: each kind has its column, the same for all.
        let mut kinds: Vec<u8> = services.iter().filter_map(|s| self.ai_result(*s)?.as_ref().ok()).flat_map(|u| u.limits.iter().map(|l| l.kind.rank())).collect();
        kinds.sort_unstable();
        kinds.dedup();
        for (i, service) in services.into_iter().enumerate() {
            let row = part(body, count, i, false, if compact { 6.0 } else { 0.0 });
            if i > 0 && !compact {
                r::fill_rect(dc, r::rect(row.x, row.y, row.w, 1.0), look.line)?;
            }
            let usage = match self.ai_result(service) {
                Some(Ok(usage)) => Ok(usage),
                Some(Err(Failed::SignIn)) => Err(service.sign_in()),
                Some(Err(Failed::Expired)) => Err(service.expired()),
                Some(Err(Failed::RateLimited)) => Err("wRateLimited"),
                Some(Err(Failed::Request)) => Err("wRequestFailed"),
                Some(Err(Failed::History)) => Err("wClaudeHistoryUnavailable"),
                None => Err("wLoading"),
            };
            if let (Err(key), 1) = (usage, count) {
                return self.ai_empty(dc, key, "", Rect::new(0.0, 39.0, rc.w, rc.h - 39.0), look, &[service]);
            }
            if compact {
                self.ai_small(dc, service, usage, now_ms, row, count == 1, look)?;
                continue;
            }
            let (large, alone) = (size_of(w) == "l", count == 1);
            let (who, area) = row_parts(row, large && alone);
            self.ai_who(dc, service, usage.ok(), now_ms, who, look)?;
            let usage = match usage {
                Ok(usage) => usage,
                Err(key) => {
                    self.ai_says(dc, key, area, look)?;
                    continue;
                }
            };
            for limit in &usage.limits {
                let col = kinds.iter().position(|k| *k == limit.kind.rank()).unwrap_or(0);
                if large {
                    let cell = part(area, kinds.len(), col, true, 10.0);
                    self.ai_ring(dc, service, usage, limit, now_ms, cell, if alone { 64.0 } else { 37.0 }, look)?;
                } else {
                    // (One alone: its bars one under the other, as wide as there is room for.)
                    let cell = if alone { stacked(area, kinds.len(), col) } else { part(area, kinds.len(), col, true, 14.0) };
                    self.ai_bar(dc, service, usage, limit, now_ms, cell, look)?;
                }
            }
        }
        Ok(())
    }

    fn ai_result(&self, service: Service) -> Option<&Result<Usage, Failed>> {
        self.wid.ai.0[service as usize].usage.as_ref().map(|reading| &reading.result)
    }

    /// Neither service to show: not looked for yet, not signed in to here, or turned off.
    fn paint_ai_none(&self, dc: &Dc, w: &Widget, body: Rect, look: &Look) -> r::R<()> {
        let wanted: Vec<Service> = Service::ALL.into_iter().filter(|s| s.wanted(w)).collect();
        match wanted.as_slice() {
            [] => self.ai_empty(dc, "wAiOff", "wAiPick", body, look, &Service::ALL),
            _ if wanted.iter().any(|s| self.wid.ai.looking(*s)) => self.ai_empty(dc, "wLoading", "", body, look, &wanted),
            [one] => self.ai_empty(dc, one.sign_in(), "", body, look, &wanted),
            _ => self.ai_empty(dc, "wAiSignIn", "", body, look, &wanted),
        }
    }

    /// Whose limits: the logo, the name and under it the plan (or how old the numbers are).
    fn ai_who(&self, dc: &Dc, service: Service, usage: Option<&Usage>, now_ms: u64, at: Rect, look: &Look) -> r::R<()> {
        let mid = at.y + at.h / 2.0;
        self.ai_mark(dc, service, (at.x + 14.0, mid), 12.0, look.fg)?;
        let (x, w) = (at.x + 36.0, at.w - 36.0);
        let under = usage.map(|u| u.sampled_at_ms.map_or_else(|| capital(&u.plan), |t| self.ai_sample_age(t, now_ms, w))).unwrap_or_default();
        let y = if under.is_empty() { mid + 5.0 } else { mid - 2.0 };
        self.text(dc, self.widget_label(service.name()), Face::Text, 13.5, 600, x, y, 0.0, w, look.fg)?;
        self.text(dc, &under, Face::Text, 11.0, 400, x, mid + 13.0, 0.0, w, look.fg2).map(|_| ())
    }

    /// Why there are no numbers, where they would be.
    fn ai_says(&self, dc: &Dc, key: &str, at: Rect, look: &Look) -> r::R<()> {
        let lines = (self.text_width(self.widget_label(key), Face::Text, 11.0, 400) / (at.w * 0.9)).ceil().max(1.0);
        let y = at.y + ((at.h - 15.0 * lines) / 2.0).max(0.0);
        self.widget_copy_lines(dc, key, Rect::new(at.x, y, at.w, at.bottom() - y), look)
    }

    fn ai_percent(&self, percent: Option<f64>) -> String {
        percent.map_or_else(|| self.widget_label("wAiUnknown").to_string(), |p| format!("{p:.0}%"))
    }

    /// When it resets, in as many words as fit in `w`.
    fn ai_resets(&self, limit: &Limit, now_ms: u64, w: f32) -> String {
        let Some(t) = limit.reset else { return String::new() };
        let whole = self.ai_reset_caption(t, now_ms / 1_000);
        if self.text_width(&whole, Face::Text, 10.5, 400) <= w { whole } else { self.ai_reset_when(t, now_ms / 1_000) }
    }

    /// The limit's name, the short one where the whole does not fit in `w`.
    fn ai_label(&self, limit: &Limit, size: f32, w: f32) -> String {
        let whole = self.ai_window_label(limit);
        if self.text_width(&whole, Face::Text, size, 500) <= w { whole } else { self.ai_short_label(limit) }
    }

    /// One limit as a bar, in the middle of `at`.
    #[allow(clippy::too_many_arguments)]
    fn ai_bar(&self, dc: &Dc, service: Service, usage: &Usage, limit: &Limit, now_ms: u64, at: Rect, look: &Look) -> r::R<()> {
        // (All of them as high, with or without a reset time: the bars stay in line.)
        let any = usage.limits.iter().any(|l| l.reset.is_some());
        let y = at.y + (at.h - if any { BAR_RESET } else { BAR }) / 2.0;
        let percent = usage.percent(limit, now_ms);
        let value = self.ai_percent(percent);
        let vw = self.text_width(&value, Face::Text, 13.0, 600).ceil() + 2.0;
        self.text(dc, &self.ai_label(limit, 11.5, at.w - vw - 6.0), Face::Text, 11.5, 500, at.x, y + 11.0, 0.0, at.w - vw - 6.0, look.fg2)?;
        self.text(dc, &value, Face::Text, 13.0, 600, at.right(), y + 11.0, 1.0, vw, if percent.is_some() { look.fg } else { look.fg2 })?;
        let p = percent.unwrap_or(0.0);
        super::widget_bar(dc, Rect::new(at.x, y + 17.0, at.w, 5.0), p as f32 / 100.0, service.bar_color(p, look), look)?;
        self.text(dc, &self.ai_resets(limit, now_ms, at.w), Face::Text, 10.5, 400, at.x, y + BAR_RESET - 1.0, 0.0, at.w, look.fg2).map(|_| ())
    }

    /// One limit as a ring at most `most` in radius, its name and when it resets under it.
    #[allow(clippy::too_many_arguments)]
    fn ai_ring(&self, dc: &Dc, service: Service, usage: &Usage, limit: &Limit, now_ms: u64, at: Rect, most: f32, look: &Look) -> r::R<()> {
        let under = if usage.limits.iter().any(|l| l.reset.is_some()) { 34.0 } else { 20.0 };
        let radius = most.min(at.w / 2.0 - 3.0).min((at.h - under) / 2.0 - 4.0).max(8.0);
        let (cx, cy) = (at.x + at.w / 2.0, at.y + (at.h - under) / 2.0);
        let percent = usage.percent(limit, now_ms);
        let p = percent.unwrap_or(0.0);
        self.widget_ring(dc, cx, cy, radius, p as f32 / 100.0, service.bar_color(p, look), look)?;
        let size = (radius * 0.46).clamp(11.0, 24.0);
        self.text(dc, &self.ai_percent(percent), Face::Display, size, 600, cx, cy + size * 0.36, 0.5, radius * 1.7, if percent.is_some() { look.fg } else { look.fg2 })?;
        let y = cy + radius + 18.0;
        self.text(dc, &self.ai_label(limit, 12.0, at.w), Face::Text, 12.0, 600, cx, y, 0.5, at.w, look.fg)?;
        self.text(dc, &self.ai_resets(limit, now_ms, at.w), Face::Text, 10.5, 400, cx, y + 15.0, 0.5, at.w, look.fg2).map(|_| ())
    }

    fn ai_empty(&self, dc: &Dc, key: &str, more: &str, at: Rect, look: &Look, services: &[Service]) -> r::R<()> {
        let more = if more.is_empty() { "" } else { self.widget_label(more) };
        self.widget_empty_text(dc, self.widget_label(key), more, at, look, |cx, cy| {
            let radius = if at.h >= 120.0 { 15.0 } else { 10.0 };
            let offset = if services.len() == 2 { radius + 5.0 } else { 0.0 };
            for (i, &service) in services.iter().enumerate() {
                let x = cx + offset * (2.0 * i as f32 - 1.0);
                self.ai_mark(dc, service, (x, cy), radius, look.fg)?;
            }
            Ok(())
        })
    }

    /// The service's own logo where its app is installed (read once per graphics device).
    fn ai_logo(&self, service: Service) -> Option<r::Bitmap> {
        let i = (service == Service::Codex) as usize;
        if let Some(b) = &self.wid.ai_logos.borrow()[i] {
            return b.clone();
        }
        let b = logo_image(service).and_then(|img| self.gpu.bitmap(&img).ok());
        self.wid.ai_logos.borrow_mut()[i] = Some(b.clone());
        b
    }

    fn ai_mark(&self, dc: &Dc, service: Service, (x, y): (f32, f32), radius: f32, fg: Color) -> r::R<()> {
        if let Some(b) = self.ai_logo(service) {
            let s = radius * 2.3;
            r::draw_bitmap(dc, &b, r::rect(x - s / 2.0, y - s / 2.0, s, s), fg.a.max(0.6));
            return Ok(());
        }
        let style = &self.shapes()?.round;
        match service {
            Service::Claude => {
                for i in 0..6 {
                    let angle = i as f32 * std::f32::consts::PI / 6.0;
                    let (dy, dx) = angle.sin_cos();
                    let (dx, dy) = (dx * radius, dy * radius);
                    gfx::seg(dc, x - dx, y - dy, x + dx, y + dy, CLAUDE_CLAY, radius * 0.23, style)?;
                }
                Ok(())
            }
            Service::Codex => {
                // The Codex app's mark drawn: a cloud (round lobes), a prompt in it.
                let blue = rgba(88, 96, 255, 1.0);
                for i in 0..7 {
                    let a = i as f32 * std::f32::consts::TAU / 7.0;
                    let (s, c) = a.sin_cos();
                    r::fill_round(dc, r::rect((x + c * radius * 0.52) - (radius * 0.5), (y + s * radius * 0.52) - (radius * 0.5), 2.0 * (radius * 0.5), 2.0 * (radius * 0.5)), radius * 0.5, blue)?;
                }
                r::fill_round(dc, r::rect((x) - (radius * 0.6), (y) - (radius * 0.6), 2.0 * (radius * 0.6), 2.0 * (radius * 0.6)), radius * 0.6, blue)?;
                let ink = rgba(235, 240, 255, 1.0);
                let k = radius * 0.3;
                gfx::seg(dc, x - k * 1.3, y - k * 0.8, x - k * 0.5, y, ink, radius * 0.16, style)?;
                gfx::seg(dc, x - k * 0.5, y, x - k * 1.3, y + k * 0.8, ink, radius * 0.16, style)?;
                gfx::seg(dc, x + k * 0.2, y + k * 0.8, x + k * 1.3, y + k * 0.8, ink, radius * 0.16, style)
            }
        }
    }

    /// How old the numbers are, in as many words as fit in `w`.
    fn ai_sample_age(&self, t: u64, now_ms: u64, w: f32) -> String {
        match now_ms.saturating_sub(t) / HOUR_MS {
            0 => {
                let time = t / 1_000;
                let local = super::data::local_epoch(time).unwrap_or(time);
                let at = super::weather::clock_text((local / 60 % 1440) as u32);
                let whole = self.widget_label("wAiAsOf").replace("{time}", &at);
                if self.text_width(&whole, Face::Text, 11.0, 400) <= w { whole } else { at }
            }
            hours @ 1..=23 => self.widget_label("wAiHoursAgo").replace("{n}", &hours.to_string()),
            24..=47 => self.widget_label("wAiDayAgo").to_string(),
            hours => self.widget_label("wAiDaysAgo").replace("{n}", &(hours / 24).to_string()),
        }
    }

    fn ai_reset_caption(&self, reset: u64, now: u64) -> String {
        format!("{} {}", self.widget_label("wResetsOn"), self.ai_reset_when(reset, now))
    }

    /// When a limit resets: the time today, else the day's short name and the time.
    fn ai_reset_when(&self, reset: u64, now: u64) -> String {
        let local = super::data::local_epoch(reset).unwrap_or(reset);
        let today = super::data::local_epoch(now).unwrap_or(now) / 86_400;
        let day = local / 86_400;
        let time = super::weather::clock_text((local / 60 % 1440) as u32);
        if day == today {
            time
        } else {
            let (y, m, d) = cal::date(day as i64);
            format!("{} {time}", super::data::day_name(cal::weekday(y, m, d), false))
        }
    }

    fn ai_window_label(&self, limit: &Limit) -> String {
        match limit.kind {
            WindowKind::Session => self.widget_label("wAiFiveHour").to_string(),
            WindowKind::Hours(n) => self.widget_label("wAiHourWindow").replace("{n}", &n.to_string()),
            WindowKind::Week => self.widget_label("wWeekly").to_string(),
            WindowKind::Opus => self.widget_label("wWeeklyOpus").to_string(),
        }
    }

    fn ai_short_label(&self, limit: &Limit) -> String {
        match limit.kind {
            WindowKind::Session => self.widget_label("wAi5hShort").to_string(),
            WindowKind::Hours(n) => self.widget_label("wAiHoursShort").replace("{n}", &n.to_string()),
            WindowKind::Week => self.widget_label("wAiWeekShort").to_string(),
            WindowKind::Opus => "Opus".into(),
        }
    }

    /// The small tile's service. Alone: its name and a ring for each of two limits. One of two: how
    /// much is used on one line with the name, the bar, then the limits' own numbers. That bar is
    /// the fullest limit, as the Claude app's: what runs out first stops you, whichever it is.
    #[allow(clippy::too_many_arguments)]
    fn ai_small(&self, dc: &Dc, service: Service, usage: Result<&Usage, &str>, now_ms: u64, at: Rect, alone: bool, look: &Look) -> r::R<()> {
        let high = 46.0;
        let y = if alone { at.y } else { at.y + (at.h - high) / 2.0 };
        self.ai_mark(dc, service, (at.x + 7.0, y + 8.0), 7.0, look.fg)?;
        let fullest = usage.ok().and_then(|u| u.limits.iter().filter_map(|l| u.percent(l, now_ms)).reduce(f64::max));
        let value = if alone || usage.is_err() { String::new() } else { self.ai_percent(fullest) };
        let vw = self.text_width(&value, Face::Text, 13.0, 600).ceil() + 2.0;
        self.text(dc, self.widget_label(service.name()), Face::Text, 13.0, 600, at.x + 21.0, y + 12.5, 0.0, at.w - 25.0 - vw, look.fg)?;
        let under = Rect::new(at.x, y + 18.0, at.w, if alone { at.h - 18.0 } else { high - 18.0 });
        let usage = match usage {
            Ok(usage) => usage,
            Err(key) => return self.ai_says(dc, key, under, look),
        };
        // The shortest limit and the week.
        let short = usage.limits.iter().filter(|l| l.kind.rank() == 0).min_by_key(|l| if let WindowKind::Hours(n) = l.kind { n } else { 5 });
        let shown: Vec<&Limit> = short.into_iter().chain(usage.limits.iter().find(|l| l.kind == WindowKind::Week)).collect();
        if alone {
            return shown.iter().enumerate().try_for_each(|(i, l)| self.ai_ring(dc, service, usage, l, now_ms, part(under, shown.len(), i, true, 4.0).offset(0.0, 2.0), 24.0, look));
        }
        self.text(dc, &value, Face::Text, 13.0, 600, at.right(), y + 12.5, 1.0, vw, if fullest.is_some() { look.fg } else { look.fg2 })?;
        let p = fullest.unwrap_or(0.0);
        super::widget_bar(dc, Rect::new(at.x, y + 20.0, at.w, 5.0), p as f32 / 100.0, service.bar_color(p, look), look)?;
        for (i, l) in shown.iter().enumerate() {
            let text = format!("{} {}", self.ai_short_label(l), self.ai_percent(usage.percent(l, now_ms)));
            let (x, align) = if i == 0 { (at.x, 0.0) } else { (at.right(), 1.0) };
            self.text(dc, &text, Face::Text, 11.0, 400, x, y + 40.0, align, at.w / 2.0, look.fg2)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn everything_has_its_own_room_in_every_size() {
        for (w, h) in [(164.0, 164.0), (344.0, 204.0), (344.0, 344.0)] {
            for inset in [0.0, 5.0, 14.0] {
                let rc = Rect::new(0.0, 0.0, w - 2.0 * inset, h - 2.0 * inset);
                let body = body_of(rc);
                for count in [1, 2] {
                    let rows: Vec<Rect> = (0..count).map(|i| part(body, count, i, false, 6.0)).collect();
                    assert!(rows[0].y >= 42.0 && rows[count - 1].bottom() <= rc.h - 7.9);
                    assert!(rows.windows(2).all(|r| r[0].bottom() < r[1].y));
                    if w < 200.0 {
                        assert!(rows[0].h >= 38.0, "{inset} {count}: {:?}", rows[0]);
                        continue;
                    }
                    for limits in 1..=3 {
                        let alone = count == 1;
                        let (who, area) = row_parts(rows[0], alone && h > 300.0);
                        assert!(area.y >= who.bottom() || area.x >= who.right());
                        let cells: Vec<Rect> = (0..limits).map(|i| if alone && h < 300.0 { stacked(area, limits, i) } else { part(area, limits, i, true, 14.0) }).collect();
                        assert!(cells.iter().all(|c| c.x >= area.x && c.right() <= rc.w - 11.9 && c.bottom() <= area.bottom() + 0.1));
                        assert!(cells.iter().all(|c| c.w >= 50.0 && c.h >= BAR_RESET), "{w}x{h} {inset} {count} {limits}: {cells:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn an_ended_or_expired_sign_in_is_told_apart_from_none() {
        let dir = std::env::temp_dir().join(format!("dbx-ai-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("creds.json");
        let stop = AtomicBool::new(false);
        let check = |v: Value| {
            std::fs::write(&file, v.to_string()).unwrap();
            fetch(Service::Claude, &file, &stop).err()
        };
        // As `claude auth status` leaves it once the sign-in has run out.
        assert!(check(json!({ "claudeAiOauth": { "accessToken": "", "refreshToken": "", "expiresAt": 0, "loginEnded": "x" } })) == Some(Failed::Expired));
        assert!(check(json!({ "claudeAiOauth": { "accessToken": "abc", "expiresAt": 1000 } })) == Some(Failed::Expired));
        assert!(check(json!({ "other": 1 })) == Some(Failed::SignIn));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_is_read_out_of_an_app_bundle() {
        let json = br#"{"files":{"assets":{"files":{"other.png":{"size":2,"offset":"0"},"codex-app-ga-logo.ab12.png":{"size":3,"offset":"5"}}}}}"#;
        let mut asar = Vec::new();
        for v in [4u32, json.len() as u32 + 8, json.len() as u32 + 4, json.len() as u32] {
            asar.extend_from_slice(&v.to_le_bytes());
        }
        asar.extend_from_slice(json);
        asar.extend_from_slice(b"ab...PNG!");
        let file = std::env::temp_dir().join(format!("dbx-asar-test-{}.asar", std::process::id()));
        std::fs::write(&file, &asar).unwrap();
        assert_eq!(asar_file(&file, b"\"codex-app-ga-logo.", 100).as_deref(), Some(&b"PNG"[..]));
        assert_eq!(asar_file(&file, b"\"codex-app-ga-logo.", 2), None);
        assert_eq!(asar_file(&file, b"\"missing.", 100), None);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn claude_windows_and_iso_reset() {
        let usage = claude(&json!({
            "five_hour": {"utilization": 72.5, "resets_at": "2026-01-02T03:04:05.001+02:00"},
            "seven_day": {"utilization": 91, "resets_at": "2026-01-03T03:04:05Z"},
            "seven_day_opus": {"utilization": 6, "resets_at": null}
        }))
        .unwrap();
        assert_eq!(usage.limits[0], Limit { kind: WindowKind::Session, percent: 72.5, reset: iso_epoch("2026-01-02T01:04:05Z") });
        assert_eq!(usage.limits[0].reset, Some(1_767_315_845));
        assert_eq!(usage.limits[2].kind, WindowKind::Opus);
        assert!(claude(&json!({"five_hour": null})).is_none());
        assert_eq!(iso_epoch("2026-02-31T01:00:00Z"), None);
    }

    #[test]
    fn claude_history_picks_the_latest_sample_by_milliseconds() {
        let usage = claude_history(br#"{"version":2,"samples":[
            {"t":1001,"org":"b","u":{"fh":42.5,"sd":81}},
            {"t":1000,"org":"a","u":{"fh":12,"sd":6}}
        ]}"#).unwrap();

        assert_eq!(usage.sampled_at_ms, Some(1001));
        assert_eq!(usage.limits, [
            Limit { kind: WindowKind::Session, percent: 42.5, reset: None },
            Limit { kind: WindowKind::Week, percent: 81.0, reset: None },
        ]);
    }

    #[test]
    fn claude_history_ages_each_limit_independently() {
        let usage = claude_history(br#"{"version":2,"samples":[{"t":1000,"u":{"fh":0,"sd":100}}]}"#).unwrap();
        let [session, week] = usage.limits.as_slice() else { panic!("expected both limits") };

        assert_eq!(usage.percent(session, 1000 + 5 * HOUR_MS), Some(0.0));
        assert_eq!(usage.percent(session, 1001 + 5 * HOUR_MS), None);
        assert_eq!(usage.percent(week, 1000 + 7 * DAY_MS), Some(100.0));
        assert_eq!(usage.percent(week, 1001 + 7 * DAY_MS), None);
        assert!(!usage.old(1000 + DAY_MS) && usage.old(1001 + DAY_MS));
    }

    #[test]
    fn claude_history_rejects_malformed_data() {
        for bytes in [
            b"{".as_slice(),
            br#"{"version":1,"samples":[{"t":1000,"u":{"fh":12}}]}"#,
            br#"{"version":2,"samples":[]}"#,
            br#"{"version":2,"samples":[{"t":"1000","u":{"fh":12}}]}"#,
            br#"{"version":2,"samples":[{"t":1000,"u":{"fh":-1,"sd":101}}]}"#,
            br#"{"version":2,"samples":[{"t":2000,"u":{}},{"t":1000,"u":{"fh":12}}]}"#,
        ] {
            assert!(claude_history(bytes).is_none());
        }
    }

    #[test]
    fn codex_windows_and_relative_reset() {
        let usage = codex(
            &json!({"plan_type": "plus", "rate_limit": {
                "primary_window": {"used_percent": 20, "limit_window_seconds": 18000, "reset_after_seconds": 300},
                "secondary_window": {"used_percent": 90, "limit_window_seconds": 604800, "reset_at": 2000, "reset_after_seconds": 100}
            }}),
            1000,
        )
        .unwrap();
        assert_eq!(usage.plan, "plus");
        assert_eq!(usage.limits[0], Limit { kind: WindowKind::Session, percent: 20.0, reset: Some(1300) });
        assert_eq!(usage.limits[1], Limit { kind: WindowKind::Week, percent: 90.0, reset: Some(2000) });
        assert!(codex(&json!({"error": "unauthorized"}), 1000).is_none());
        assert_eq!(jwt_expiry("header.eyJleHAiOjEwMDB9.signature"), Some(1000));
    }

    #[test]
    fn fuzz_usage_answers() {
        let seeds = [
            r#"{"five_hour":{"utilization":66.0,"resets_at":"2026-12-01T15:55:00.123+00:00"},"seven_day":{"utilization":9,"resets_at":"2026-12-04T10:00:00Z"},"seven_day_opus":null}"#,
            r#"{"plan_type":"plus","rate_limit":{"primary_window":{"used_percent":12,"limit_window_seconds":18000,"reset_at":1790000000},"secondary_window":{"used_percent":3.5,"limit_window_seconds":604800,"reset_after_seconds":3600}}}"#,
            r#"{"version":2,"samples":[{"t":1790000000000,"u":{"fh":10,"sd":55.5}},{"t":1,"u":{"fh":1}}]}"#,
        ];
        let now = 1_790_000_000;
        seeds.into_iter().fold(deskboxes_fuzz::Fuzz::json("usage_answers"), |f, s| f.seed(s)).words(&["2026-02-29T00:00:00Z", "9999-12-31T23:59:59-23:59", "T", "+", "five_hour", "primary_window"]).run(|b| {
            let Ok(v) = serde_json::from_slice::<Value>(b) else { return };
            for u in [claude(&v), codex(&v, now), claude_history(b)].into_iter().flatten() {
                for l in &u.limits {
                    u.percent(l, now * 1000);
                    // (As `ai_reset_when` writes it.)
                    if let Some(t) = l.reset {
                        let local = super::super::data::local_epoch(t).unwrap_or(t);
                        let (y, m, d) = cal::date((local / 86_400) as i64);
                        super::super::data::day_name(cal::weekday(y, m, d), false);
                    }
                }
            }
        });
    }

    #[test]
    fn fuzz_sign_in_token() {
        deskboxes_fuzz::Fuzz::bytes("sign_in_token").seed("aa.eyJleHAiOjE3OTAwMDAwMDB9.bb").run(|b| {
            let s = String::from_utf8_lossy(b);
            jwt_expiry(&s);
            iso_epoch(&s);
            if let Some(t) = auth_value(&s) {
                assert!(!t.contains(['\r', '\n', ' ']), "a header of its own");
            }
        });
    }

    #[test]
    fn fuzz_app_bundle() {
        let json = br#"{"files":{"a.js":{"size":3,"offset":"0"},"codex-app-ga-logo.x.png":{"size":4,"offset":"5"}}}"#;
        let mut asar = vec![];
        for v in [4u32, json.len() as u32 + 8, json.len() as u32 + 4, json.len() as u32] {
            asar.extend(v.to_le_bytes());
        }
        asar.extend(json);
        asar.extend(b"ab...PNG!");
        assert_eq!(file_in(std::io::Cursor::new(&asar), b"\"codex-app-ga-logo.", 1 << 20).as_deref(), Some(&b"PNG!"[..]));
        deskboxes_fuzz::Fuzz::bytes("app_bundle").seed(asar).words(&["\"codex-app-ga-logo.", "\"size\"", "\"offset\"", "{", "}"]).run(|b| {
            file_in(std::io::Cursor::new(b), b"\"codex-app-ga-logo.", 1 << 20);
        });
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/ai.rs"));
