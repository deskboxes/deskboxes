//! The calendar: today as a tile (small), with what is coming up (medium), or a month (large):
//! today in the accent color, Sundays and days off in red, a dot under days with events, the
//! picked day's events at the bottom. The month is laid out as the one under Windows' clock (measured),
//! a little closer together: the widget is as high as that without its foot. Events are kept in the settings (Settings › Widgets);
//! public holidays come from `cal::holidays` (the Windows region's, or one chosen).

use crate::beat::Gone;
use super::gfx::{alpha, mix};
use super::win::{self, Type, EDGE, HEADER};
use super::{data, icons, on, size_of, Look, Part};
use crate::app::{ease_out, App};
use crate::flex::Pressed;
use deskboxes_core::cal;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, Color, Dc};
use std::time::Instant;

/// Something on a day.
pub struct Item {
    pub time: String,
    pub title: String,
    pub holiday: bool,
    pub off: bool,
}

const HEAD: f32 = 72.0;
const FOOT: f32 = 40.0;
const PAD: f32 = super::win::EDGE;
/// Beside the days: their circles all but fill their cells, and the first one is under the title.
const SIDE: f32 = 3.0;
/// How many rows of four months, or years, there are to see.
const ROWS: i64 = 4;
/// How long the calendar scrolls to another month: as the one under Windows' clock (measured: 250 ms,
/// by the same curve).
const SETTLED_S: f64 = 0.25;
/// Going out to the months or years, and back in, as WinUI's calendar does (its template's times and
/// sizes): what was there goes first, smaller or larger, and then the other one comes the same way.
const LEAVE_S: f32 = 0.15;
const ZOOM_S: f32 = 0.5;
const SMALLER: f32 = 0.84;
const LARGER: f32 = 1.29;
/// How long its new title takes to come meanwhile.
const TITLE_S: f32 = crate::pace::QUICK;
/// How long a day picked takes; what is on it.
const PICK_S: f32 = crate::pace::NORMAL;
/// The disc of a day in the medium one's week, its radius, and how high a card with an event is.
const DAY: f32 = 14.0;
const CARD: f32 = 48.0;

/// Of the months (`mode` 1) or years (2) as one long strip of rows of four: the row that year (or
/// decade) `val` starts in. The years stand as in Windows' calendar, 2018 first in its row.
fn first_row(mode: u8, val: i64) -> i64 {
    if mode == 1 { val * 3 } else { (val * 10 - 2).div_euclid(4) }
}

/// How strongly what is in month (year, decade) `of` stands out while the calendar is `part` of a row on
/// from a row that shows `a` to one that shows `b`: 1 in full color, 0 gray. It goes over with the
/// scrolling: what is gray and stays so is gray all the way. (Windows' own turns all of it white.)
fn stands_out((a, b, part): (i64, i64, f32), of: i64) -> f32 {
    (if a == of { 1.0 - part } else { 0.0 }) + (if b == of { part } else { 0.0 })
}

/// What is `i`th in that strip: a month counted from year 0, or a year.
fn strip_at(mode: u8, i: i64) -> i64 {
    if mode == 1 { i } else { i + 2 }
}

/// A place going to another, fast at first: a new one to go to on the way takes it there from where
/// it is.
#[derive(Clone, Copy)]
pub struct Scroll {
    from: f64,
    to: f64,
    t0: Instant,
}

impl Scroll {
    fn rest(at: f64) -> Scroll {
        Scroll { from: at, to: at, t0: Instant::now() }
    }

    /// Where it is `t` seconds on.
    fn at(&self, t: f64) -> f64 {
        self.from + (self.to - self.from) * f64::from(crate::app::ease_out((t / SETTLED_S) as f32))
    }

    fn now(&self) -> f64 {
        self.at(self.t0.elapsed().as_secs_f64())
    }

    /// On to `to` from where it is at `t` (no more than `far` away from it).
    fn toward(&self, to: f64, far: f64, t: f64) -> Scroll {
        Scroll { from: self.at(t).clamp(to - far, to + far), to, t0: Instant::now() }
    }
}

/// What a calendar shows: its days (0), a year's months (1) or a decade's years (2), and which
/// month, year or decade; its first row (`cal_row`); the picked day; whether that is not today's month.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
    mode: u8,
    val: i64,
    row: i64,
    sel: Option<i64>,
    off: bool,
}

/// A calendar moving from what it showed to what it shows.
pub struct CalAnim {
    mode: u8,
    /// The first row it scrolls to (and where it is on the way).
    scroll: Scroll,
    /// Going out or in: what was shown (and where that was scrolled to), since.
    zoom: Option<(u8, f64, Instant)>,
    /// The day picked before, since.
    sel: Option<(Option<i64>, Instant)>,
}

impl CalAnim {
    /// A selection or zoom can overlap a scroll already in progress.
    fn remaining(&self, now: Instant) -> f32 {
        let left = |start, duration: f32| duration - now.saturating_duration_since(start).as_secs_f32();
        let scroll = if self.scroll.from != self.scroll.to {
            left(self.scroll.t0, SETTLED_S as f32)
        } else {
            0.0
        };
        let zoom = self.zoom.map_or(0.0, |(_, _, t)| left(t, ZOOM_S));
        let pick = self.sel.map_or(0.0, |(_, t)| left(t, PICK_S));
        scroll.max(zoom).max(pick).max(0.0)
    }
}

/// Month `i` (counted from year 0).
fn month_of(i: i64) -> (i32, u32) {
    (i.div_euclid(12) as i32, i.rem_euclid(12) as u32 + 1)
}

/// An event's time ("18:00") as the user's clock shows it: "6:00 PM" on a 12-hour one.
fn hm_text(t: &str) -> String {
    let hm = t.split_once(':').and_then(|(h, m)| Some((h.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?)));
    match hm {
        Some((h, m)) if h < 24 && m < 60 && !data::h24() => format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, data::am_pm(h >= 12)),
        _ => t.to_string(),
    }
}

/// A day of the week over its column: on glass one letter is enough.
fn day_letters(wd: u32, look: &Look) -> String {
    let name = data::day_name(wd, true);
    if look.glass { name.chars().take(1).collect::<String>().to_uppercase() } else { name }
}

impl App {
    /// The month a calendar shows and the day picked in it.
    fn cal_view(&self, id: u32) -> ((i32, u32), Option<i64>) {
        self.wid.cal.get(&id).copied().unwrap_or_else(|| {
            let n = data::now_in("");
            ((n.y, n.mo), None)
        })
    }

    fn holiday_region(&self) -> String {
        match self.settings.calendar.holidays.as_str() {
            "" => data::country(),
            s => s.to_string(),
        }
    }

    /// The holidays and events on day `z`, holidays first, events by time.
    pub(super) fn day_items(&self, z: i64) -> Vec<Item> {
        let (y, m, d) = cal::date(z);
        let pl = self.lang == deskboxes_i18n::Lang::Pl;
        let mut v: Vec<Item> = cal::holidays_slice(&self.holiday_region(), y, pl)
            .iter()
            .filter(|h| h.m == m && h.d == d)
            .map(|h| Item { time: String::new(), title: h.name.to_string(), holiday: true, off: h.day_off })
            .collect();
        let mut ev: Vec<Item> = self
            .settings
            .calendar
            .events
            .iter()
            .filter(|e| e.on(z))
            .map(|e| Item { time: e.time.clone(), title: e.title.clone(), holiday: false, off: false })
            .collect();
        ev.sort_by(|a, b| a.time.cmp(&b.time));
        for it in &mut ev {
            it.time = hm_text(&it.time);
        }
        v.extend(ev);
        v
    }

    /// What is coming up from day `from` (at most `n`, in the next 60 days).
    pub(super) fn upcoming(&self, from: i64, n: usize) -> Vec<(i64, Item)> {
        let mut out = vec![];
        for z in from..from + 60 {
            for it in self.day_items(z) {
                out.push((z, it));
                if out.len() >= n {
                    return out;
                }
            }
        }
        out
    }

    /// "Today", "Tomorrow" or the day ("Fri, 4 Dec").
    pub(super) fn when(&self, z: i64, today: i64) -> String {
        let l = self.lang;
        match z - today {
            0 => deskboxes_i18n::t(l, deskboxes_i18n::S::WToday).into(),
            1 => deskboxes_i18n::t(l, deskboxes_i18n::S::WTomorrow).into(),
            _ => {
                let (y, mo, d) = cal::date(z);
                data::date_text(&data::Now { y, mo, d, ..Default::default() }, "ddd, d MMM")
            }
        }
    }

    fn grid_geom(&self, w: &Widget, rc: Rect) -> (f32, f32, f32, f32) {
        let weeks = if on(w, "weeks", false) { 24.0 } else { 0.0 };
        let x0 = rc.x + SIDE + weeks;
        let cw = (rc.w - 2.0 * SIDE - weeks) / 7.0;
        let rh = (rc.h - HEAD - FOOT - 4.0) / 6.0;
        (x0, rc.y + HEAD, cw, rh)
    }

    pub(super) fn sunday_first(&self) -> bool {
        data::first_weekday() == 6
    }

    /// The first day of week `row`. (The days are one long strip of weeks, as the months and the years
    /// are of rows of four.)
    fn week_start(&self, row: i64) -> i64 {
        cal::grid_start(2000, 1, self.sunday_first()) + row * 7
    }

    fn week_of(&self, z: i64) -> i64 {
        (z - self.week_start(0)).div_euclid(7)
    }

    /// The row a month (year, decade) starts in.
    fn cal_first(&self, mode: u8, val: i64) -> i64 {
        if mode == 0 {
            let (y, m) = month_of(val);
            return self.week_of(cal::days(y, m, 1));
        }
        first_row(mode, val)
    }

    /// The month (year, decade) shown when `row` is the first one to see: that of the third week, of the
    /// second row of months or years. (Windows' own changes there too.)
    fn cal_scope(&self, mode: u8, row: i64) -> i64 {
        match mode {
            0 => {
                let (y, m, _) = cal::date(self.week_start(row + 2));
                y as i64 * 12 + m as i64 - 1
            }
            1 => strip_at(1, (row + 1) * 4).div_euclid(12),
            _ => strip_at(2, (row + 1) * 4).div_euclid(10),
        }
    }

    /// What it shows at `pos`, for `stands_out`.
    fn cal_shown_at(&self, mode: u8, pos: f64) -> (i64, i64, f32) {
        let row = pos.floor() as i64;
        (self.cal_scope(mode, row), self.cal_scope(mode, row + 1), (pos - pos.floor()) as f32)
    }

    pub(super) fn calendar_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        match size_of(w) {
            "l" => {}
            "m" => return self.week_cells(rc, data::now_in("").day()).into_iter().map(|(at, z)| (at, Part::Day(z))).collect(),
            _ => return vec![],
        }
        let off = self.cal_off_today(w.id);
        let mut v = vec![(Self::cal_button(rc, 1), Part::Prev), (Self::cal_button(rc, 0), Part::Next)];
        if off {
            v.push((self.cal_today_rect(rc), Part::Today));
        }
        let s = self.cal_shown(w.id);
        if s.mode < 2 {
            v.push((self.cal_title_rect(rc, off), Part::Title));
        }
        if s.mode > 0 {
            let first = s.row * 4;
            v.extend((0..ROWS * 4).map(|i| (Self::pick_cell(rc, (i / 4) as f32, i % 4), Part::Pick(strip_at(s.mode, first + i) as i32))));
            return v;
        }
        let (x0, top, cw, rh) = self.grid_geom(w, rc);
        let start = self.week_start(s.row);
        for i in 0..42 {
            let (col, row) = ((i % 7) as f32, (i / 7) as f32);
            v.push((Rect::new(x0 + col * cw, top + row * rh, cw, rh), Part::Day(start + i)));
        }
        v
    }

    fn cal_shown(&self, id: u32) -> Shown {
        let ((y, m), sel) = self.cal_view(id);
        let (mode, val) = match self.wid.cal_pick.get(&id) {
            Some((1, base)) => (1, *base as i64),
            Some((_, base)) => (2, base.div_euclid(10) as i64),
            None => (0, y as i64 * 12 + m as i64 - 1),
        };
        let row = self.wid.cal_row.get(&id).copied().unwrap_or_else(|| self.cal_first(mode, val));
        Shown { mode, val, row, sel, off: self.cal_off_today(id) }
    }

    /// The calendar shows something else than `was`: it goes there.
    fn calendar_moved(&mut self, id: u32, was: Shown) {
        let now = self.cal_shown(id);
        let moves = self.widget_by_id(id).is_some_and(|w| self.moves(w));
        if !moves {
            self.wid.cal_anim.remove(&id);
        } else if now != was {
            let t = Instant::now();
            let mut a = self.wid.cal_anim.remove(&id).filter(|a| a.mode == was.mode && a.scroll.to == was.row as f64).unwrap_or(CalAnim {
                mode: was.mode,
                scroll: Scroll::rest(was.row as f64),
                zoom: None,
                sel: None,
            });
            if now.mode != was.mode {
                a = CalAnim { mode: now.mode, scroll: Scroll::rest(now.row as f64), zoom: Some((was.mode, a.scroll.now(), t)), ..a };
            } else if now.row != was.row {
                // (No more than a quarter of a year, or two pages of months or years, is scrolled through.)
                let far = if now.mode == 0 { 13.0 } else { 8.0 };
                a.scroll = a.scroll.toward(now.row as f64, far, a.scroll.t0.elapsed().as_secs_f64());
            }
            if now.sel != was.sel {
                a.sel = Some((was.sel, t));
            }
            let duration = a.remaining(t).max(if now.off != was.off { PICK_S } else { 0.0 });
            self.wid.cal_anim.insert(id, a);
            self.anim_start(id, "cal", duration + 0.02);
            if now.off != was.off {
                self.anim_start(id, "cal_today", PICK_S);
            }
        }
        // Navigating changes only the view. No need to poll every widget on each wheel step.
        self.widget_redraw();
    }

    pub(super) fn calendar_click(&mut self, w: &Widget, part: Part) {
        let was = self.cal_shown(w.id);
        let (ym, sel) = self.cal_view(w.id);
        let row = self.wid.cal_row.remove(&w.id);
        match (part, self.wid.cal_pick.get(&w.id).copied()) {
            // The months of a year, or a dozen years: the arrows step a year, or ten.
            (Part::Prev | Part::Next, Some((mode, base))) => {
                let by = if part == Part::Next { 1 } else { -1 };
                let step = if mode == 1 { 1 } else { 10 };
                self.wid.cal_pick.insert(w.id, (mode, (base + by * step).clamp(1610, 9980)));
            }
            (Part::Prev | Part::Next, None) => {
                let (y, m) = cal::add_months(ym.0, ym.1, if part == Part::Next { 1 } else { -1 });
                self.wid.cal.insert(w.id, ((y.clamp(1610, 9980), m), sel));
            }
            // The title: the year's months; again, the years around it.
            (Part::Title, None) => {
                self.wid.cal_pick.insert(w.id, (1, ym.0));
            }
            (Part::Title, Some((1, base))) => {
                self.wid.cal_pick.insert(w.id, (2, base - base.rem_euclid(10)));
            }
            (Part::Pick(v), Some((1, _))) => {
                self.wid.cal_pick.remove(&w.id);
                self.wid.cal.insert(w.id, (month_of(v as i64), None));
            }
            (Part::Pick(v), Some(_)) => {
                self.wid.cal_pick.insert(w.id, (1, v));
            }
            (Part::Today, _) => return self.calendar_today(w.id),
            (Part::Day(z), None) => {
                // (A day of the month before or after: that month.)
                let (y, m, _) = cal::date(z);
                if let Some(row) = row.filter(|_| (y, m) == ym) {
                    self.wid.cal_row.insert(w.id, row);
                }
                self.wid.cal.insert(w.id, ((y, m), if sel == Some(z) { None } else { Some(z) }));
            }
            _ => return,
        }
        self.calendar_moved(w.id, was);
    }

    /// Back to today's month.
    pub(super) fn calendar_today(&mut self, id: u32) {
        let was = self.cal_shown(id);
        self.wid.cal.remove(&id);
        self.wid.cal_pick.remove(&id);
        self.wid.cal_row.remove(&id);
        self.calendar_moved(id, was);
    }

    /// The calendar's title: the month and year, the year (its months), or the years shown.
    fn cal_title_of(mode: u8, val: i64) -> String {
        match mode {
            0 => {
                let (y, m) = month_of(val);
                format!("{} {}", data::month_name(m), y)
            }
            1 => val.to_string(),
            _ => format!("{} – {}", val * 10, val * 10 + 9),
        }
    }

    /// Showing something other than this month (the "today" button brings it back), or not today.
    fn cal_off_today(&self, id: u32) -> bool {
        let n = data::now_in("");
        let ((y, m), _) = self.cal_view(id);
        self.wid.cal_pick.contains_key(&id) || (y, m) != (n.y, n.mo) || self.wid.cal_row.get(&id).is_some_and(|row| !(*row..row + 6).contains(&self.week_of(n.day())))
    }

    /// Its button `i` from the right: next, previous.
    fn cal_button(rc: Rect, i: usize) -> Rect {
        Rect::new(rc.w - 40.0 - 40.0 * i as f32, (HEADER - win::BUTTON) / 2.0, win::BUTTON, win::BUTTON)
    }

    /// The button back to today, before them: a word, as no icon this small says that.
    fn cal_today_rect(&self, rc: Rect) -> Rect {
        let (next, w) = (Self::cal_button(rc, 1), self.win_button_w(self.today_word()));
        Rect::new(next.x - 4.0 - w, next.y, w, next.h)
    }

    fn today_word(&self) -> &'static str {
        deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WToday)
    }

    /// Behind the title: up to the buttons, as in Windows' own. (`off`: the one back to today is there.)
    fn cal_title_rect(&self, rc: Rect, off: bool) -> Rect {
        let to = if off { self.cal_today_rect(rc) } else { Self::cal_button(rc, 1) };
        Rect::new(EDGE / 2.0, (HEADER - win::BUTTON) / 2.0, to.x - 4.0 - EDGE / 2.0, win::BUTTON)
    }

    /// The cell of a month or year: `row` below the first one to see, the `col`th of four.
    fn pick_cell(rc: Rect, row: f32, col: i64) -> Rect {
        let body = Self::cal_body_rect(rc);
        let (cw, rh) = ((body.w - 2.0 * SIDE) / 4.0, body.h / ROWS as f32);
        Rect::new(body.x + SIDE + col as f32 * cw, body.y + row * rh, cw, rh)
    }

    /// The months of a year, or the years of a decade, and those after (and before) them, to jump to,
    /// from row `pos` on, those of the year (or decade) shown in full color.
    #[allow(clippy::too_many_arguments)]
    fn cal_pick_view(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look, mode: u8, pos: f64) -> r::R<()> {
        let shown = self.cal_shown_at(mode, pos);
        let n = data::now_in("");
        let now = if mode == 1 { n.y as i64 * 12 + n.mo as i64 - 1 } else { n.y as i64 };
        let (start, down) = (pos.floor() as i64, (pos - pos.floor()) as f32);
        let moving = down > 0.0005;
        let rows = || {
            for row in 0..ROWS + i64::from(moving) {
                for col in 0..4 {
                    let at = strip_at(mode, (start + row) * 4 + col);
                    let (text, of) = if mode == 1 { (data::month_name(month_of(at).1).chars().take(3).collect(), at.div_euclid(12)) } else { (at.to_string(), at.div_euclid(10)) };
                    let cell = Self::pick_cell(rc, row as f32 - down, col);
                    let (cx, cy) = (cell.x + cell.w / 2.0, cell.y + cell.h / 2.0);
                    let rad = cell.h.min(cell.w) / 2.0 - 3.0;
                    let mut tc = mix(win::faint(look.light), look.fg, stands_out(shown, of));
                    let hot = self.widget_hot(w.id, Part::Pick(at as i32));
                    if at == now {
                        dc.fill(r::Shape::Circle(cx, cy, rad), alpha(look.accent, 1.0 - 0.1 * hot))?;
                        tc = look.on_accent;
                    } else if hot > 0.0 {
                        dc.fill(r::Shape::Circle(cx, cy, rad), alpha(win::subtle(look.light), hot))?;
                    }
                    self.win_text(dc, &text, Type::Body, cx, cy, 0.5, cell.w, tc)?;
                }
            }
            Ok(())
        };
        if moving { super::gfx::cut_off(dc, Self::cal_body_rect(rc), rows) } else { rows() }
    }

    /// The wheel: `by` weeks (rows of months, of years) on.
    pub(super) fn calendar_scroll(&mut self, id: u32, by: i32) {
        let was = self.cal_shown(id);
        let row = was.row + by as i64;
        let val = self.cal_scope(was.mode, row);
        let year = match was.mode { 0 => val.div_euclid(12), 1 => val, _ => val * 10 };
        if !(1610..=9980).contains(&year) {
            return;
        }
        if was.mode == 0 {
            self.wid.cal.insert(id, (month_of(val), was.sel));
        } else {
            self.wid.cal_pick.insert(id, (was.mode, year as i32));
        }
        if row == self.cal_first(was.mode, val) {
            self.wid.cal_row.remove(&id);
        } else {
            self.wid.cal_row.insert(id, row);
        }
        self.calendar_moved(id, was);
    }

    pub(super) fn paint_calendar(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let n = data::now_in("");
        let today = n.day();
        match size_of(w) {
            "s" => self.cal_tile(dc, rc, look, &n),
            "m" => self.cal_week(dc, w, rc, look, &n),
            // (Today is red there, unless a color was chosen for it.)
            _ if look.glass && !look.mono && w.opt("accent").is_empty() => self.cal_month(dc, w, rc, &Look { accent: super::glass::color(super::glass::RED, look.light), on_accent: r::rgba(255, 255, 255, 1.0), ..look.clone() }, today),
            _ => self.cal_month(dc, w, rc, look, today),
        }
    }

    /// The small one, from the left as every widget: the weekday, the day large, and today's first event on a card (or the month).
    fn cal_tile(&self, dc: &Dc, rc: Rect, look: &Look, n: &data::Now) -> r::R<()> {
        let (x, w) = (rc.x + EDGE, rc.w - 2.0 * EDGE);
        self.win_text(dc, &data::date_text(n, "dddd"), Type::Strong, x, rc.y + HEADER / 2.0, 0.0, w, look.fg)?;
        let card = Rect::new(rc.x + win::TILE, rc.bottom() - win::TILE - CARD, rc.w - 2.0 * win::TILE, CARD);
        let first = self.day_items(n.day()).into_iter().next();
        let under = if first.is_some() { card.y } else { rc.bottom() - 34.0 };
        self.win_text(dc, &n.d.to_string(), if look.glass { Type::Large } else { Type::Display }, x - 3.0, (rc.y + 32.0 + under) / 2.0, 0.0, w, look.fg)?;
        match first {
            Some(it) => self.cal_card(dc, card, &it, &it.time, look),
            None => self.win_text(dc, &format!("{} {}", data::month_name(n.mo), n.y), Type::Caption, x, rc.bottom() - 22.0, 0.0, w, look.fg2).map(|_| ()),
        }
    }

    /// Something on a day, as in the agenda Windows shows under its clock: a card with the accent's
    /// line, its name, and under that when it is.
    fn cal_card(&self, dc: &Dc, at: Rect, it: &Item, when: &str, look: &Look) -> r::R<()> {
        self.win_card(dc, at, 0.0, look)?;
        r::fill_round(dc, r::rect(at.x + 8.0, at.y + 8.0, 3.0, at.h - 16.0), 1.5, if it.holiday { look.red } else { look.accent })?;
        let (x, w, mid) = (at.x + 20.0, at.w - 28.0, at.y + at.h / 2.0);
        if when.is_empty() {
            return self.win_text(dc, &it.title, Type::Strong, x, mid, 0.0, w, look.fg).map(|_| ());
        }
        self.win_text(dc, &it.title, Type::Strong, x, mid - 8.0, 0.0, w, look.fg)?;
        self.win_text(dc, when, Type::Caption, x, mid + 9.0, 0.0, w, look.fg2).map(|_| ())
    }

    /// The days of the medium one: the week today is in.
    fn week_cells(&self, rc: Rect, today: i64) -> Vec<(Rect, i64)> {
        let (y, m, d) = cal::date(today);
        let from = today - i64::from((cal::weekday(y, m, d) + u32::from(self.sunday_first())) % 7);
        // (The first and the last disc end where everything else does.)
        let cw = (rc.w - 2.0 * EDGE - 2.0 * DAY) / 6.0;
        (0..7).map(|i| (Rect::new(rc.x + EDGE + DAY + (i as f32 - 0.5) * cw, rc.y + HEADER - 4.0, cw, 54.0), from + i)).collect()
    }

    /// The day picked in the medium one's week.
    pub(super) fn cal_picked(&self, id: u32) -> Option<i64> {
        self.cal_view(id).1
    }

    fn week_pick(&self, w: &Widget, today: i64) -> Option<i64> {
        self.cal_view(w.id).1.filter(|z| self.week_cells(Rect::new(0.0, 0.0, 344.0, 164.0), today).iter().any(|c| c.1 == *z))
    }

    /// The medium one: the date, the week with today marked, and what is coming up next, or what is on
    /// the day picked in it.
    fn cal_week(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look, n: &data::Now) -> r::R<()> {
        let today = n.day();
        // (No icon before it, as over the calendar under Windows' clock: it is the date itself.)
        self.win_text(dc, &data::long_date(n), Type::Strong, rc.x + EDGE, rc.y + HEADER / 2.0, 0.0, rc.w - 2.0 * EDGE, look.fg)?;
        let sel = self.week_pick(w, today);
        let (was, pick) = match self.wid.cal_anim.get(&w.id).and_then(|a| a.sel).filter(|_| self.moves(w)) {
            Some((old, t0)) => (old, (t0.gone() / PICK_S).min(1.0)),
            None => (sel, 1.0),
        };
        let red_days = on(w, "red", false);
        for (at, z) in self.week_cells(rc, today) {
            let (y, m, d) = cal::date(z);
            let (cx, cy, wd) = (at.x + at.w / 2.0, at.y + 36.0, cal::weekday(y, m, d));
            let items = self.day_items(z);
            let red = red_days && (wd == 6 || items.iter().any(|it| it.off));
            self.win_text(dc, &day_letters(wd, look), Type::Label, cx, at.y + 9.0, 0.5, at.w, if red_days && wd == 6 { look.red } else if look.glass { look.fg2 } else { look.fg })?;
            let disc = |rad: f32, c| r::fill_round(dc, r::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, c);
            if z == today {
                disc(DAY, alpha(look.accent, 1.0 - 0.1 * self.widget_hot(w.id, Part::Day(z))))?;
            } else {
                disc(DAY, alpha(win::subtle(look.light), self.widget_hot(w.id, Part::Day(z))))?;
            }
            let mut ink = if z == today { look.on_accent } else if red { look.red } else { look.fg };
            if sel == Some(z) {
                ink = self.cal_ring(dc, cx, cy, DAY, z == today, look)?;
            }
            self.win_text(dc, &d.to_string(), if look.glass { Type::Strong } else { Type::Body }, cx, cy, 0.5, at.w, ink)?;
            // (What is on it: a dot, as in the month. Today's is on a card already.)
            if let Some(it) = items.iter().find(|it| !it.holiday).or(items.first()).filter(|_| z != today) {
                r::fill_round(dc, r::rect(cx - 2.0, cy + DAY - 5.0, 4.0, 4.0), 2.0, if it.holiday { look.red } else { look.accent })?;
            }
        }
        let at = Rect::new(rc.x + win::TILE, rc.bottom() - win::TILE - CARD, rc.w - 2.0 * win::TILE, CARD);
        if pick >= 1.0 || was == sel {
            return self.cal_cards(dc, at, look, sel, today);
        }
        // (The ones before are gone at once, and the picked day's come in: so do the pages of Windows'
        // own panels.)
        self.coming_in(dc, at, crate::app::ease_out(pick), 0.0, 6.0, || self.cal_cards(dc, at, look, sel, today))
    }

    /// Two cards beside each other, or one as wide: what is next, or what is on day `sel`.
    fn cal_cards(&self, dc: &Dc, at: Rect, look: &Look, sel: Option<i64>, today: i64) -> r::R<()> {
        use deskboxes_i18n::{t, S};
        let mut items = match sel {
            Some(z) => self.day_items(z).into_iter().map(|it| (z, it)).collect(),
            None => self.upcoming(today, 2),
        };
        let more = items.len().saturating_sub(2);
        items.truncate(2);
        if items.is_empty() {
            self.win_card(dc, at, 0.0, look)?;
            let said = if sel.is_some() { S::WNoEvents } else { S::WNoUpcomingEvents };
            return self.win_text(dc, t(self.lang, said), Type::Body, at.x + at.w / 2.0, at.y + at.h / 2.0, 0.5, at.w - 16.0, look.fg2).map(|_| ());
        }
        let wide = if items.len() == 1 { at.w } else { (at.w - 4.0) / 2.0 };
        for (i, (z, it)) in items.iter().enumerate() {
            // (A picked day is marked above: only the time.)
            let day = if sel.is_some() { String::new() } else { self.when(*z, today) };
            let more = if i == 1 && more > 0 { format!("+{more}") } else { String::new() };
            let when = [(day, ""), (it.time.clone(), " · "), (more, "  ")].into_iter().filter(|p| !p.0.is_empty()).fold(String::new(), |all, (s, gap)| if all.is_empty() { s } else { all + gap + &s });
            self.cal_card(dc, Rect::new(at.x + i as f32 * (wide + 4.0), at.y, wide, at.h), it, &when, look)?;
        }
        Ok(())
    }

    /// The large one: the title and its arrows, the days (or months, or years), and what is on
    /// the picked day. Its days are one long strip of weeks: the wheel goes along it week by week, the
    /// arrows a month at a time.
    fn cal_month(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look, today: i64) -> r::R<()> {
        let s = self.cal_shown(w.id);
        let moves = self.moves(w);
        let anim = self.wid.cal_anim.get(&w.id).filter(|a| moves && a.mode == s.mode && a.scroll.to == s.row as f64);
        let pos = anim.map(|a| a.scroll.now()).unwrap_or(s.row as f64);
        let zoom = anim.and_then(|a| a.zoom).map(|(m, p, t0)| (m, p, t0.gone())).filter(|z| z.2 < ZOOM_S);
        let pos = if (pos - s.row as f64).abs() < 0.012 { s.row as f64 } else { pos };
        // The title (opens the year's months), and the arrows to the months before and after.
        // (Farther out than the years there is nothing: that title is not a button.)
        if s.mode < 2 {
            self.win_row(dc, self.cal_title_rect(rc, s.off), self.widget_hot(w.id, Part::Title), false, look)?;
        }
        // (The new one at once as it scrolls, as in Windows.)
        let title = Self::cal_title_of(s.mode, self.cal_scope(s.mode, pos.round() as i64));
        let ink = if s.mode == 2 { win::faint(look.light) } else { look.fg };
        let come = zoom.map_or(1.0, |z| (z.2 / TITLE_S).min(1.0));
        self.win_text(dc, &title, Type::Strong, rc.x + PAD, rc.y + HEADER / 2.0, 0.0, self.cal_today_rect(rc).x - 4.0 - PAD, alpha(ink, come))?;
        for (i, part, icon) in [(1, Part::Prev, &icons::CARET_UP), (0, Part::Next, &icons::CARET_DOWN)] {
            let (at, hot) = (Self::cal_button(rc, i), self.widget_hot(w.id, part));
            self.win_row(dc, at, hot, false, look)?;
            let ink = mix(win::strong(look.light), look.fg2, hot);
            self.icon(dc, icon, at.x + at.w / 2.0, at.y + at.h / 2.0, alpha(ink, ink.a * self.sign_alpha(w.id, Pressed::Part(part))))?;
        }
        // Back to today: comes and goes.
        let te = if moves { ease_out(self.anim_t(w.id, "cal_today")) } else { 1.0 };
        let te = if s.off { te } else { 1.0 - te };
        if te > 0.0 {
            let at = self.cal_today_rect(rc);
            let hot = if s.off { self.widget_hot(w.id, Part::Today) } else { 0.0 };
            self.coming_in(dc, at, te, 0.0, 0.0, || {
                self.win_row(dc, at, hot, false, look)?;
                let ink = mix(look.fg2, look.fg, hot);
                self.win_text(dc, self.today_word(), Type::Body, at.x + at.w / 2.0, at.y + at.h / 2.0, 0.5, at.w, alpha(ink, ink.a * self.sign_alpha(w.id, Pressed::Part(Part::Today)))).map(|_| ())
            })?;
        }
        match zoom {
            None => self.cal_body(dc, w, rc, look, today, s.mode, pos)?,
            Some((m, p, t)) => {
                // (Out: the finer one goes smaller, the coarser one comes from larger. In: the other way.)
                let (to, from) = if s.mode > m { (SMALLER, LARGER) } else { (LARGER, SMALLER) };
                let leaving = t < LEAVE_S;
                let e = crate::app::ease_out(if leaving { t / LEAVE_S } else { (t - LEAVE_S) / (ZOOM_S - LEAVE_S) });
                let (a, k) = if leaving { (1.0 - e, 1.0 + (to - 1.0) * e) } else { (e, from + (1.0 - from) * e) };
                if a > 0.003 {
                    let body = Self::cal_body_rect(rc);
                    r::push_layer(dc, super::gfx::rf(body), a)?;
                    let res = super::gfx::scaled(dc, body.x + body.w / 2.0, body.y + body.h / 2.0, k, k, || {
                        if leaving {
                            self.cal_body(dc, w, rc, look, today, m, p)
                        } else {
                            self.cal_body(dc, w, rc, look, today, s.mode, pos)
                        }
                    });
                    r::pop_layer(dc);
                    res?;
                }
            }
        }
        self.cal_foot(dc, rc, look, s.sel, today, anim.and_then(|a| a.sel))
    }

    /// Between the title and the foot.
    fn cal_body_rect(rc: Rect) -> Rect {
        Rect::new(rc.x, rc.y + HEADER, rc.w, rc.h - HEADER - FOOT)
    }

    /// What is under the title, from row `pos` on: the days, the months or the years.
    #[allow(clippy::too_many_arguments)]
    fn cal_body(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look, today: i64, mode: u8, pos: f64) -> r::R<()> {
        if mode == 0 {
            return self.cal_days(dc, w, rc, look, today, pos);
        }
        self.cal_pick_view(dc, w, rc, look, mode, pos)
    }

    /// The days, from week `pos` on, those of the month shown in full color.
    #[allow(clippy::too_many_arguments)]
    fn cal_days(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look, today: i64, pos: f64) -> r::R<()> {
        let shown = self.cal_shown_at(0, pos);
        let sunday_first = self.sunday_first();
        let (x0, top, cw, rh) = self.grid_geom(w, rc);
        let red_days = on(w, "red", false);
        for i in 0..7u32 {
            let wd = if sunday_first { (i + 6) % 7 } else { i };
            let c = if red_days && wd == 6 { look.red } else if look.glass { look.fg2 } else { look.fg };
            self.win_text(dc, &day_letters(wd, look), Type::Label, x0 + (i as f32 + 0.5) * cw, rc.y + 60.0, 0.5, cw, c)?;
        }
        let (start, down) = (self.week_start(pos.floor() as i64), (pos - pos.floor()) as f32);
        let sel = self.cal_view(w.id).1;
        let weeks = on(w, "weeks", false);
        let rad = (cw.min(rh) / 2.0 - 1.0).max(8.0);
        let moving = down > 0.0005;
        let rows = || {
            for row in 0..if moving { 7 } else { 6 } {
                let cy = top + (row as f32 - down + 0.5) * rh;
                if weeks {
                    // (The ISO week of the row's Thursday.)
                    let thu = start + row * 7 + if sunday_first { 4 } else { 3 };
                    self.win_text(dc, &cal::iso_week(thu).to_string(), Type::Caption, x0 - 10.0, cy, 0.5, 24.0, look.fg3)?;
                }
                for col in 0..7 {
                    let z = start + row * 7 + col;
                    let (dy, dm, dd) = cal::date(z);
                    let cx = x0 + (col as f32 + 0.5) * cw;
                    let month = dy as i64 * 12 + dm as i64 - 1;
                    let ours = stands_out(shown, month);
                    let items = self.day_items(z);
                    let off = cal::weekday(dy, dm, dd) == 6 || items.iter().any(|it| it.off);
                    let is_today = z == today;
                    let full = if red_days && off { look.red } else { look.fg };
                    let mut tc = mix(win::faint(look.light), full, ours);
                    let disc = |rad: f32, c| r::fill_round(dc, r::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, c);
                    let hot = self.widget_hot(w.id, Part::Day(z));
                    if is_today {
                        disc(rad, alpha(look.accent, 1.0 - 0.1 * hot))?;
                        tc = look.on_accent;
                    } else if hot > 0.0 {
                        disc(rad, alpha(win::subtle(look.light), hot))?;
                    }
                    if sel == Some(z) {
                        tc = self.cal_ring(dc, cx, cy, rad, is_today, look)?;
                    }
                    self.win_text(dc, &dd.to_string(), if look.glass { Type::Strong } else { Type::Body }, cx, cy, 0.5, cw, tc)?;
                    // A dot for events (accent) and holidays (red).
                    let ev = items.iter().any(|it| !it.holiday);
                    let hol = items.iter().any(|it| it.holiday);
                    let dots: Vec<_> = [(ev, look.accent), (hol, look.red)].into_iter().filter(|d| d.0).map(|d| d.1).collect();
                    let mut dx = cx - (dots.len() as f32 - 1.0) * 3.5;
                    for c in dots {
                        let c = if is_today { look.on_accent } else { alpha(c, 0.5 + 0.5 * ours) };
                        r::fill_round(dc, r::rect(dx - 2.0, cy + rad - 6.5, 4.0, 4.0), 2.0, c)?;
                        dx += 7.0;
                    }
                }
            }
            Ok(())
        };
        if moving {
            // (The fade is past the first and last rows as they rest.)
            let grid = Rect::new(rc.x, top - 4.0, rc.w, 6.0 * rh + 8.0);
            super::gfx::cut_off(dc, grid, rows)
        } else {
            rows()
        }
    }

    /// Around the day picked, as in WinUI's calendar: a line in the accent color (inside today's circle in
    /// the color on that). The color of its number.
    fn cal_ring(&self, dc: &Dc, cx: f32, cy: f32, rad: f32, today: bool, look: &Look) -> r::R<Color> {
        let c = if today { look.on_accent } else { look.accent };
        dc.stroke(r::Shape::Circle(cx, cy, rad - if today { 2.5 } else { 0.5 }), c, 1.0, None)?;
        Ok(c)
    }

    /// The picked day (or today) at the bottom: what is on it. `was`: the day picked before that,
    /// since when: its line is gone, and the new one's comes in.
    fn cal_foot(&self, dc: &Dc, rc: Rect, look: &Look, sel: Option<i64>, today: i64, was: Option<(Option<i64>, Instant)>) -> r::R<()> {
        let fy = rc.bottom() - FOOT;
        let z = sel.unwrap_or(today);
        let was = was.map(|(old, t0)| (old.unwrap_or(today), t0.gone() / PICK_S)).filter(|(old, t)| *t < 1.0 && *old != z);
        let Some((_, t)) = was else { return self.cal_foot_line(dc, rc, look, z, today) };
        let at = Rect::new(rc.x, fy + 1.0, rc.w, FOOT - 1.0);
        self.coming_in(dc, at, crate::app::ease_out(t), 0.0, 6.0, || self.cal_foot_line(dc, rc, look, z, today))
    }

    fn cal_foot_line(&self, dc: &Dc, rc: Rect, look: &Look, z: i64, today: i64) -> r::R<()> {
        let fy = rc.bottom() - FOOT;
        let day = self.when(z, today);
        let (x, cy) = (rc.x + PAD, fy + 16.0);
        let dw = self.win_text(dc, &day, Type::Caption, x, cy + 0.7, 0.0, 120.0, look.fg2)?;
        let items = self.day_items(z);
        let (t, c) = match items.first() {
            None => (deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WNoEvents).to_string(), look.fg2),
            Some(it) => {
                let mut t = if it.time.is_empty() { it.title.clone() } else { format!("{} {}", it.time, it.title) };
                if items.len() > 1 {
                    t = format!("{t}  +{}", items.len() - 1);
                }
                (t, if it.holiday { look.red } else { look.fg })
            }
        };
        self.win_text(dc, &t, Type::Body, x + dw + 12.0, cy, 0.0, rc.right() - PAD - (x + dw + 12.0), c)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAR: f64 = 13.0;

    #[test]
    fn calendar_frames_last_until_the_last_transition_finishes() {
        let scroll = Scroll::rest(1.0);
        let t = scroll.t0;
        let mut a = CalAnim { mode: 0, scroll, zoom: None, sel: Some((None, t)) };
        assert_eq!(a.remaining(t), PICK_S);
        a.zoom = Some((1, 0.0, t));
        assert_eq!(a.remaining(t), ZOOM_S);
        a.zoom = None;
        a.scroll.to = 2.0;
        assert_eq!(a.remaining(t), SETTLED_S as f32);
        let later = t + std::time::Duration::from_millis(500);
        a.sel = Some((None, later));
        assert_eq!(a.remaining(later), PICK_S);
        assert_eq!(a.remaining(t + std::time::Duration::from_secs(1)), 0.0);
    }

    #[test]
    fn a_gray_day_stays_gray_while_the_calendar_scrolls() {
        for k in 0..=10 {
            let part = k as f32 / 10.0;
            // (Within October: its days in full color and November's gray, all the way.)
            assert_eq!((stands_out((10, 10, part), 10), stands_out((10, 10, part), 11)), (1.0, 0.0));
            // (On to November: the one goes as the other comes, and September is gray throughout.)
            assert!((stands_out((10, 11, part), 10) + stands_out((10, 11, part), 11) - 1.0).abs() < 1e-6);
            assert_eq!(stands_out((10, 11, part), 9), 0.0);
        }
    }

    #[test]
    fn a_scroll_goes_from_one_to_the_other_and_rests() {
        let s = Scroll { from: 10.0, to: 11.0, t0: Instant::now() };
        assert_eq!(s.at(0.0), 10.0);
        let mut last = 10.0;
        for i in 1..30 {
            let x = s.at(i as f64 * 0.01);
            assert!(x >= last && x <= 11.0, "never back, never past: {x}");
            last = x;
        }
        assert_eq!(s.at(SETTLED_S), 11.0);
    }

    #[test]
    fn a_scroll_sent_elsewhere_goes_on_from_where_it_is() {
        let s = Scroll { from: 0.0, to: 1.0, t0: Instant::now() };
        let n = s.toward(2.0, FAR, 0.1);
        assert!((s.at(0.1) - n.at(0.0)).abs() < 1e-9);
        assert_eq!(n.at(SETTLED_S), 2.0);
    }

    #[test]
    fn a_far_jump_starts_close_by() {
        let s = Scroll::rest(0.0).toward(400.0, FAR, 0.0);
        assert_eq!(s.at(0.0), 400.0 - FAR);
        let s = Scroll::rest(400.0).toward(0.0, FAR, 0.0);
        assert_eq!(s.at(0.0), FAR);
    }

    #[test]
    fn a_year_or_decade_shows_all_of_itself() {
        for y in 1990..2060 {
            assert_eq!(strip_at(1, first_row(1, y) * 4), y * 12);
        }
        for d in 190..210 {
            let first = strip_at(2, first_row(2, d) * 4);
            assert!((d * 10 - 3..=d * 10).contains(&first) && first + ROWS * 4 > d * 10 + 9, "{d}: {first}");
        }
        assert_eq!(strip_at(2, first_row(2, 202) * 4), 2018);
    }

    #[test]
    fn months_are_counted_from_year_0() {
        assert_eq!(month_of(2026 * 12 + 10), (2026, 11));
        assert_eq!(month_of(2027 * 12), (2027, 1));
        assert_eq!(month_of(2026 * 12 + 11), (2026, 12));
        // The next month's first week is four or five rows on: the strip has no gaps.
        for sunday in [false, true] {
            for i in 2020 * 12..2030 * 12 {
                let at = |i: i64| {
                    let (y, m) = month_of(i);
                    cal::grid_start(y, m, sunday)
                };
                let d = at(i + 1) - at(i);
                assert!(d == 28 || d == 35, "{i}: {d}");
            }
        }
    }
}
