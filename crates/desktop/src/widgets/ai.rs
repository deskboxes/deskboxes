//! AI usage from the sign-in files maintained by Claude Code and Codex.

use super::{
    data::{post_widget, Got},
    on, size_of, Look, Part,
};
use crate::app::App;
use deskboxes_core::{cal, Rect, Widget};
use deskboxes_render::{self as r, rgba, Color, Dc};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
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

    fn file(self) -> &'static str {
        match self {
            Self::Claude => ".claude/.credentials.json",
            Self::Codex => ".codex/auth.json",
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
    fn label(self) -> &'static str {
        match self {
            Self::Session | Self::Hours(_) => "wSession",
            Self::Week => "wWeekly",
            Self::Opus => "wWeeklyOpus",
        }
    }
}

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
}

#[derive(Clone, Copy, PartialEq)]
enum Failed {
    SignIn,
    // A sign-in that was there and has run out (or was ended): the CLI's own, renewed only
    // when that CLI runs. (The Claude app's sign-in is its own, not in this file.)
    Expired,
    RateLimited,
    Request,
}

pub(crate) struct Response {
    service: Service,
    gen: u64,
    exists: bool,
    usage: Option<Result<Usage, Failed>>,
}

#[derive(Default)]
struct Poll {
    enabled: bool,
    exists: bool,
    stop: Option<Arc<AtomicBool>>,
    gen: u64,
    next: Option<Instant>,
    usage: Option<Result<Usage, Failed>>,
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
                    let path = std::env::var_os("USERPROFILE").map(|p| std::path::PathBuf::from(p).join(service.file()));
                    let exists = path.as_ref().is_some_and(|p| p.is_file());
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    let usage = enabled.then(|| path.filter(|_| exists).ok_or(Failed::SignIn).and_then(|path| fetch(service, &path, &stop)));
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
        let delay = match response.usage {
            Some(Err(Failed::RateLimited)) => 900,
            Some(Err(Failed::Request)) => 600,
            _ => 300,
        };
        poll.next = Some(Instant::now() + Duration::from_secs(delay));
        poll.usage = response.usage;
    }

    fn refresh(&mut self, widget: &Widget) {
        for service in Service::ALL.into_iter().filter(|s| on(widget, s.opt(), false)) {
            let poll = &mut self.0[service as usize];
            if !matches!(poll.usage, Some(Err(Failed::RateLimited | Failed::Request))) {
                poll.next = None;
            }
        }
    }
}

fn now_epoch() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn auth_value(text: &str) -> Option<&str> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic())).then_some(text)
}

fn fetch(service: Service, path: &std::path::Path, stop: &AtomicBool) -> Result<Usage, Failed> {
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
            if ended || u128::from(expiry) <= SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() {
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
    (!limits.is_empty()).then(|| Usage { limits, plan: body["plan_type"].as_str().unwrap_or("").to_string() })
}

fn color(look: &Look, percent: f64) -> Color {
    if percent >= 90.0 {
        look.down
    } else if percent >= 70.0 {
        if look.light {
            rgba(162, 97, 0, 1.0)
        } else {
            rgba(247, 185, 74, 1.0)
        }
    } else {
        look.up
    }
}

fn offer_button(rc: Rect, count: usize, i: usize) -> Rect {
    if rc.w < 200.0 {
        Rect::new(12.0, rc.h - 6.0 - (count - i) as f32 * 25.0, rc.w - 24.0, 22.0)
    } else {
        let col = rc.w / count as f32;
        Rect::new(i as f32 * col + 12.0, 113.0, col - 24.0, 26.0)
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
            self.wid.ai.refresh(w);
            self.widget_tick();
        } else if let Some(service) = self.ai_offers().into_iter().find(|s| part == Part::Tool(*s as u8)) {
            self.widget_set_opt(w.id, service.opt(), "1");
        }
    }

    pub(super) fn paint_ai(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        self.widget_heading(dc, "wAi", rc, look)?;
        let services = Self::ai_enabled(w);
        if services.is_empty() {
            let offers = self.ai_offers();
            if offers.is_empty() {
                let key = if self.wid.ai.0.iter().all(|p| p.stop.is_some()) { "wLoading" } else { "wAiSignIn" };
                return self.widget_copy_lines(dc, key, Rect::new(12.0, 41.0, rc.w - 24.0, 80.0), look);
            }
            if size_of(w) == "s" {
                let consent = if offers.len() == 1 { offers[0].consent() } else { "wAiConsentBoth" };
                let button = offer_button(rc, offers.len(), 0);
                self.widget_copy_lines(dc, consent, Rect::new(12.0, 36.0, rc.w - 24.0, button.y - 39.0), look)?;
            }
            for (i, service) in offers.iter().enumerate() {
                let at = offer_button(rc, offers.len(), i);
                if size_of(w) != "s" {
                    self.widget_copy_lines(dc, service.consent(), Rect::new(at.x, 40.0, at.w, 70.0), look)?;
                }
                self.widget_button(dc, self.widget_label(service.allow()), at, look)?;
            }
            return Ok(());
        }
        if size_of(w) == "s" {
            let best = services
                .iter()
                .flat_map(|&service| {
                    self.wid.ai.0[service as usize]
                        .usage
                        .iter()
                        .filter_map(|u| u.as_ref().ok())
                        .flat_map(move |u| u.limits.iter().map(move |limit| (service, limit)))
                })
                .max_by(|(_, a), (_, b)| a.percent.total_cmp(&b.percent));
            if let Some((service, limit)) = best {
                self.widget_copy_lines(dc, service.name(), Rect::new(12.0, 46.0, rc.w - 24.0, 18.0), look)?;
                return self.ai_limit(dc, limit, Rect::new(12.0, 72.0, rc.w - 24.0, 40.0), look);
            }
        }
        let count = if size_of(w) == "s" { 1 } else { services.len() };
        let col = rc.w / count as f32;
        for (i, &service) in services.iter().take(count).enumerate() {
            let at = Rect::new(i as f32 * col + 12.0, 40.0, col - 24.0, rc.h - 40.0);
            let result = &self.wid.ai.0[service as usize].usage;
            match result {
                Some(Ok(usage)) => {
                    let name = self.widget_label(service.name());
                    let title = if usage.plan.is_empty() { name.to_string() } else { format!("{name} · {}", usage.plan) };
                    self.text(dc, &title, super::gfx::Face::Text, 12.0, 600, at.x, at.y + 12.0, 0.0, at.w, look.fg)?;
                    for (j, limit) in usage.limits.iter().enumerate() {
                        self.ai_limit(dc, limit, Rect::new(at.x, at.y + 21.0 + j as f32 * 44.0, at.w, 40.0), look)?;
                    }
                }
                other => {
                    self.widget_copy_lines(dc, service.name(), at, look)?;
                    let key = match other {
                        Some(Err(Failed::SignIn)) => service.sign_in(),
                        Some(Err(Failed::Expired)) => service.expired(),
                        Some(Err(Failed::RateLimited)) => "wRateLimited",
                        Some(Err(Failed::Request)) => "wRequestFailed",
                        _ => "wLoading",
                    };
                    self.widget_copy_lines(dc, key, Rect::new(at.x, at.y + 20.0, at.w, (at.h - 34.0).max(58.0)), look)?;
                }
            }
        }
        Ok(())
    }

    fn ai_limit(&self, dc: &Dc, limit: &Limit, at: Rect, look: &Look) -> r::R<()> {
        use super::gfx::Face;
        let label = self.widget_label(limit.kind.label());
        let label = match limit.kind {
            WindowKind::Session => format!("{label} · 5 h"),
            WindowKind::Hours(h) => format!("{label} · {h} h"),
            _ => label.to_string(),
        };
        let pct = format!("{:.0}%", limit.percent);
        let pct_width = self.text_width(&pct, Face::Text, 11.5, 600);
        self.text(dc, &label, Face::Text, 11.5, 500, at.x, at.y + 11.0, 0.0, at.w - pct_width - 6.0, look.fg)?;
        let c = color(look, limit.percent);
        self.text(dc, &pct, Face::Text, 11.5, 600, at.right(), at.y + 11.0, 1.0, pct_width + 2.0, c)?;
        super::widget_bar(dc, Rect::new(at.x, at.y + 16.0, at.w, 5.0), limit.percent as f32 / 100.0, c, look)?;
        if let Some(reset) = limit.reset {
            let remaining = reset.saturating_sub(now_epoch()).div_ceil(60);
            let text = if remaining < 24 * 60 {
                let label = self.widget_label("wResetsIn");
                let (h, m) = (remaining / 60, remaining % 60);
                if h == 0 {
                    format!("{label} {m} min")
                } else {
                    format!("{label} {h} h {m:02} min")
                }
            } else {
                // Work in local wall time, including the offset on the reset date.
                let label = self.widget_label("wResetsOn");
                let local = super::data::local_epoch(reset).unwrap_or(reset);
                let (y, m, d) = cal::date((local / 86_400) as i64);
                let weekday = super::data::day_name(cal::weekday(y, m, d), true);
                let hour = local / 3600 % 24;
                let minute = local / 60 % 60;
                format!("{label} {weekday} {hour:02}:{minute:02}")
            };
            self.text(dc, &text, Face::Text, 10.5, 400, at.x, at.y + 36.0, 0.0, at.w, look.fg2)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
