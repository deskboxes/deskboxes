//! The calendar: today as a tile (small), with what is coming up (medium), or a month (large):
//! today in the accent color, Sundays and days off in red, a dot under days with events, the
//! picked day's events at the bottom. Events are kept in the settings (Settings › Widgets);
//! public holidays come from `cal::holidays` (the Windows region's, or one chosen).

use super::gfx::{alpha, Face};
use super::{data, on, size_of, tr, Look, Part};
use crate::app::{ease_out, App};
use deskboxes_core::cal;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, Dc};

/// Something on a day.
pub struct Item {
    pub time: String,
    pub title: String,
    pub holiday: bool,
    pub off: bool,
}

const HEAD: f32 = 76.0;
const FOOT: f32 = 40.0;
const PAD: f32 = 14.0;
/// How long another month takes to slide in.
const MONTH_S: f32 = 0.34;

/// An event's time ("18:00") as the user's clock shows it: "6:00 PM" on a 12-hour one.
fn hm_text(t: &str) -> String {
    let hm = t.split_once(':').and_then(|(h, m)| Some((h.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?)));
    match hm {
        Some((h, m)) if h < 24 && m < 60 && !data::h24() => format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, data::am_pm(h >= 12)),
        _ => t.to_string(),
    }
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
        let mut v: Vec<Item> = cal::holidays(&self.holiday_region(), y, pl)
            .into_iter()
            .filter(|h| h.m == m && h.d == d)
            .map(|h| Item { time: String::new(), title: h.name.to_string(), holiday: true, off: h.day_off })
            .collect();
        let mut ev: Vec<Item> = self
            .settings
            .calendar
            .events
            .iter()
            .filter(|e| match cal::parse_date(&e.date) {
                Some((ey, em, ed)) => (em, ed) == (m, d) && (ey == y || (e.yearly && y > ey)),
                None => false,
            })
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
    fn upcoming(&self, from: i64, n: usize) -> Vec<(i64, Item)> {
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
    fn when(&self, z: i64, today: i64) -> String {
        let l = self.lang;
        match z - today {
            0 => tr(l, "Today", "Dzisiaj").into(),
            1 => tr(l, "Tomorrow", "Jutro").into(),
            _ => {
                let (y, mo, d) = cal::date(z);
                data::date_text(&data::Now { y, mo, d, ..Default::default() }, "ddd, d MMM")
            }
        }
    }

    fn grid_geom(&self, w: &Widget, rc: Rect) -> (f32, f32, f32, f32) {
        let weeks = if on(w, "weeks", false) { 24.0 } else { 0.0 };
        let x0 = rc.x + PAD + weeks;
        let cw = (rc.w - 2.0 * PAD - weeks) / 7.0;
        let rh = (rc.h - HEAD - FOOT - 4.0) / 6.0;
        (x0, rc.y + HEAD, cw, rh)
    }

    fn sunday_first(&self) -> bool {
        data::first_weekday() == 6
    }

    pub(super) fn calendar_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if size_of(w) != "l" {
            return vec![];
        }
        let ((y, m), _) = self.cal_view(w.id);
        let mut v = vec![
            (Rect::new(rc.right() - 104.0, 12.0, 32.0, 32.0), Part::Prev),
            (Rect::new(rc.right() - 72.0, 12.0, 32.0, 32.0), Part::Next),
            (Rect::new(PAD, 12.0, rc.w - 120.0 - PAD, 32.0), Part::Today),
        ];
        let (x0, top, cw, rh) = self.grid_geom(w, rc);
        let start = cal::grid_start(y, m, self.sunday_first());
        for i in 0..42 {
            let (col, row) = ((i % 7) as f32, (i / 7) as f32);
            v.push((Rect::new(x0 + col * cw, top + row * rh, cw, rh), Part::Day(start + i)));
        }
        v
    }

    pub(super) fn calendar_click(&mut self, w: &Widget, part: Part) {
        let (ym, sel) = self.cal_view(w.id);
        match part {
            Part::Prev => self.calendar_month(w.id, -1),
            Part::Next => self.calendar_month(w.id, 1),
            Part::Today => {
                self.wid.cal.remove(&w.id);
                self.widget_changed(w.id);
            }
            Part::Day(z) => {
                let (y, m, _) = cal::date(z);
                // (A day of the month before or after: that month.)
                let to = if (y, m) != ym { (y, m) } else { ym };
                self.wid.cal.insert(w.id, (to, if sel == Some(z) { None } else { Some(z) }));
                self.widget_changed(w.id);
            }
            _ => {}
        }
    }

    pub(super) fn calendar_month(&mut self, id: u32, by: i32) {
        let ((y, m), _) = self.cal_view(id);
        let (y, m) = cal::add_months(y, m, by);
        self.wid.cal.insert(id, ((y, m), None));
        self.anim_start(id, if by > 0 { "month_next" } else { "month_prev" }, MONTH_S);
        self.widget_changed(id);
    }

    pub(super) fn paint_calendar(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let n = data::now_in("");
        let today = n.day();
        match size_of(w) {
            "s" => self.cal_tile(dc, rc, look, &n, true),
            "m" => {
                self.cal_tile(dc, Rect::new(rc.x, rc.y, 150.0, rc.h), look, &n, false)?;
                r::fill_rect(dc, r::rect(rc.x + 150.0, rc.y + 18.0, 1.0, rc.h - 36.0), look.line)?;
                self.cal_agenda(dc, Rect::new(rc.x + 166.0, rc.y, rc.w - 166.0 - 16.0, rc.h), look, today)
            }
            _ => self.cal_month(dc, w, rc, look, today),
        }
    }

    /// Today: the weekday in the accent color, the day large, the month (or today's first event).
    fn cal_tile(&self, dc: &Dc, rc: Rect, look: &Look, n: &data::Now, events: bool) -> r::R<()> {
        let x = rc.x + 18.0;
        let mw = rc.w - 32.0;
        self.text(dc, &data::day_name(n.weekday(), false), Face::Text, 15.0, 600, x, rc.y + 38.0, 0.0, mw, look.accent)?;
        self.text(dc, &n.d.to_string(), Face::Display, 66.0, 400, x - 3.0, rc.y + 106.0, 0.0, mw + 6.0, look.fg)?;
        let first = if events { self.day_items(n.day()).into_iter().next() } else { None };
        match first {
            Some(it) => {
                let c = if it.holiday { look.red } else { look.accent };
                r::fill_round(dc, r::rect(x, rc.y + 128.0, 6.0, 6.0), 3.0, c)?;
                let t = if it.time.is_empty() { it.title } else { format!("{} {}", it.time, it.title) };
                self.text(dc, &t, Face::Text, 12.5, 500, x + 11.0, rc.y + 135.0, 0.0, mw - 11.0, look.fg2)?;
            }
            None => {
                let t = format!("{} {}", data::month_name(n.mo), n.y);
                self.text(dc, &t, Face::Text, 13.0, 500, x, rc.y + 135.0, 0.0, mw, look.fg2)?;
            }
        }
        Ok(())
    }

    /// The next few things coming up.
    fn cal_agenda(&self, dc: &Dc, rc: Rect, look: &Look, today: i64) -> r::R<()> {
        let l = self.lang;
        self.text(dc, tr(l, "Coming up", "Wkrótce"), Face::Text, 12.0, 600, rc.x, rc.y + 34.0, 0.0, rc.w - 30.0, look.fg2)?;
        let items = self.upcoming(today, 3);
        if items.is_empty() {
            let t = tr(l, "Nothing in the next weeks", "Nic w najbliższych tygodniach");
            return self.text(dc, t, Face::Text, 13.0, 400, rc.x, rc.y + 86.0, 0.0, rc.w, look.fg3).map(|_| ());
        }
        let mut y = rc.y + 48.0;
        for (z, it) in items {
            let c = if it.holiday { look.red } else { look.accent };
            r::fill_round(dc, r::rect(rc.x, y + 3.0, 3.0, 28.0), 1.5, c)?;
            self.text(dc, &it.title, Face::Text, 13.5, 600, rc.x + 11.0, y + 16.0, 0.0, rc.w - 11.0, look.fg)?;
            let mut when = self.when(z, today);
            if !it.time.is_empty() {
                when = format!("{when} · {}", it.time);
            }
            self.text(dc, &when, Face::Text, 12.0, 400, rc.x + 11.0, y + 31.0, 0.0, rc.w - 11.0, look.fg2)?;
            y += 36.0;
        }
        Ok(())
    }

    fn cal_month(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look, today: i64) -> r::R<()> {
        let ((y, m), sel) = self.cal_view(w.id);
        let hov = self.wid.hover.filter(|(h, _)| *h == w.id).and(self.wid.hover_part);
        // Another month: it slides in from its side (its name and its days).
        let (tn, tp) = if self.moves(w) { (self.anim_t(w.id, "month_next"), self.anim_t(w.id, "month_prev")) } else { (1.0, 1.0) };
        let (t, dir) = if tn < 1.0 { (tn, 1.0) } else { (tp, -1.0) };
        let e = ease_out(t);
        let slide = |dc: &Dc, f: &dyn Fn() -> r::R<()>| self.coming_in(dc, rc, e, 40.0 * dir, 0.0, f);
        // The month, and the arrows to the months before and after.
        let title = format!("{} {}", data::month_name(m), y);
        slide(dc, &|| self.text(dc, &title, Face::Text, 17.0, 600, rc.x + PAD + 4.0, rc.y + 34.0, 0.0, rc.w - 130.0, look.fg).map(|_| ()))?;
        for (part, g, x) in [(Part::Prev, "\u{E70E}", rc.right() - 88.0), (Part::Next, "\u{E70D}", rc.right() - 56.0)] {
            if hov == Some(part) {
                r::fill_round(dc, r::rect(x - 15.0, rc.y + 13.0, 30.0, 30.0), 6.0, alpha(look.fg, 0.08))?;
            }
            self.glyph(dc, g, 13.0, x, rc.y + 28.0, look.fg2)?;
        }
        let sunday_first = self.sunday_first();
        let (x0, top, cw, rh) = self.grid_geom(w, rc);
        let red_days = on(w, "red", true);
        for i in 0..7u32 {
            let wd = if sunday_first { (i + 6) % 7 } else { i };
            let c = if red_days && wd == 6 { alpha(look.red, 0.85) } else { look.fg2 };
            self.text(dc, &data::day_name(wd, true), Face::Text, 11.5, 600, x0 + (i as f32 + 0.5) * cw, rc.y + 64.0, 0.5, cw, c)?;
        }
        let start = cal::grid_start(y, m, sunday_first);
        let weeks = on(w, "weeks", false);
        let rad = (cw.min(rh) / 2.0 - 2.5).max(8.0);
        slide(dc, &|| {
        for i in 0..42i64 {
            let z = start + i;
            let (dy, dm, dd) = cal::date(z);
            let (col, row) = ((i % 7) as f32, (i / 7) as f32);
            let cx = x0 + (col + 0.5) * cw;
            let cy = top + (row + 0.5) * rh;
            if weeks && i % 7 == 0 {
                // (The ISO week of the row's Thursday.)
                let thu = z + if sunday_first { 4 } else { 3 };
                self.text(dc, &cal::iso_week(thu).to_string(), Face::Small, 10.0, 400, x0 - 13.0, cy + 3.5, 0.5, 24.0, look.fg3)?;
            }
            let items = self.day_items(z);
            let ours = (dy, dm) == (y, m);
            let off = cal::weekday(dy, dm, dd) == 6 || items.iter().any(|it| it.off);
            let is_today = z == today;
            let mut tc = if !ours { look.fg3 } else if red_days && off { look.red } else { look.fg };
            if is_today {
                r::fill_round(dc, r::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, look.accent)?;
                tc = look.on_accent;
            } else if sel == Some(z) {
                r::fill_round(dc, r::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, alpha(look.fg, 0.13))?;
            } else if hov == Some(Part::Day(z)) {
                r::fill_round(dc, r::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, alpha(look.fg, 0.06))?;
            }
            if !ours && !is_today {
                tc = alpha(tc, 0.75);
            }
            self.text(dc, &dd.to_string(), Face::Text, 14.0, if is_today { 700 } else { 400 }, cx, cy + 5.0, 0.5, cw, tc)?;
            // A dot for events (accent) and holidays (red).
            let ev = items.iter().any(|it| !it.holiday);
            let hol = items.iter().any(|it| it.holiday);
            let dots: Vec<_> = [(ev, look.accent), (hol, look.red)].into_iter().filter(|d| d.0).map(|d| d.1).collect();
            let mut dx = cx - (dots.len() as f32 - 1.0) * 3.5;
            for c in dots {
                let c = if is_today { look.on_accent } else if ours { c } else { alpha(c, 0.5) };
                r::fill_round(dc, r::rect(dx - 2.0, cy + rad - 6.5, 4.0, 4.0), 2.0, c)?;
                dx += 7.0;
            }
        }
        Ok(())
        })?;
        // The picked day (or today): what is on it.
        let fy = rc.bottom() - FOOT;
        r::fill_rect(dc, r::rect(rc.x + PAD, fy, rc.w - 2.0 * PAD, 1.0), look.line)?;
        let z = sel.unwrap_or(today);
        let day = self.when(z, today);
        let x = rc.x + PAD + 4.0;
        let base = fy + 25.0;
        let dw = self.text(dc, &day, Face::Text, 12.5, 600, x, base, 0.0, 120.0, look.fg2)?;
        let items = self.day_items(z);
        let (t, c) = match items.first() {
            None => (tr(self.lang, "No events", "Brak wydarzeń").to_string(), look.fg3),
            Some(it) => {
                let mut t = if it.time.is_empty() { it.title.clone() } else { format!("{} {}", it.time, it.title) };
                if items.len() > 1 {
                    t = format!("{t}  +{}", items.len() - 1);
                }
                (t, if it.holiday { look.red } else { look.fg })
            }
        };
        self.text(dc, &t, Face::Text, 12.5, 400, x + dw + 10.0, base, 0.0, rc.right() - PAD - (x + dw + 10.0), c)?;
        Ok(())
    }
}
