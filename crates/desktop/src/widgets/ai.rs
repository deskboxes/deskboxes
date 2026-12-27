//! AI usage from Claude Code, the Claude desktop app, and Codex.

use super::{
    data::{post_widget, Got},
    gfx,
    win::{self, Type, EDGE, HEADER},
    icons, on, size_of, Look, Part,
};
use crate::app::App;
use deskboxes_core::{cal, Rect, Widget};
use deskboxes_render::{self as r, rgba, Color, Dc, Paint};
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

/// Claude's spark, in a 24-square it fills.
static CLAUDE_LOGO: &str = "m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z";

/// The Codex app's mark: a cloud, in a 24-square (the cloud in 3…21)…
static CODEX_CLOUD: &str = "M9.064 3.344a4.6 4.6 0 0 1 2.285-.312q1.5.173 2.673 1.275.016.015.037.021a.1.1 0 0 0 .043 0 4.55 4.55 0 0 1 3.046.275l.047.022.116.057a4.58 4.58 0 0 1 2.188 2.399q.313.765.315 1.595a4.2 4.2 0 0 1-.134 1.223.12.12 0 0 0 .03.115q.89.91 1.183 2.17.433 2.138-.887 3.854l-.136.166a4.55 4.55 0 0 1-2.201 1.388.12.12 0 0 0-.081.076c-.191.551-.383 1.023-.74 1.494-.9 1.187-2.222 1.846-3.711 1.838q-1.78-.009-3.157-1.302a.11.11 0 0 0-.105-.024c-.388.125-.78.143-1.204.138a4.44 4.44 0 0 1-1.945-.466 4.54 4.54 0 0 1-1.61-1.335c-.152-.202-.303-.392-.414-.617a6 6 0 0 1-.37-.961 4.6 4.6 0 0 1-.014-2.298.1.1 0 0 0 .006-.056.1.1 0 0 0-.027-.048 4.5 4.5 0 0 1-1.034-1.651 3.9 3.9 0 0 1-.251-1.192 5.2 5.2 0 0 1 .141-1.6Q3.659 7.92 5.086 6.97q.318-.212.601-.33a6 6 0 0 1 .646-.227.1.1 0 0 0 .065-.066 4.5 4.5 0 0 1 .829-1.615 4.54 4.54 0 0 1 1.837-1.388z";

/// …and the prompt on it (`>_`), drawn white.
static CODEX_PROMPT: &str = "M12.546 13.909a.637.637 0 0 0 0 1.272h3.636a.637.637 0 1 0 0-1.272zM8.462 9.23a.637.637 0 0 0-1.106.631l1.272 2.224-1.266 2.136a.636.636 0 1 0 1.095.649l1.454-2.455a.64.64 0 0 0 .005-.64z";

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

/// The time in the gallery's pictures (tools/art/samples/ai.rs).
#[cfg(all(debug_assertions, feature = "settings-art"))]
static ART_NOW_MS: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);

fn now_epoch_ms() -> u64 {
    #[cfg(all(debug_assertions, feature = "settings-art"))]
    if let Some(t) = *ART_NOW_MS.lock().unwrap() {
        return t;
    }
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

/// A limit with its bar, and when it resets under that.
const CELL: f32 = 48.0;
/// How wide the service's logo, name and plan are, left of its limits.
const WHO: f32 = 96.0;
/// The most a card is high.
const CARD: f32 = 138.0;

/// Where a service's own part and its limits go on its card: side by side, or on the `large` one
/// under each other.
fn row_parts(card: Rect, large: bool) -> (Rect, Rect) {
    if large {
        (Rect::new(card.x + 12.0, card.y + 4.0, card.w - 24.0, 40.0), Rect::new(card.x + 12.0, card.y + 48.0, card.w - 24.0, card.h - 56.0))
    } else {
        (Rect::new(card.x + 8.0, card.y, WHO, card.h), Rect::new(card.x + WHO + 16.0, card.y, card.w - WHO - 28.0, card.h))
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
                self.anim_start(w.id, "refresh", 0.333);
            }
            self.wid.ai.refresh(w);
            self.widget_tick();
        }
    }

    pub(super) fn paint_ai(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let services = self.ai_shown(w);
        let button = win::head_button(rc, 0);
        self.win_header(dc, &icons::SPARKLE, self.widget_label("wAi"), button.x, look)?;
        let compact = size_of(w) == "s";
        let under = Rect::new(0.0, HEADER, rc.w, rc.h - HEADER - EDGE);
        if services.is_empty() {
            return self.paint_ai_none(dc, w, under, look);
        }

        // The entire tile refreshes on click. Hint at that action on hover.
        let hot = self.widget_hot(w.id, Part::Tool(2));
        let show = hot.max(1.0 - super::ease_in_out(self.anim_t(w.id, "refresh")));
        if show > 0.0 {
            self.widget_refresh(dc, w.id, button, 0.0, &Look { fg: gfx::alpha(look.fg, show), ..look.clone() })?;
        }

        let now_ms = now_epoch_ms();
        let (body, count) = (win::content(rc), services.len());
        let large = size_of(w) == "l";
        // The limits any of them has, in this order: each kind has its column, the same for all.
        let mut kinds: Vec<u8> = services.iter().filter_map(|s| self.ai_result(*s)?.as_ref().ok()).flat_map(|u| u.limits.iter().map(|l| l.kind.rank())).collect();
        kinds.sort_unstable();
        kinds.dedup();
        for (i, service) in services.into_iter().enumerate() {
            let mut row = part(body, count, i, false, 4.0);
            if large && count > 1 {
                row.h = row.h.min(CARD);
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
                return self.ai_empty(dc, key, "", under, look, &[service]);
            }
            if compact {
                self.ai_small(dc, service, usage, now_ms, row, count == 1, look)?;
                continue;
            }
            let alone = count == 1;
            self.win_card(dc, row, 0.0, look)?;
            let (who, area) = row_parts(row, large);
            self.ai_who(dc, service, usage.ok(), now_ms, who, large, look)?;
            let usage = match usage {
                Ok(usage) => usage,
                Err(key) => {
                    self.ai_says(dc, key, area, look)?;
                    continue;
                }
            };
            for limit in &usage.limits {
                let col = kinds.iter().position(|k| *k == limit.kind.rank()).unwrap_or(0);
                // (One alone: its limits one under the other, as wide as there is room for.)
                let cell = part(area, kinds.len(), col, !alone, if alone { 0.0 } else { 12.0 });
                if large {
                    self.ai_figure(dc, service, usage, limit, now_ms, cell, look)?;
                } else {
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

    /// Whose limits: the logo, the name and the plan (or how old the numbers are), under it or, on
    /// a `line`, at its end.
    #[allow(clippy::too_many_arguments)]
    fn ai_who(&self, dc: &Dc, service: Service, usage: Option<&Usage>, now_ms: u64, at: Rect, line: bool, look: &Look) -> r::R<()> {
        let mid = at.y + at.h / 2.0;
        self.ai_mark(dc, service, (at.x + 11.0, mid), 9.0, look.fg)?;
        let (x, w) = (at.x + 28.0, at.w - 28.0);
        let room = if line { w / 2.0 } else { w };
        let said = usage.map(|u| u.sampled_at_ms.map_or_else(|| capital(&u.plan), |t| self.ai_sample_age(t, now_ms, room))).unwrap_or_default();
        let both = !line && !said.is_empty();
        self.win_text(dc, self.widget_label(service.name()), Type::Body, x, if both { mid - 9.0 } else { mid }, 0.0, room, look.fg)?;
        let (x, y, align) = if line { (at.right(), mid, 1.0) } else { (x, mid + 9.0, 0.0) };
        self.win_text(dc, &said, Type::Caption, x, y, align, room, look.fg2).map(|_| ())
    }

    /// Why there are no numbers, where they would be.
    fn ai_says(&self, dc: &Dc, key: &str, at: Rect, look: &Look) -> r::R<()> {
        self.win_lines(dc, self.widget_label(key), at.x, at.y + at.h / 2.0, at.w, (at.h / 16.0).floor().max(1.0) as usize, look.fg2)
    }

    fn ai_percent(&self, percent: Option<f64>) -> String {
        percent.map_or_else(|| self.widget_label("wAiUnknown").to_string(), |p| format!("{p:.0}%"))
    }

    /// When it resets, in as many words as fit in `w`.
    fn ai_resets(&self, limit: &Limit, now_ms: u64, w: f32) -> String {
        let Some(t) = limit.reset else { return String::new() };
        let whole = self.ai_reset_caption(t, now_ms / 1_000);
        // (Too long: the day without its time, never a time that does not say what happens then.)
        let day = whole.rsplit_once(' ').map_or("", |(a, b)| if b.contains(':') { a } else { a.rsplit_once(' ').map_or(a, |x| x.0) });
        if self.win_width(&whole, Type::Caption) <= w || day == self.widget_label("wResetsOn") { whole } else { day.to_string() }
    }

    /// The limit's name, the short one where the whole does not fit in `w`.
    fn ai_label(&self, limit: &Limit, w: f32) -> String {
        let whole = self.ai_window_label(limit);
        if self.win_width(&whole, Type::Caption) <= w { whole } else { self.ai_short_label(limit) }
    }

    /// One limit as a bar, in the middle of `at`: its name and how much is used over it, when it
    /// resets under it.
    #[allow(clippy::too_many_arguments)]
    fn ai_bar(&self, dc: &Dc, service: Service, usage: &Usage, limit: &Limit, now_ms: u64, at: Rect, look: &Look) -> r::R<()> {
        // (All of them as high, with or without a reset time: the bars stay in line.)
        let any = usage.limits.iter().any(|l| l.reset.is_some());
        let y = at.y + (at.h - if any { CELL } else { 30.0 }) / 2.0;
        let percent = usage.percent(limit, now_ms);
        let value = self.ai_percent(percent);
        let vw = self.win_width(&value, Type::Body).ceil() + 2.0;
        self.win_text(dc, &self.ai_label(limit, at.w - vw - 6.0), Type::Caption, at.x, y + 9.0, 0.0, at.w - vw - 6.0, look.fg2)?;
        self.win_text(dc, &value, Type::Body, at.right(), y + 8.0, 1.0, vw, if percent.is_some() { look.fg } else { look.fg2 })?;
        let p = percent.unwrap_or(0.0);
        self.win_bar(dc, at.x, y + 24.0, at.w, p as f32 / 100.0, service.bar_color(p, look), look)?;
        self.win_text(dc, &self.ai_resets(limit, now_ms, at.w), Type::Caption, at.x, y + 39.0, 0.0, at.w, look.fg2).map(|_| ())
    }

    /// One limit in the large widget: its name, how much is used as a figure, the bar, when it resets.
    #[allow(clippy::too_many_arguments)]
    fn ai_figure(&self, dc: &Dc, service: Service, usage: &Usage, limit: &Limit, now_ms: u64, at: Rect, look: &Look) -> r::R<()> {
        let y = at.y + ((at.h - 82.0) / 2.0).max(0.0);
        let percent = usage.percent(limit, now_ms);
        let p = percent.unwrap_or(0.0);
        self.win_text(dc, &self.ai_label(limit, at.w), Type::Caption, at.x, y + 8.0, 0.0, at.w, look.fg2)?;
        self.win_text(dc, &self.ai_percent(percent), Type::Subtitle, at.x, y + 30.0, 0.0, at.w, if percent.is_some() { look.fg } else { look.fg2 })?;
        self.win_bar(dc, at.x, y + 52.0, at.w, p as f32 / 100.0, service.bar_color(p, look), look)?;
        self.win_text(dc, &self.ai_resets(limit, now_ms, at.w), Type::Caption, at.x, y + 68.0, 0.0, at.w, look.fg2).map(|_| ())
    }

    fn ai_empty(&self, dc: &Dc, key: &str, more: &str, at: Rect, look: &Look, services: &[Service]) -> r::R<()> {
        let more = if more.is_empty() { "" } else { self.widget_label(more) };
        // (The logos in the place of an icon.)
        let (cx, radius) = (at.x + at.w / 2.0, 9.0);
        let words = self.win_wrap(self.widget_label(key), Type::Body, at.w - 2.0 * EDGE, 3).len() as f32 * 20.0;
        let below = self.win_wrap(more, Type::Caption, at.w - 2.0 * EDGE, 2).len() as f32 * 16.0;
        let top = at.y + ((at.h - 28.0 - words - if below > 0.0 { below + 4.0 } else { 0.0 }) / 2.0).max(0.0);
        let offset = if services.len() == 2 { radius + 5.0 } else { 0.0 };
        for (i, &service) in services.iter().enumerate() {
            self.ai_mark(dc, service, (cx + offset * (2.0 * i as f32 - 1.0), top + 10.0), radius, look.fg)?;
        }
        self.win_empty(dc, at, &icons::NONE, self.widget_label(key), more, look)
    }

    /// The service's own logo, about `2 × radius` across, around (`x`, `y`).
    fn ai_mark(&self, dc: &Dc, service: Service, (x, y): (f32, f32), radius: f32, fg: Color) -> r::R<()> {
        let a = fg.a.max(0.6);
        // (Each fills `2.2 × radius` with as much of its 24-square as its drawing takes: the spark
        // all of it, the cloud 3…21.)
        let f = &self.gpu.factory;
        let fill = |d, span: f32, paint: &Paint| gfx::svg_fill(dc, f, d, 24.0, (12.0, 12.0), (x, y), radius * 2.2 / span, paint);
        match service {
            Service::Claude => fill(CLAUDE_LOGO, 24.0, &Paint::Solid(gfx::alpha(CLAUDE_CLAY, a))),
            Service::Codex => {
                let stops = [(0.0, rgba(177, 167, 255, a)), (0.5, rgba(122, 157, 255, a)), (1.0, rgba(57, 65, 255, a))];
                fill(CODEX_CLOUD, 18.0, &Paint::linear(12.0, 3.0, 12.0, 21.0, &stops))?;
                fill(CODEX_PROMPT, 18.0, &Paint::Solid(rgba(255, 255, 255, a)))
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
                if self.win_width(&whole, Type::Caption) <= w { whole } else { at }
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

    /// The small tile's service. Alone: its two limits as bars. One of two: how much is used on one
    /// line with the name, the bar, then the limits' own numbers. That bar is the fullest limit, as
    /// the Claude app's: what runs out first stops you, whichever it is.
    #[allow(clippy::too_many_arguments)]
    fn ai_small(&self, dc: &Dc, service: Service, usage: Result<&Usage, &str>, now_ms: u64, at: Rect, alone: bool, look: &Look) -> r::R<()> {
        // The shortest limit and the week.
        let shown = |usage: &'_ Usage| -> Vec<Limit> {
            let short = usage.limits.iter().filter(|l| l.kind.rank() == 0).min_by_key(|l| if let WindowKind::Hours(n) = l.kind { n } else { 5 });
            short.into_iter().chain(usage.limits.iter().find(|l| l.kind == WindowKind::Week)).cloned().collect()
        };
        if let (true, Ok(usage)) = (alone, usage) {
            let shown = shown(usage);
            return shown.iter().enumerate().try_for_each(|(i, l)| self.ai_bar(dc, service, usage, l, now_ms, part(at, shown.len(), i, false, 4.0), look));
        }
        let most = usage.ok().and_then(|u| u.limits.iter().filter_map(|l| Some((l, u.percent(l, now_ms)?))).reduce(|a, b| if b.1 > a.1 { b } else { a }));
        let fullest = most.map(|m| m.1);
        // (Which one it is with it: a bare number does not say of what.)
        let value = match most {
            _ if usage.is_err() => String::new(),
            Some((l, p)) => format!("{} {}", self.ai_short_label(l), self.ai_percent(Some(p))),
            None => self.ai_percent(None),
        };
        let vw = self.win_width(&value, Type::Caption).ceil() + 2.0;
        self.ai_mark(dc, service, (at.x + 8.0, at.y + 9.0), 7.0, look.fg)?;
        self.win_text(dc, self.widget_label(service.name()), Type::Body, at.x + 20.0, at.y + 9.0, 0.0, at.w - 24.0 - vw, look.fg)?;
        let usage = match usage {
            Ok(usage) => usage,
            Err(key) => return self.ai_says(dc, key, Rect::new(at.x, at.y + 18.0, at.w, at.h - 18.0), look),
        };
        self.win_text(dc, &value, Type::Caption, at.right(), at.y + 9.7, 1.0, vw, if fullest.is_some() { look.fg } else { look.fg2 })?;
        let p = fullest.unwrap_or(0.0);
        self.win_bar(dc, at.x, at.y + 24.0, at.w, p as f32 / 100.0, service.bar_color(p, look), look)?;
        // (The others, each once: the second as wide as it is, the first in what is left.)
        let mut room = at.w;
        let others: Vec<Limit> = shown(usage).into_iter().filter(|l| most.is_none_or(|m| m.0.kind != l.kind)).collect();
        for (i, l) in others.iter().enumerate().rev() {
            let text = format!("{} {}", self.ai_short_label(l), self.ai_percent(usage.percent(l, now_ms)));
            let (x, align) = if i == 0 { (at.x, 0.0) } else { (at.right(), 1.0) };
            room -= self.win_text(dc, &text, Type::Caption, x, at.y + 38.0, align, room, look.fg2)? + 4.0;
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
            for inset in [0.0, 3.2] {
                let rc = Rect::new(0.0, 0.0, w - 2.0 * inset, h - 2.0 * inset);
                let body = win::content(rc);
                for count in [1, 2] {
                    let rows: Vec<Rect> = (0..count).map(|i| part(body, count, i, false, 4.0)).collect();
                    assert!(rows[0].y >= HEADER && rows[count - 1].bottom() <= rc.h - 15.9);
                    assert!(rows.windows(2).all(|r| r[0].bottom() < r[1].y));
                    if w < 200.0 {
                        assert!(rows[0].h >= 44.0, "{inset} {count}: {:?}", rows[0]);
                        continue;
                    }
                    for limits in 1..=3 {
                        let (alone, large) = (count == 1, h > 300.0);
                        let (who, area) = row_parts(rows[0], large);
                        assert!(area.y >= who.bottom() || area.x >= who.right());
                        let cells: Vec<Rect> = (0..limits).map(|i| part(area, limits, i, !alone, if alone { 0.0 } else { 12.0 })).collect();
                        assert!(cells.iter().all(|c| c.x >= area.x && c.right() <= rows[0].right() - 7.9 && c.bottom() <= rows[0].bottom() + 0.1));
                        let high = if large { 72.0 } else { 44.0 };
                        assert!(cells.iter().all(|c| c.w >= 50.0 && c.h >= high), "{w}x{h} {inset} {count} {limits}: {cells:?}");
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
    fn the_logos_are_whole_paths_in_their_square() {
        use super::super::gfx::{svg_steps, Step};
        for (d, contours, lo, hi) in [(CLAUDE_LOGO, 1, 0.0, 24.0), (CODEX_CLOUD, 1, 2.5, 21.5), (CODEX_PROMPT, 2, 7.0, 17.0)] {
            let steps = svg_steps(d).expect("path data");
            assert_eq!(steps.iter().filter(|s| matches!(s, Step::Move(..))).count(), contours);
            // (Every end point inside the square the drawing takes: no number read wrong.)
            for s in &steps {
                let (x, y) = match *s {
                    Step::Move(x, y) | Step::Line(x, y) => (x, y),
                    Step::Quad([.., x, y]) | Step::Cubic([.., x, y]) => (x, y),
                    Step::Arc { to, .. } => to,
                    Step::Close => continue,
                };
                assert!((lo..=hi).contains(&x) && (lo..=hi).contains(&y), "{s:?}");
            }
        }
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
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/ai.rs"));
