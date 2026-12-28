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

/// The contributions' squares as they come, and the smallest and largest there are.
const SIZE: f32 = 5.0;
const SIZES: (f32, f32) = (4.0, 24.0);
/// The room between two of them as it comes, and the most.
const GAP: f32 = 1.0;
const GAP_MOST: f32 = 6.0;
/// The shortest time range, in weeks, and the weeks GitHub tells of: a year, begun and unfinished
/// ones too.
const WEEKS_LEAST: usize = 2;
const YEAR: usize = 53;
/// The line of text over the squares: its room, and at least that where there is no more.
const DAYS_Y: f32 = 20.0;
const DAYS_LEAST: f32 = 18.0;

/// What was chosen for the contributions, each on its own: how large the squares are (the option
/// `squares`), the room between them (`squaregap`) and how many weeks there are at most (`weeksback`;
/// else as many as fit).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Want {
    size: f32,
    gap: f32,
    weeks: usize,
}

impl Want {
    fn of(w: &Widget) -> Want {
        let num = |k: &str| w.opt(k).parse::<f32>().ok().filter(|v| v.is_finite());
        let size = match w.opt("squares") {
            // (0.3.0 beta 6 had these two.)
            "large" => 7.0,
            "xl" => 10.0,
            _ => num("squares").unwrap_or(SIZE).round().clamp(SIZES.0, SIZES.1),
        };
        let gap = num("squaregap").unwrap_or(usual_gap(w)).round().clamp(0.0, GAP_MOST);
        Want { size, gap, weeks: num("weeksback").map_or(YEAR, |v| (v as usize).clamp(WEEKS_LEAST, YEAR)) }
    }
}

/// The room between the squares until it is chosen. (Beta 6's largest had more.)
fn usual_gap(w: &Widget) -> f32 {
    if w.opt("squares") == "xl" { 2.0 } else { GAP }
}

/// How everything has its place: whole pixels for every square, the newest weeks of those that fit in
/// the row, and the notifications in the room that is left.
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
    /// How many weeks there is room for.
    fit: usize,
    /// How many notifications there are cards for.
    cards: usize,
}

/// `size` and `gap` in whole pixels: from one square to the next, and the room between two.
fn pixels(size: f32, gap: f32, scale: f32) -> (f32, f32) {
    let snap = |v: f32| (v * scale).round() / scale;
    // (The square's size without regard to the gap: moving one does not change the other.)
    let square = snap(size + GAP) - snap(GAP);
    let gap = if gap > 0.0 { snap(gap).max(1.0 / scale) } else { 0.0 };
    (square + gap, gap)
}

/// Whether such squares have room in `rc` with their line of text.
fn has_room(rc: Rect, size: f32, gap: f32, scale: f32) -> bool {
    let (pitch, gap) = pixels(size, gap, scale);
    7.0 * pitch - gap + DAYS_LEAST <= win::content(rc).h + 0.01
}

/// The largest of `from` down to `to` for which `ok` holds, in whole steps.
fn largest(from: f32, to: f32, ok: impl Fn(f32) -> bool) -> f32 {
    let mut v = from;
    while v > to && !ok(v) {
        v -= 1.0;
    }
    v.max(to)
}

impl Want {
    /// What of it has room in `rc`: chosen in a larger widget, the squares get smaller here.
    fn within(self, rc: Rect, scale: f32) -> Want {
        let size = largest(self.size, SIZES.0, |v| has_room(rc, v, self.gap, scale));
        Want { size, gap: largest(self.gap, 0.0, |v| has_room(rc, size, v, scale)), ..self }
    }
}

impl Plan {
    /// In `rc`, with `year` weeks to show.
    fn new(rc: Rect, want: Want, scale: f32, year: usize) -> Plan {
        let within = win::content(rc);
        let Want { size, gap, weeks } = want.within(rc, scale);
        let usual = (size, gap) == (SIZE, GAP);
        let (mut pitch, gap) = pixels(size, gap, scale);
        // (Smaller than meant on whole pixels, a year would end well before the widget does: a pixel more, then.)
        if usual && within.w > pitch * (year + 2) as f32 {
            pitch += 1.0 / scale;
        }
        let top = within.bottom() - 7.0 * pitch + gap;
        let h = DAYS_Y + if usual { 7.0 * (SIZE + GAP) } else { 7.0 * pitch - gap + GAP };
        let at = Rect::new(within.x, within.bottom() - h, within.w, h);
        let room = at.y - HEADER;
        // (Two lines need 35, and 37 under each other; an only card can do with one line.)
        let most = if rc.w < 200.0 || rc.h < 250.0 { 1 } else { 5 };
        let cards = (((room + 2.0) / 37.0).max(0.0) as usize).max(usize::from(room >= 27.5)).min(most);
        let fit = ((within.w / pitch + 0.01) as usize).min(year);
        Plan { at, title: (top - (DAYS_Y - 8.0)).max(HEADER + 8.0), top, pitch, gap, round: (size / 5.0).clamp(1.0, 4.0), weeks: weeks.min(fit), fit, cards }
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

/// The contributions of `w` for its settings: what is shown, and what each can be set to beside the
/// others. All that can be chosen has room, so every step changes something.
pub(super) fn settings(w: &Widget, scale: f32) -> Value {
    let (dw, dh) = super::inner_dims(w);
    let rc = Rect::new(0.0, 0.0, dw, dh);
    let want = Want::of(w).within(rc, scale);
    let plan = Plan::new(rc, want, scale, YEAR);
    json!({
        "size": want.size, "sizeDef": SIZE, "sizeMin": SIZES.0, "sizeMax": largest(SIZES.1, want.size, |v| has_room(rc, v, want.gap, scale)),
        "gap": want.gap, "gapDef": usual_gap(w), "gapMax": largest(GAP_MOST, want.gap, |v| has_room(rc, want.size, v, scale)),
        "weeks": plan.weeks, "weeksMin": WEEKS_LEAST, "weeksMax": plan.fit,
    })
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
        Plan::new(rc, Want::of(w), self.scale, year)
    }

    /// What it waits for from the user: a token, or another one (GitHub turned this one away).
    fn github_wants(&self) -> Option<&'static str> {
        if self.settings.github_token.is_empty() {
            Some(self.widget_label("wGithubSetup"))
        } else if matches!(self.wid.github.snapshot, Some(Snapshot::InvalidToken)) {
            Some(self.widget_label("wGithubRefused"))
        } else {
            None
        }
    }

    pub(super) fn github_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if let Some(wants) = self.github_wants() {
            return vec![(self.win_ask_places(win::under_header(rc), wants, self.widget_label("wOpenSettings")).3, Part::Setup)];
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
                    self.anim_start(w.id, "refresh", crate::pace::SCREEN);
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
        if let Some(wants) = self.github_wants() {
            self.win_header(dc, &icons::CODE, self.widget_label("wGithub"), rc.w - EDGE, look)?;
            return self.win_ask(dc, win::under_header(rc), &icons::KEY, wants, self.widget_label("wOpenSettings"), self.widget_hot(w.id, Part::Setup), look);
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
                // (Two lines, where it takes them and they have room: right over the contributions' own.)
                let (words, width) = (self.widget_label(key), rc.w - 2.0 * EDGE);
                let two = self.win_width(words, Type::Caption) > width && plan.title >= HEADER + 26.0;
                self.win_lines(dc, words, EDGE, if two { plan.title - 24.0 } else { LINE }, width, if two { 2 } else { 1 }, look.fg2)?;
            }
        }
        for (i, n) in inbox.iter().flat_map(|x| &x.latest).take(plan.cards).enumerate() {
            let row = plan.card(rc, i);
            self.win_card(dc, row, self.widget_hot(w.id, Part::Notify(n.id)), look)?;
            let pad = if small { 8.0 } else { 12.0 };
            let (x, width, mid) = (row.x + pad, row.w - 2.0 * pad, row.y + row.h / 2.0);
            // (Large squares, or the roundest corners, leave a card of one line.)
            if row.h < 31.0 {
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

    const AS_IT_COMES: Want = Want { size: SIZE, gap: GAP, weeks: YEAR };

    /// The three sizes, also with the roundest corners.
    fn places() -> impl Iterator<Item = Rect> {
        [(164.0, 164.0), (344.0, 164.0), (344.0, 344.0)].into_iter().flat_map(|(w, h)| [0.0, 1.6, 3.2].map(|e| Rect::new(0.0, 0.0, w - 2.0 * e, h - 2.0 * e)))
    }

    #[test]
    fn notifications_get_the_room_the_squares_leave() {
        for (rc, most) in places().zip([1, 1, 1, 1, 1, 1, 5, 5, 5]) {
            assert_eq!(Plan::new(rc, AS_IT_COMES, 1.0, YEAR).cards, most);
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
                for size in 4..=24 {
                    let mut before = usize::MAX;
                    for gap in 0..=6 {
                        let plan = Plan::new(rc, Want { size: size as f32, gap: gap as f32, weeks: YEAR }, scale, YEAR);
                        // (Squares made smaller to fit can leave more room again.)
                        assert!(plan.cards <= most && (plan.cards <= before || !has_room(rc, size as f32, gap as f32, scale)), "{plan:?}");
                        before = plan.cards;
                        if plan.cards > 0 {
                            let last = plan.card(rc, plan.cards - 1);
                            assert!(last.h >= if rc.h < 250.0 { 17.0 } else { 31.0 }, "{last:?}");
                            assert!(last.bottom() <= plan.at.y + 0.01);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn squares_are_whole_pixels_inside_the_widget() {
        for rc in places() {
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
                for size in 4..=24 {
                    for gap in 0..=6 {
                        let p = Plan::new(rc, Want { size: size as f32, gap: gap as f32, weeks: YEAR }, scale, YEAR);
                        let what = format!("{size} and {gap} in {rc:?} at {scale}: {p:?}");
                        for v in [p.pitch, p.gap] {
                            assert!((v * scale - (v * scale).round()).abs() < 0.01, "{what}");
                        }
                        assert!(p.pitch - p.gap >= 2.0 && (p.gap > 0.0 || gap == 0 || !has_room(rc, size as f32, gap as f32, scale)), "{what}");
                        assert!((p.top + 7.0 * p.pitch - p.gap - win::content(rc).bottom()).abs() < 0.01, "{what}");
                        assert!(p.weeks >= WEEKS_LEAST && p.weeks as f32 * p.pitch <= win::content(rc).w + 0.5, "{what}");
                        // (The line over them: clear of the header's, and of the squares.)
                        assert!(p.title >= HEADER + 8.0 && p.top - p.title >= 9.5, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn range_size_and_spacing_are_set_on_their_own() {
        let widget = |size: &str, opts: &[(&str, String)]| {
            let mut w = Widget { kind: "github".into(), size: size.into(), ..Default::default() };
            w.opts.extend(opts.iter().map(|(k, v)| (k.to_string(), v.clone())));
            w
        };
        for size in ["s", "m", "l"] {
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
                let get = |w: &Widget| {
                    let v = settings(w, scale);
                    let n = |k: &str| v[k].as_f64().unwrap() as usize;
                    [(n("size"), n("sizeMin"), n("sizeMax")), (n("gap"), 0, n("gapMax")), (n("weeks"), n("weeksMin"), n("weeksMax"))]
                };
                let plan = |w: &Widget| {
                    let (dw, dh) = super::super::inner_dims(w);
                    Plan::new(Rect::new(0.0, 0.0, dw, dh), Want::of(w), scale, YEAR)
                };
                let [(_, least, most), ..] = get(&widget(size, &[]));
                for squares in least..=most {
                    let w = widget(size, &[("squares", squares.to_string())]);
                    let [a, gaps, _] = get(&w);
                    assert_eq!((a.0, gaps.0), (squares, 1));
                    for gap in 0..=gaps.2 {
                        let w = widget(size, &[("squares", squares.to_string()), ("squaregap", gap.to_string())]);
                        let [a, b, weeks] = get(&w);
                        // Each has what was chosen, whatever the others are, and can be chosen again.
                        assert_eq!((a.0, b.0), (squares, gap), "{size} {scale}");
                        assert!(a.2 >= a.0 && b.2 >= b.0 && weeks.2 > weeks.1);
                        let before = plan(&w);
                        for back in weeks.1..=weeks.2 {
                            let w = widget(size, &[("squares", squares.to_string()), ("squaregap", gap.to_string()), ("weeksback", back.to_string())]);
                            // The time range moves nothing else.
                            assert_eq!(plan(&w), Plan { weeks: back, ..before });
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn contributions_as_they_come_and_as_beta_6_kept_them() {
        let of = |size: &str, squares: &str| {
            let w = Widget { kind: "github".into(), size: size.into(), opts: [("squares".to_string(), squares.to_string())].into(), ..Default::default() };
            let (dw, dh) = super::super::inner_dims(&w);
            let p = Plan::new(Rect::new(0.0, 0.0, dw, dh), Want::of(&w), 1.0, YEAR);
            (p.weeks, p.pitch, p.gap, p.cards)
        };
        assert_eq!([of("s", ""), of("m", ""), of("l", "")], [(22, 6.0, 1.0, 1), (52, 6.0, 1.0, 1), (52, 6.0, 1.0, 5)]);
        assert_eq!([of("s", "large"), of("m", "large"), of("l", "large")], [(16, 8.0, 1.0, 1), (39, 8.0, 1.0, 1), (39, 8.0, 1.0, 5)]);
        assert_eq!([of("s", "xl"), of("m", "xl"), of("l", "xl")], [(11, 12.0, 2.0, 0), (26, 12.0, 2.0, 0), (26, 12.0, 2.0, 4)]);
        // What no version wrote: as it comes.
        assert_eq!([of("m", "huge"), of("m", "NaN")], [of("m", ""); 2]);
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
