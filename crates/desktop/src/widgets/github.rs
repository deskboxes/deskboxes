//! GitHub notifications and the signed-in user's contribution calendar.

use super::{
    data::{post_widget, Got},
    icons,
    win::{self, Type, EDGE, HEADER},
    Look, Part,
};
use crate::app::App;
use deskboxes_core::{cal, Rect, Widget};
use deskboxes_render::{self as r, Dc};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

const HOST: &str = "api.github.com";
const GRAPH: &str = "{ viewer { login contributionsCollection { contributionCalendar { totalContributions weeks { contributionDays { date contributionCount } } } } } }";

struct Notification {
    id: u64,
    title: String,
    repo: String,
    reason: &'static str,
    target: WebTarget,
}

#[derive(Clone)]
struct WebTarget {
    page: String,
    details: Option<String>,
}

pub(crate) struct Inbox {
    unread: usize,
    latest: Vec<Notification>,
}

pub(crate) struct Calendar {
    login: String,
    total: u64,
    weeks: Vec<[Option<u64>; 7]>,
}

pub(crate) enum Snapshot {
    InvalidToken,
    Data { inbox: Option<Inbox>, calendar: Option<Calendar> },
}

#[derive(Default)]
pub(super) struct State {
    gen: u64,
    credential: String,
    request: Option<Arc<AtomicBool>>,
    next: Option<Instant>,
    snapshot: Option<Snapshot>,
    token_gen: u64,
    pub(super) token_failed: bool,
}

impl State {
    pub(super) fn due(&mut self, present: bool, credential: &str, now: Instant) -> Option<Instant> {
        let credential = if present { credential } else { "" };
        if self.credential != credential {
            if let Some(request) = self.request.take() {
                request.store(true, Ordering::Release);
            }
            self.gen += 1;
            self.credential = credential.to_string();
            self.next = None;
            self.snapshot = None;
        }
        if !self.credential.is_empty() && self.request.is_none() && self.next.is_none_or(|t| t <= now) {
            let stop = Arc::new(AtomicBool::new(false));
            self.request = Some(stop.clone());
            self.next = None;
            let (gen, credential) = (self.gen, self.credential.clone());
            std::thread::spawn(move || {
                let snapshot = fetch(&credential, &stop);
                if !stop.load(Ordering::Acquire) {
                    post_widget(Got::Github(gen, snapshot));
                }
            });
        }
        self.next
    }

    pub(super) fn got(&mut self, gen: u64, snapshot: Snapshot) {
        if self.gen == gen {
            self.request = None;
            self.next = Some(Instant::now() + Duration::from_secs(600));
            self.snapshot = Some(snapshot);
        }
    }
}

pub(super) fn dpapi(input: &[u8], protect: bool) -> Option<Vec<u8>> {
    let source = CRYPT_INTEGER_BLOB { cbData: input.len().try_into().ok()?, pbData: input.as_ptr().cast_mut() };
    let mut result = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if protect {
            CryptProtectData(&source, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut result)
        } else {
            CryptUnprotectData(&source, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut result)
        }
        .ok()?;
        if result.pbData.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts_mut(result.pbData, result.cbData as usize);
        let copy = bytes.to_vec();
        bytes.fill(0);
        let _ = LocalFree(Some(HLOCAL(result.pbData.cast())));
        Some(copy)
    }
}

fn is_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= 512 && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn encrypt(token: &str) -> Option<String> {
    if !is_token(token) {
        return None;
    }
    let bytes = dpapi(token.as_bytes(), true)?;
    use std::fmt::Write;
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(encoded, "{b:02x}").ok()?;
    }
    Some(encoded)
}

fn decrypt(encoded: &str) -> Option<String> {
    if !encoded.is_ascii() || encoded.len() % 2 != 0 || encoded.len() > 8192 {
        return None;
    }
    let bytes: Vec<u8> = (0..encoded.len()).step_by(2).map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).ok()).collect::<Option<_>>()?;
    let token = String::from_utf8(dpapi(&bytes, false)?).ok()?;
    is_token(&token).then_some(token)
}

fn fetch(credential: &str, stop: &AtomicBool) -> Snapshot {
    // (Made-up answers in GitHub's own form: tools/checks/widgets.py.)
    #[cfg(debug_assertions)]
    if let Some(f) = std::env::var_os("DBX_GITHUB") {
        let v: Value = std::fs::read(f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        return Snapshot::Data { inbox: parse_inbox(&v["inbox"]).map(|(unread, latest)| Inbox { unread, latest }), calendar: parse_calendar(&v["calendar"]) };
    }
    let Some(token) = decrypt(credential) else { return Snapshot::InvalidToken };
    if stop.load(Ordering::Acquire) {
        return Snapshot::InvalidToken;
    }
    let headers = format!("Authorization: Bearer {token}\r\nAccept: application/vnd.github+json\r\nContent-Type: application/json\r\n");
    let inbox = fetch_inbox(&headers, stop);
    if stop.load(Ordering::Acquire) || matches!(inbox, Err("HTTP 401")) {
        return Snapshot::InvalidToken;
    }
    let query = json!({ "query": GRAPH }).to_string();
    let calendar = crate::update::github_graphql(&headers, query.as_bytes())
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| parse_calendar(&v));
    Snapshot::Data { inbox: inbox.ok(), calendar }
}

fn fetch_inbox(headers: &str, stop: &AtomicBool) -> Result<Inbox, &'static str> {
    let mut inbox = Inbox { unread: 0, latest: Vec::new() };
    for page in 1.. {
        if stop.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        let url = format!("https://{HOST}/notifications?all=false&per_page=100&page={page}");
        let bytes = crate::update::web_get_with(&url, &[HOST], headers).map_err(|e| if e == "HTTP 401" { "HTTP 401" } else { "request failed" })?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid response")?;
        let (count, latest) = parse_inbox(&body).ok_or("invalid response")?;
        inbox.unread += count;
        inbox.latest.extend(latest.into_iter().take(6usize.saturating_sub(inbox.latest.len())));
        if body.as_array().is_some_and(|v| v.len() < 100) {
            return Ok(inbox);
        }
    }
    unreachable!()
}

fn parse_inbox(body: &Value) -> Option<(usize, Vec<Notification>)> {
    let rows = body.as_array()?;
    let unread = rows.iter().filter(|row| row["unread"].as_bool() == Some(true));
    let count = unread.clone().count();
    let notifications = unread
        .filter_map(|row| {
            Some(Notification {
                id: row["id"].as_str()?.parse().ok()?,
                title: row["subject"]["title"].as_str()?.to_string(),
                repo: row["repository"]["full_name"].as_str()?.to_string(),
                reason: match row["reason"].as_str().unwrap_or("") {
                    "assign" => "wReasonAssign",
                    "author" => "wReasonAuthor",
                    "comment" => "wReasonComment",
                    "mention" => "wReasonMention",
                    "review_requested" => "wReasonReview",
                    "team_mention" => "wReasonTeam",
                    "subscribed" => "wReasonSubscribed",
                    "state_change" => "wReasonState",
                    "security_alert" => "wReasonSecurity",
                    "manual" => "wReasonManual",
                    "invitation" => "wReasonInvitation",
                    _ => "wReasonOther",
                },
                target: web_target(row["repository"]["full_name"].as_str()?, row["subject"]["url"].as_str().unwrap_or("")),
            })
        })
        .take(6)
        .collect();
    Some((count, notifications))
}

fn safe_segment(segment: &str) -> bool {
    !matches!(segment, "" | "." | "..") && segment.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn web_target(repo: &str, api: &str) -> WebTarget {
    let Some((owner, name)) = repo.split_once('/').filter(|(o, n)| safe_segment(o) && safe_segment(n)) else {
        return WebTarget { page: "https://github.com/notifications".to_string(), details: None };
    };
    let base = format!("https://github.com/{owner}/{name}");
    let Some((kind, id)) = api
        .strip_prefix(&format!("https://api.github.com/repos/{repo}/"))
        .and_then(|path| path.split_once('/'))
        .filter(|(kind, id)| safe_segment(kind) && safe_segment(id))
    else {
        return WebTarget { page: base, details: None };
    };
    let (page, lookup) = match kind {
        "pulls" => (format!("{base}/pull/{id}"), false),
        "issues" | "discussions" => (format!("{base}/{kind}/{id}"), false),
        "commits" => (format!("{base}/commit/{id}"), false),
        "releases" => (format!("{base}/releases"), true),
        _ => (base, true),
    };
    WebTarget { page, details: lookup.then(|| api.to_string()) }
}

fn resolve_page(api: &str, repo: &str, credential: &str) -> Option<String> {
    let token = decrypt(credential)?;
    let headers = format!("Authorization: Bearer {token}\r\nAccept: application/vnd.github+json\r\n");
    let bytes = crate::update::web_get_with(api, &[HOST], &headers).ok()?;
    let data: Value = serde_json::from_slice(&bytes).ok()?;
    let url = data["html_url"].as_str()?;
    let prefix = format!("https://github.com/{repo}/");
    (url.starts_with(&prefix) && !url.contains('\\') && !url.chars().any(|c| c.is_control() || c.is_whitespace())).then(|| url.to_string())
}

fn parse_calendar(body: &Value) -> Option<Calendar> {
    let viewer = &body["data"]["viewer"];
    let calendar = &viewer["contributionsCollection"]["contributionCalendar"];
    let mut weeks = Vec::new();
    for week in calendar["weeks"].as_array()? {
        let mut days = [None; 7];
        for day in week["contributionDays"].as_array()? {
            let (y, m, d) = cal::parse_date(day["date"].as_str()?)?;
            let monday_first = cal::weekday(y, m, d);
            days[((monday_first + 1) % 7) as usize] = Some(day["contributionCount"].as_u64()?);
        }
        weeks.push(days);
    }
    Some(Calendar { login: viewer["login"].as_str()?.to_string(), total: calendar["totalContributions"].as_u64()?, weeks })
}

/// The sizes of the contributions' squares (the option `squares`): from one week or day to the next,
/// the room between two squares, and their corners.
const SQUARES: [(&str, f32, f32, f32); 3] = [("", 6.0, 1.0, 1.0), ("large", 8.0, 1.0, 1.5), ("xl", 12.0, 2.0, 2.0)];
/// The line of text over the squares: its room, and at least that where there is no more.
const DAYS_Y: f32 = 20.0;
const DAYS_LEAST: f32 = 18.0;
/// The weeks GitHub tells of: a year, begun and unfinished ones too.
const YEAR: usize = 53;

/// How everything has its place: the squares fill their row, whole pixels each, so how many weeks
/// there are follows from their size. The notifications get the room that is left.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan {
    /// The contributions with the line of text over them, and that line's middle.
    at: Rect,
    title: f32,
    /// Where the squares begin, from one to the next, the room between two, their corners.
    top: f32,
    pitch: f32,
    gap: f32,
    round: f32,
    weeks: usize,
    /// How many notifications there are cards for.
    cards: usize,
}

impl Plan {
    /// In `rc`, with `year` weeks to show.
    fn new(rc: Rect, squares: &str, scale: f32, year: usize) -> Plan {
        let at = win::content(rc);
        let &(name, mut day, gap, round) = SQUARES.iter().find(|s| s.0 == squares).unwrap_or(&SQUARES[0]);
        // (On whole pixels: every square as sharp and as large as the next.)
        let px = 1.0 / scale;
        let snap = |v: f32| (v * scale).round() / scale;
        let gap = snap(gap).max(px);
        // (Smaller than meant after that, a year ends well before the widget does: a pixel more, then.)
        let short = at.w > snap(day) * (year + 2) as f32;
        let mut pitch = snap(day) + if short { px } else { 0.0 };
        // (In the small one with the roundest corners there is a little less room than the largest need.)
        while 7.0 * pitch - gap + DAYS_LEAST > at.h + 0.01 && pitch > 2.0 * px {
            pitch -= px;
            day = day.min(pitch);
        }
        let top = at.bottom() - 7.0 * pitch + gap;
        let h = DAYS_Y + 7.0 * day;
        let at = Rect::new(at.x, at.bottom() - h, at.w, h);
        let small = rc.w < 200.0;
        let most = if small { 1 } else if rc.h < 250.0 { 2 } else { 5 };
        // (Two lines need 37. The small one's card has only one, and no room beside larger squares.)
        let cards = match name {
            "" => most,
            _ if small => 0,
            _ => most.min(((at.y - HEADER) / 37.0).max(0.0) as usize),
        };
        Plan { at, title: (top - (DAYS_Y - 8.0)).max(HEADER + 8.0), top, pitch, gap, round, weeks: ((at.w / pitch + 0.01) as usize).min(year), cards }
    }

    /// The card of notification `index`.
    fn card(&self, rc: Rect, index: usize) -> Rect {
        let pitch = ((self.at.y - HEADER) / self.cards.max(1) as f32).min(46.0);
        Rect::new(EDGE, HEADER + index as f32 * pitch, rc.w - 2.0 * EDGE, pitch - 4.0)
    }

    /// Whether a line of text has room between the header and the contributions' own.
    fn line(&self) -> bool {
        self.title - LINE >= 16.0
    }
}

/// The middle of that line.
const LINE: f32 = HEADER + 6.0;

/// How many weeks `w` shows with each size of its squares, for Settings.
pub(super) fn weeks(w: &Widget, scale: f32) -> [usize; 3] {
    let (dw, dh) = super::inner_dims(w);
    SQUARES.map(|(name, ..)| Plan::new(Rect::new(0.0, 0.0, dw, dh), name, scale, YEAR).weeks)
}

impl App {
    pub(super) fn github_set_token(&mut self, token: &str) {
        self.wid.github.token_gen += 1;
        self.wid.github.token_failed = false;
        let gen = self.wid.github.token_gen;
        if token.is_empty() {
            self.github_token_got(gen, Some(String::new()));
            return;
        }
        let token = token.to_string();
        std::thread::spawn(move || post_widget(Got::GithubToken(gen, encrypt(&token))));
    }

    pub(super) fn github_token_got(&mut self, gen: u64, token: Option<String>) {
        if gen != self.wid.github.token_gen {
            return;
        }
        if let Some(token) = token {
            self.settings.github_token = token;
            self.save_settings_soon();
        } else {
            self.wid.github.token_failed = true;
        }
        self.widget_changed();
    }

    /// Its places now.
    fn github_plan(&self, w: &Widget, rc: Rect) -> Plan {
        let year = match &self.wid.github.snapshot {
            Some(Snapshot::Data { calendar: Some(c), .. }) => c.weeks.len(),
            _ => YEAR,
        };
        Plan::new(rc, w.opt("squares"), self.scale, year)
    }

    pub(super) fn github_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if self.settings.github_token.is_empty() || matches!(self.wid.github.snapshot, Some(Snapshot::InvalidToken)) {
            return vec![(rc, Part::Setup)];
        }
        let mut parts = Vec::new();
        if let Some(Snapshot::Data { inbox: Some(inbox), .. }) = &self.wid.github.snapshot {
            let plan = self.github_plan(w, rc);
            parts.extend(inbox.latest.iter().take(plan.cards).enumerate().map(|(i, n)| (plan.card(rc, i), Part::Notify(n.id))));
        }
        parts.push((win::head_button(rc, 0), Part::Tool(0)));
        parts
    }

    pub(super) fn github_click(&mut self, w: &Widget, part: Part) {
        match part {
            Part::Setup => self.widget_customize(w.id),
            Part::Tool(0) => {
                if self.moves(w) {
                    self.anim_start(w.id, "refresh", 0.333);
                }
                self.wid.github.next = None;
                self.widget_tick();
            }
            Part::Notify(id) => {
                let Some(Snapshot::Data { inbox: Some(inbox), .. }) = &self.wid.github.snapshot else { return };
                let Some(item) = inbox.latest.iter().find(|n| n.id == id) else { return };
                let target = item.target.clone();
                let repo = item.repo.clone();
                let credential = self.settings.github_token.clone();
                std::thread::spawn(move || {
                    let url = target.details.as_deref().and_then(|api| resolve_page(api, &repo, &credential)).unwrap_or(target.page);
                    deskboxes_shell::com_sta();
                    super::data::open_file(std::path::Path::new(&url));
                });
            }
            _ => {}
        }
    }

    pub(super) fn paint_github(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let refresh = win::head_button(rc, 0);
        if self.settings.github_token.is_empty() || matches!(self.wid.github.snapshot, Some(Snapshot::InvalidToken)) {
            self.win_header(dc, &icons::CODE, self.widget_label("wGithub"), rc.w - EDGE, look)?;
            return self.widget_empty(dc, &icons::KEY, "wGithubSetup", rc, look);
        }
        self.widget_refresh(dc, w.id, refresh, self.widget_hot(w.id, Part::Tool(0)), look)?;
        let small = rc.w < 200.0;
        let Some(Snapshot::Data { inbox, calendar }) = &self.wid.github.snapshot else {
            self.win_header(dc, &icons::CODE, self.widget_label("wGithub"), refresh.x, look)?;
            return self.widget_empty(dc, &icons::CODE, "wLoading", rc, look);
        };
        let plan = self.github_plan(w, rc);
        // How many are not read yet: in the header, or on the small one under it.
        let mut right = refresh.x;
        if let Some(inbox) = inbox {
            let unread = format!("{} · {}", self.widget_label("wUnreadShort"), inbox.unread);
            if small {
                // (Under the newest one's title on its card, or alone.)
                if (inbox.latest.is_empty() || plan.cards == 0) && plan.line() {
                    self.win_text(dc, &unread, Type::Caption, EDGE, LINE, 0.0, rc.w - 2.0 * EDGE, look.fg2)?;
                }
            } else {
                right -= self.win_text(dc, &unread, Type::Caption, right - 4.0, HEADER / 2.0, 1.0, 140.0, look.fg2)? + 12.0;
            }
        }
        self.win_header(dc, &icons::CODE, self.widget_label("wGithub"), right, look)?;
        let at = plan.at;
        let said = match inbox {
            None => Some("wGithubNotificationsFailed"),
            Some(inbox) if inbox.latest.is_empty() && !small => Some("wGithubNone"),
            _ => None,
        };
        if let Some(key) = said {
            if plan.cards > 0 {
                self.win_lines(dc, self.widget_label(key), EDGE, (HEADER + at.y) / 2.0 - 4.0, rc.w - 2.0 * EDGE, 2, look.fg2)?;
            } else if plan.line() {
                // (Two lines, where it takes them: right over the contributions' own.)
                let (words, width) = (self.widget_label(key), rc.w - 2.0 * EDGE);
                let cy = if self.win_width(words, Type::Caption) > width { plan.title - 24.0 } else { LINE };
                self.win_lines(dc, words, EDGE, cy, width, 2, look.fg2)?;
            }
        }
        for (i, n) in inbox.iter().flat_map(|x| &x.latest).take(plan.cards).enumerate() {
            let row = plan.card(rc, i);
            self.win_card(dc, row, self.widget_hot(w.id, Part::Notify(n.id)), look)?;
            let pad = if small { 8.0 } else { 12.0 };
            let (x, width, mid) = (row.x + pad, row.w - 2.0 * pad, row.y + row.h / 2.0);
            // (The roundest corners leave the small one a card of one line.)
            if row.h < 33.0 {
                self.win_text(dc, &n.title, Type::Strong, x, mid, 0.0, width, look.fg)?;
                continue;
            }
            self.win_text(dc, &n.title, Type::Strong, x, mid - 8.0, 0.0, width, look.fg)?;
            let detail = match inbox {
                Some(inbox) if small => format!("{} · {}", self.widget_label("wUnreadShort"), inbox.unread),
                _ => format!("{} · {}", n.repo, self.widget_label(n.reason)),
            };
            self.win_text(dc, &detail, Type::Caption, x, mid + 9.0, 0.0, width, look.fg2)?;
        }
        let Some(calendar) = calendar else {
            return self.win_lines(dc, self.widget_label("wGithubCalendarFailed"), at.x, at.y + at.h / 2.0, at.w, 3, look.fg2);
        };
        let mut title = format!("{} · {}", self.widget_label("wGithubContributions"), calendar.total);
        if !small && !calendar.login.is_empty() {
            title.push_str(&format!(" · {}", calendar.login));
        }
        let Plan { top, pitch, gap, .. } = plan;
        self.win_text(dc, &title, Type::Caption, at.x, plan.title, 0.0, at.w, look.fg2)?;
        // (The newest ones.)
        let columns = &calendar.weeks[calendar.weeks.len().saturating_sub(plan.weeks)..];
        for (x, week) in columns.iter().enumerate() {
            for (y, count) in week.iter().enumerate() {
                let Some(count) = count else { continue };
                let fill = match count {
                    0 => super::gfx::alpha(look.fg, 0.09),
                    1..=2 => super::gfx::alpha(look.up, 0.36),
                    3..=5 => super::gfx::alpha(look.up, 0.58),
                    6..=9 => super::gfx::alpha(look.up, 0.79),
                    _ => look.up,
                };
                r::fill_round(dc, r::rect(at.x + x as f32 * pitch, top + y as f32 * pitch, pitch - gap, pitch - gap), plan.round, fill)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_targets_fit_above_the_calendar() {
        // (Its size, and how many notifications beside squares of each size.)
        for (width, height, counts) in [(164.0, 164.0, [1, 0, 0]), (344.0, 224.0, [2, 2, 1]), (344.0, 344.0, [5, 5, 5])] {
            for ((squares, ..), count) in SQUARES.iter().zip(counts) {
                for inset in [0.0, 3.2] {
                    let rc = Rect::new(0.0, 0.0, width - 2.0 * inset, height - 2.0 * inset);
                    let plan = Plan::new(rc, squares, 1.0, YEAR);
                    // (Round corners can take the room of one, not of the only one.)
                    assert!(plan.cards == count || inset > 0.0 && count > 1 && plan.cards == count - 1, "{width} {squares} {inset}: {}", plan.cards);
                    let count = plan.cards;
                    if count > 0 {
                        let last = plan.card(rc, count - 1);
                        assert!(last.h >= if width < 200.0 { 17.0 } else { 33.0 }, "{last:?}");
                        assert!(last.bottom() <= plan.at.y + 0.01);
                    }
                }
            }
        }
    }

    #[test]
    fn squares_are_whole_pixels_inside_the_widget() {
        for (width, height) in [(164.0, 164.0), (344.0, 224.0), (344.0, 344.0)] {
            for inset in [0.0, 1.6, 3.2] {
                let rc = Rect::new(0.0, 0.0, width - 2.0 * inset, height - 2.0 * inset);
                for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
                    let mut before = usize::MAX;
                    for (squares, ..) in SQUARES {
                        let p = Plan::new(rc, squares, scale, YEAR);
                        let what = format!("{squares:?} in {rc:?} at {scale}: {p:?}");
                        for v in [p.pitch, p.gap] {
                            assert!((v * scale - (v * scale).round()).abs() < 0.01 && v * scale > 0.5, "{what}");
                        }
                        assert!(p.top + 7.0 * p.pitch - p.gap <= win::content(rc).bottom() + 0.01, "{what}");
                        assert!(p.weeks as f32 * p.pitch <= win::content(rc).w + 0.5, "{what}");
                        // (The line over them: clear of the header's, and of the squares.)
                        assert!(p.title >= HEADER + 8.0 && p.top - p.title >= 9.5, "{what}");
                        // Larger squares, fewer weeks: each size is another one, also on the smallest.
                        assert!(p.weeks > 0 && p.weeks < before, "{what}");
                        before = p.weeks;
                    }
                }
            }
        }
    }

    #[test]
    fn weeks_shown_with_each_size_of_the_squares() {
        let of = |size: &str| weeks(&Widget { kind: "github".into(), size: size.into(), ..Default::default() }, 1.0);
        assert_eq!([of("s"), of("m"), of("l")], [[23, 17, 11], [53, 40, 26], [53, 40, 26]]);
        // An option of a later version: as it comes.
        let rc = Rect::new(0.0, 0.0, 344.0, 224.0);
        assert_eq!(Plan::new(rc, "huge", 1.0, YEAR), Plan::new(rc, "", 1.0, YEAR));
    }

    #[test]
    fn unread_notifications_and_urls() {
        let (unread, notifications) = parse_inbox(&json!([
            {"id":"42","unread":true,"reason":"review_requested","repository":{"full_name":"octo/example"},
             "subject":{"title":"Fix the widget","url":"https://api.github.com/repos/octo/example/pulls/5"}},
            {"id":"43","unread":false,"subject":{}},
            {"id":"44","unread":true,"reason":"invitation","repository":{"full_name":"octo/example"},
             "subject":{"title":"An invitation","url":null}}
        ]))
        .unwrap();
        assert_eq!(unread, 2);
        assert_eq!(notifications[0].reason, "wReasonReview");
        assert_eq!(notifications[0].target.page, "https://github.com/octo/example/pull/5");
        assert_eq!(notifications[1].target.page, "https://github.com/octo/example");
        assert_eq!(web_target("octo@example/../../", "file:///C:/").page, "https://github.com/notifications");
        let api = "https://api.github.com/repos/octo/example/releases/12";
        let target = web_target("octo/example", api);
        assert_eq!(target.details.as_deref(), Some(api));
        assert_eq!(target.page, "https://github.com/octo/example/releases");
        assert!(parse_inbox(&json!({"message":"Bad credentials"})).is_none());
    }

    #[test]
    fn contribution_calendar_aligns_partial_weeks() {
        let calendar = parse_calendar(&json!({"data":{"viewer":{"login":"octo","contributionsCollection":{
            "contributionCalendar":{"totalContributions":5,"weeks":[{"contributionDays":[
                {"date":"2026-01-02","contributionCount":5},{"date":"2026-01-03","contributionCount":0}
            ]}]}
        }}}}))
        .unwrap();
        assert_eq!(calendar.login, "octo");
        assert_eq!(calendar.total, 5);
        assert_eq!(calendar.weeks[0], [None, None, None, None, None, Some(5), Some(0)]);
        assert!(parse_calendar(&json!({"errors":[{"message":"Bad credentials"}]})).is_none());
    }

    #[test]
    fn fuzz_github_answers() {
        let inbox = r#"[{"id":"123","unread":true,"reason":"mention","subject":{"title":"T","url":"https://api.github.com/repos/o/r/pulls/7"},"repository":{"full_name":"o/r"}},{"id":"4","unread":false}]"#;
        let cal = r#"{"data":{"viewer":{"login":"me","contributionsCollection":{"contributionCalendar":{"totalContributions":5,"weeks":[{"contributionDays":[{"date":"2026-11-29","contributionCount":5}]}]}}}}}"#;
        deskboxes_fuzz::Fuzz::json("github_answers").seed(inbox).seed(cal).words(&["https://api.github.com/repos/o/r/releases/1", "../..", "o/r/x", "o/..", "@evil.com/x", "issues/1?x"]).run(|b| {
            let Ok(v) = serde_json::from_slice::<Value>(b) else { return };
            if let Some((count, list)) = parse_inbox(&v) {
                assert!(list.len() <= 6 && list.len() <= count);
                for n in list {
                    assert!(n.target.page.starts_with("https://github.com/") && !n.target.page.contains(['\\', '@', '?', '#', ' ']) && !n.target.page.contains("/../"), "{}", n.target.page);
                    assert!(n.target.details.is_none_or(|d| d.starts_with("https://api.github.com/repos/")));
                }
            }
            parse_calendar(&v);
        });
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/github.rs"));
