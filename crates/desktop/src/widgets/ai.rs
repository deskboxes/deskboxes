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

    fn name(self) -> &'static str {
        match self {
            Self::Claude => "wClaude",
            Self::Codex => "wCodex",
        }
    }

    fn consent(self) -> &'static str {
        match self {
            Self::Claude => "wClaudeConsent",
            Self::Codex => "wCodexConsent",
        }
    }

    fn allow(self) -> &'static str {
        match self {
            Self::Claude => "wClaudeAllow",
            Self::Codex => "wCodexAllow",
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
        if percent >= 90.0 {
            look.down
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
                    // Discovery checks metadata only. Opening either file requires opt-in.
                    let cli = service.cli_file().filter(|path| path.is_file());
                    let history = service.history_file().filter(|path| path.is_file());
                    let exists = cli.is_some() || history.is_some();
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    let usage = enabled.then(|| read_usage(service, cli.as_deref(), history.as_deref(), &stop));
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
        for service in Service::ALL.into_iter().filter(|s| on(widget, s.opt(), false)) {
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
        claude_history(&bytes).ok_or(Failed::History)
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

// Assign slots from the configured services, never from the responses that happened
// to arrive first. Both columns (or compact rows) keep their baselines while loading.
fn service_slot(body: Rect, compact: bool, count: usize, i: usize) -> Rect {
    if compact && count == 2 {
        let height = ((body.h - 10.0) / 2.0).min(48.0);
        let y = body.y + (body.h - 2.0 * height - 10.0) * 0.5;
        Rect::new(12.0, y + i as f32 * (height + 10.0), body.w - 24.0, height)
    } else {
        let width = body.w / count as f32;
        Rect::new(i as f32 * width + 12.0, body.y, width - 24.0, body.h)
    }
}

// One row needs 20 DIPs for the label and meter, or 34 with a reset time.
// Distribute spare space around the rows, including when a history sample has no times.
fn meter_rows(at: Rect, count: usize, captions: bool) -> (f32, f32) {
    let n = count.max(1) as f32;
    let height = if captions { 34.0 } else { 20.0 };
    let step = (at.h / n).min(height + 30.0);
    (at.y + (at.h - step * (n - 1.0) - height) * 0.5, step)
}

fn offer_button(rc: Rect, count: usize, i: usize) -> Rect {
    if rc.w < 200.0 {
        Rect::new(12.0, rc.h - 6.0 - (count - i) as f32 * 25.0, rc.w - 24.0, 22.0)
    } else {
        let col = rc.w / count as f32;
        Rect::new(i as f32 * col + 12.0, rc.h - 38.0, col - 24.0, 26.0)
    }
}

impl App {
    fn ai_enabled(w: &Widget) -> Vec<Service> {
        Service::ALL.into_iter().filter(|s| on(w, s.opt(), false)).collect()
    }

    fn ai_offers(&self) -> Vec<Service> {
        Service::ALL.into_iter().filter(|s| self.wid.ai.0[*s as usize].exists).collect()
    }

    pub(super) fn ai_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if Self::ai_enabled(w).is_empty() {
            let offers = self.ai_offers();
            return offers.iter().enumerate().map(|(i, s)| (offer_button(rc, offers.len(), i), Part::Tool(*s as u8))).collect();
        }
        vec![(rc, Part::Tool(2))]
    }

    pub(super) fn ai_click(&mut self, w: &Widget, part: Part) {
        if part == Part::Tool(2) {
            if self.moves(w) {
                self.anim_start(w.id, "refresh", 0.4);
            }
            self.wid.ai.refresh(w);
            self.widget_tick();
        } else if let Some(service) = self.ai_offers().into_iter().find(|s| part == Part::Tool(*s as u8)) {
            self.widget_set_opt(w.id, service.opt(), "1");
        }
    }

    pub(super) fn paint_ai(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let services = Self::ai_enabled(w);
        let right = rc.w - if services.is_empty() { 12.0 } else { 34.0 };
        self.widget_heading(dc, "wAi", "\u{E945}", right, look)?;
        let compact = size_of(w) == "s";
        let body = Rect::new(0.0, 39.0, rc.w, rc.h - 39.0);
        if services.is_empty() {
            return self.paint_ai_offers(dc, w, rc, body, compact, look);
        }

        // The entire tile refreshes on click. Hint at that action on hover.
        let hot = self.widget_hot(w.id, Part::Tool(2));
        let show = hot.max(1.0 - super::ease_in_out(self.anim_t(w.id, "refresh")));
        if show > 0.0 {
            self.widget_refresh(dc, w.id, rc.w - 20.0, 21.0, gfx::alpha(look.fg, show))?;
        }

        let split = services.len() > 1;
        let body = Rect::new(0.0, body.y + 3.0, rc.w, body.h - 13.0);
        if split && !compact {
            r::fill_rect(dc, r::rect(rc.w / 2.0, body.y, 1.0, body.h), look.line)?;
        }
        let now_ms = now_epoch_ms();
        let count = services.len();
        for (i, service) in services.into_iter().enumerate() {
            let at = service_slot(body, compact, count, i);
            let result = self.ai_result(service);
            let Some(Ok(usage)) = result else {
                let key = match result {
                    Some(Err(Failed::SignIn)) => service.sign_in(),
                    Some(Err(Failed::Expired)) => service.expired(),
                    Some(Err(Failed::RateLimited)) => "wRateLimited",
                    Some(Err(Failed::Request)) => "wRequestFailed",
                    Some(Err(Failed::History)) => "wClaudeHistoryUnavailable",
                    _ => "wLoading",
                };
                self.ai_header(dc, service, "", None, at, look)?;
                let status = Rect::new(at.x, at.y + 18.0, at.w, at.h - 18.0);
                if compact && split {
                    self.widget_copy_lines(dc, key, status, look)?;
                } else {
                    let y = status.y + ((status.h - 24.0) * 0.5).max(0.0);
                    self.widget_copy_lines(dc, key, Rect::new(status.x, y, status.w, status.bottom() - y), look)?;
                }
                continue;
            };

            if split && compact {
                self.ai_compact(dc, service, usage, now_ms, at, look)?;
                continue;
            }
            let age = usage.sampled_at_ms.map(|t| self.ai_sample_age(t, now_ms));
            self.ai_header(dc, service, &usage.plan, age.as_deref(), at, look)?;
            let mut limits = usage.limits.as_slice();
            let mut top = at.y + if compact { 21.0 } else { 16.0 };
            if size_of(w) == "l" {
                if let Some((first, rest)) = limits.split_first() {
                    let center = at.x + at.w / 2.0;
                    let percent = usage.percent(first, now_ms);
                    let value = percent.unwrap_or(0.0);
                    let color = service.bar_color(value, look);
                    // Center the main reading between the heading and any additional limits.
                    let reserved = 52.0 * rest.len() as f32;
                    let radius = if rest.len() < 2 { 46.0 } else { 36.0 };
                    let cy = top + (at.bottom() - top - reserved - 30.0) * 0.5;
                    self.widget_ring(dc, center, cy, radius, value as f32 / 100.0, color, look)?;
                    let label = percent.map_or_else(|| self.widget_label("wAiUnknown").to_string(), |v| format!("{v:.0}%"));
                    self.text(dc, &label, Face::Display, 20.0, 600, center, cy + 7.0, 0.5, 65.0, look.fg)?;
                    self.text(dc, &self.ai_window_label(first), Face::Text, 13.0, 600, center, cy + radius + 24.0, 0.5, at.w, look.fg)?;
                    if let Some(t) = first.reset {
                        let caption = self.ai_reset_caption(t, now_ms / 1_000);
                        self.text(dc, &caption, Face::Text, 11.5, 400, center, cy + radius + 41.0, 0.5, at.w, look.fg2)?;
                    }
                    top = (cy + radius + 52.0).min(at.bottom() - reserved);
                    limits = rest;
                }
            }
            let area = Rect::new(at.x, top, at.w, at.bottom() - top);
            // Reserve matching baselines across columns even if one app has no reset times.
            let captions = (split || limits.iter().any(|l| l.reset.is_some())) && area.h >= 36.0 * limits.len() as f32;
            let (first, step) = meter_rows(area, limits.len(), captions);
            for (index, limit) in limits.iter().enumerate() {
                let row = Rect::new(at.x, first + step * index as f32, at.w, step);
                let reset = limit.reset.map(|t| if captions {
                    self.ai_reset_caption(t, now_ms / 1_000)
                } else {
                    self.ai_reset_when(t, now_ms / 1_000)
                });
                self.ai_limit(dc, service, limit, usage.percent(limit, now_ms), reset.as_deref(), row, look)?;
            }
        }
        Ok(())
    }

    fn ai_result(&self, service: Service) -> Option<&Result<Usage, Failed>> {
        self.wid.ai.0[service as usize].usage.as_ref().map(|reading| &reading.result)
    }

    fn paint_ai_offers(&self, dc: &Dc, w: &Widget, rc: Rect, body: Rect, compact: bool, look: &Look) -> r::R<()> {
        let offers = self.ai_offers();
        if offers.is_empty() {
            let key = if self.wid.ai.0.iter().all(|p| p.stop.is_some()) { "wLoading" } else { "wAiSignIn" };
            return self.ai_empty(dc, key, body, look, &Service::ALL);
        }
        if compact {
            let consent = if offers.len() == 1 { offers[0].consent() } else { "wAiConsentBoth" };
            let button = offer_button(rc, offers.len(), 0);
            self.widget_copy_lines(dc, consent, Rect::new(12.0, body.y, rc.w - 24.0, button.y - body.y - 3.0), look)?;
        }
        for (i, service) in offers.iter().copied().enumerate() {
            let button = offer_button(rc, offers.len(), i);
            if !compact {
                let top = body.y + ((body.h - 160.0) * 0.35).max(0.0);
                let at = Rect::new(button.x, top, button.w, button.y - top);
                self.ai_header(dc, service, "", None, at, look)?;
                self.widget_copy_lines(dc, service.consent(), Rect::new(at.x, at.y + 22.0, at.w, at.h - 28.0), look)?;
            }
            self.widget_button(dc, self.widget_label(service.allow()), button, self.widget_hot(w.id, Part::Tool(service as u8)), look)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn ai_header(&self, dc: &Dc, service: Service, plan: &str, age: Option<&str>, at: Rect, look: &Look) -> r::R<()> {
        let y = at.y + 12.0;
        let name = self.widget_label(service.name());
        let title = if plan.is_empty() { name.to_string() } else { format!("{name} · {plan}") };
        let age_space = if let Some(age) = age {
            let width = (self.text_width(age, Face::Text, 10.5, 400).ceil() + 2.0).min(at.w / 2.0);
            self.text(dc, age, Face::Text, 10.5, 400, at.right(), y, 1.0, width, look.fg2)?;
            width + 6.0
        } else {
            0.0
        };
        self.ai_mark(dc, service, (at.x + 8.0, at.y + 8.0), 7.0, look.fg)?;
        self.text(dc, &title, Face::Text, 13.0, 600, at.x + 22.0, y, 0.0, at.w - 22.0 - age_space, look.fg).map(|_| ())
    }

    fn ai_empty(&self, dc: &Dc, key: &str, at: Rect, look: &Look, services: &[Service]) -> r::R<()> {
        self.widget_empty_in(dc, key, at, look, |cx, cy| {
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

    fn ai_sample_age(&self, t: u64, now_ms: u64) -> String {
        match now_ms.saturating_sub(t) / HOUR_MS {
            0 => {
                let time = t / 1_000;
                let local = super::data::local_epoch(time).unwrap_or(time);
                self.widget_label("wAiAsOf").replace("{time}", &format!("{:02}:{:02}", local / 3600 % 24, local / 60 % 60))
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
        let time = format!("{:02}:{:02}", local / 3600 % 24, local / 60 % 60);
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

    /// The small tile's service: the mark, the name and how much is used on one line, the bar,
    /// then the windows' own numbers ("5-hour: 66% · Weekly: 99%"). The bar and the number are the
    /// fullest window, as the Claude app's ring: what runs out first stops you, whichever it is.
    fn ai_compact(&self, dc: &Dc, service: Service, usage: &Usage, now_ms: u64, at: Rect, look: &Look) -> r::R<()> {
        let known = |l: &Limit| usage.percent(l, now_ms);
        let fullest = usage.limits.iter().filter_map(known).fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.max(p))));
        let y = at.y + 12.0;
        let value = fullest.map_or_else(|| self.widget_label("wAiUnknown").to_string(), |p| format!("{p:.0}%"));
        let vw = self.text_width(&value, Face::Text, 12.5, 600).ceil() + 2.0;
        self.ai_mark(dc, service, (at.x + 8.0, at.y + 8.0), 7.0, look.fg)?;
        self.text(dc, self.widget_label(service.name()), Face::Text, 12.5, 600, at.x + 22.0, y, 0.0, at.w - 28.0 - vw, look.fg)?;
        self.text(dc, &value, Face::Text, 12.5, 600, at.right(), y, 1.0, vw, if fullest.is_some() { look.fg } else { look.fg2 })?;
        let v = fullest.unwrap_or(0.0);
        super::widget_bar(dc, Rect::new(at.x, at.y + 20.0, at.w, 4.0), v as f32 / 100.0, service.bar_color(v, look), look)?;
        // The shortest window and the week (Opus's own week counts in the bar, not here).
        let short = usage.limits.iter().filter(|l| matches!(l.kind, WindowKind::Session | WindowKind::Hours(_))).min_by_key(|l| match l.kind {
            WindowKind::Hours(n) => n,
            _ => 5,
        });
        let week = usage.limits.iter().find(|l| l.kind == WindowKind::Week);
        let num = |l: &Limit| known(l).map_or_else(|| self.widget_label("wAiUnknown").to_string(), |p| format!("{p:.0}%"));
        let line = |short_names: bool, sep: &str| {
            let name = |l: &Limit| match (short_names, l.kind) {
                (true, WindowKind::Session) => self.widget_label("wAi5hShort").to_string(),
                (true, WindowKind::Hours(n)) => self.widget_label("wAiHoursShort").replace("{n}", &n.to_string()),
                (true, WindowKind::Week) => self.widget_label("wAiWeekShort").to_string(),
                _ => self.ai_window_label(l),
            };
            [short, week].into_iter().flatten().map(|l| format!("{}{sep}{}", name(l), num(l))).collect::<Vec<_>>().join(" · ")
        };
        // (The longest that fits: a number cut off would say nothing of its window.)
        let fits = |s: &String| self.text_width(s, Face::Text, 10.5, 400) <= at.w;
        let caption = [line(false, ": "), line(true, ": ")].into_iter().find(fits).unwrap_or_else(|| line(true, " "));
        self.text(dc, &caption, Face::Text, 10.5, 400, at.x, at.y + 38.0, 0.0, at.w, look.fg2).map(|_| ())
    }

    #[allow(clippy::too_many_arguments)]
    fn ai_limit(
        &self, dc: &Dc, service: Service, limit: &Limit, percent: Option<f64>, caption: Option<&str>, at: Rect, look: &Look,
    ) -> r::R<()> {
        let label = self.ai_window_label(limit);
        let pct = percent.map_or_else(|| self.widget_label("wAiUnknown").to_string(), |p| format!("{p:.0}%"));
        let pct_width = self.text_width(&pct, Face::Text, 12.0, 600).ceil() + 2.0;
        let space = at.w - pct_width - 6.0;
        self.text(dc, &label, Face::Text, 11.5, 500, at.x, at.y + 11.0, 0.0, space, look.fg)?;
        if let Some(time) = caption.filter(|_| at.h < 36.0) {
            // Three windows on a small tile: fit the reset beside its label.
            let left = self.text_width(&label, Face::Text, 11.5, 500) + 5.0;
            if self.text_width(time, Face::Text, 10.5, 400) <= space - left {
                self.text(dc, time, Face::Text, 10.5, 400, at.x + left, at.y + 11.0, 0.0, space - left, look.fg2)?;
            }
        }
        let ink = if percent.is_some() { look.fg } else { look.fg2 };
        self.text(dc, &pct, Face::Text, 12.0, 600, at.right(), at.y + 11.0, 1.0, pct_width, ink)?;
        let value = percent.unwrap_or(0.0);
        super::widget_bar(dc, Rect::new(at.x, at.y + 15.0, at.w, 5.0), value as f32 / 100.0, service.bar_color(value, look), look)?;
        if let Some(caption) = caption.filter(|_| at.h >= 36.0) {
            self.text(dc, caption, Face::Text, 10.5, 400, at.x, at.y + 31.0, 0.0, at.w, look.fg2)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn small_service_slots_stay_clear_of_header_and_each_other() {
        for inset in [0.0, 5.0, 14.0] {
            let side = 164.0 - 2.0 * inset;
            let body = Rect::new(0.0, 42.0, side, side - 52.0);
            let one = service_slot(body, true, 1, 0);
            let upper = service_slot(body, true, 2, 0);
            let lower = service_slot(body, true, 2, 1);
            assert!(upper.y >= body.y && lower.bottom() <= body.bottom());
            assert!(upper.y + 40.0 + 5.0 <= lower.y);
            assert_eq!(upper.x, lower.x);
            assert_eq!(upper.w, one.w);
        }
    }

    #[test]
    fn one_to_three_meters_fit_with_and_without_reset_times() {
        for height in [63.0, 91.0, 136.0, 166.0] {
            let area = Rect::new(12.0, 63.0, 140.0, height);
            for count in 1..=3 {
                for captions in [true, false] {
                    let captions = captions && area.h >= 36.0 * count as f32;
                    let (first, step) = meter_rows(area, count, captions);
                    let row = if captions { 34.0 } else { 20.0 };
                    let last = first + step * (count - 1) as f32 + row;
                    assert!(step >= row && first >= area.y && last <= area.bottom());
                    assert!(((first - area.y) - (area.bottom() - last)).abs() < 0.01);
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
