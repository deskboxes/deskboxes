//! The weather on its color and background (`art`): the place, the temperature with what it is like beside it,
//! the next hours and, in the large one, the next days, a line between them. The place, the temperature and the
//! condition are as large in all three sizes, and there is room between everything. (No chance of rain: it takes
//! tiles as high as Microsoft's to show it well.) (The other look, a sky, is `scene`.)

use super::super::gfx::{alpha, fill_round_b, Face};
use super::super::win::{self, Type, EDGE};
use super::super::{data, size_of, Bg, Look};
use super::{colors, condition, deg, detail, temp_color, units, IN_S};
use crate::app::{ease_out, App};
use deskboxes_core::{Rect, Widget};
use deskboxes_i18n::{t, S};
use deskboxes_render::{self as r, rgba, Color, Dc, Paint};

const COLUMNS: usize = 6;
/// The middles of the place's name and of the temperature, and how high its figures are.
const PLACE: f32 = 24.0;
const NOW: f32 = 53.0;
const FIGURE: f32 = 44.0;
/// The hours, by whether it is the large widget: where they start, and how high they are.
const fn hours_at(large: bool) -> (f32, f32) {
    if large { (98.0, 62.0) } else { (86.0, 62.0) }
}
/// The middles of their three lines; with the day's lowest under its highest, of four.
const LINES: [f32; 3] = [7.0, 31.0, 54.0];
const LINES_LOW: [f32; 4] = [6.0, 23.0, 41.0, 55.0];
/// Between the hours and the days, a line in its middle; there is one as far over the hours, too.
const GAP: f32 = 22.0;
/// How many days there are under the hours, or alone.
const DAYS: (usize, usize) = (5, 7);

/// Its texts over the weather's color, on light and on dark.
pub(in crate::widgets) fn text_color(light: bool) -> Color {
    if light { rgba(0x27, 0x23, 0x20, 1.0) } else { rgba(0xE5, 0xEB, 0xFA, 1.0) }
}

pub(super) fn hour_label(h: u32) -> String {
    if data::h24() { format!("{h:02}") } else { format!("{}{}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "a" } else { "p" }) }
}

/// The hour over a column ("3PM", "15:00").
pub(in crate::widgets) fn column_hour(h: u32) -> String {
    if data::h24() { format!("{h:02}:00") } else { format!("{}{}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }) }
}

fn day_label(d: &data::Day, first: bool, l: deskboxes_i18n::Lang) -> String {
    let (y, mo, d) = d.date;
    if first { t(l, S::WToday2).into() } else { data::day_name(data::Now { y, mo, d, ..Default::default() }.weekday(), false) }
}

/// Column `i`'s middle on `strip`: the first begins and the last ends where everything else does.
fn column(strip: Rect, i: usize) -> f32 {
    strip.x + HALF_LABEL + i as f32 * (strip.w - 2.0 * HALF_LABEL) / (COLUMNS - 1) as f32
}

/// Half as wide as an hour ("12PM").
const HALF_LABEL: f32 = 15.0;

/// Where the days are, on a widget `high`: under the hours, or alone.
fn days_at(wide: f32, high: f32, alone: bool) -> Rect {
    let (top, hours) = hours_at(true);
    let top = if alone { top } else { top + hours + GAP };
    Rect::new(EDGE, top, wide - 2.0 * EDGE, high - EDGE - top)
}

/// What stands in a column, from the top.
struct Column {
    over: String,
    symbol: String,
    code: u32,
    day: bool,
    value: String,
    /// The day's lowest.
    low: Option<String>,
}

impl App {
    /// Whether it is Microsoft's card, in the weather's colors, now.
    pub(in crate::widgets) fn weather_card_colors(&self, w: &Widget) -> bool {
        w.kind == "weather" && !super::super::is_glass(w) && colors(w) && super::super::bg_of(w) != Bg::None && self.weather_of(w).0.is_some() && !self.weather_real(w)
    }

    /// How far down things fall on a card this large: to its forecast.
    pub(super) fn weather_falls_to(card: Rect) -> f32 {
        if card.w > 200.0 { hours_at(card.h > 200.0).0 } else { card.h }
    }

    pub(super) fn paint_weather_card(&self, dc: &Dc, w: &Widget, rc: Rect, wx: &data::Weather, look: &Look) -> r::R<()> {
        let (l, size) = (self.lang, size_of(w));
        let (code, _) = Self::sky_of(w, wx);
        let cond = if wx.text.is_empty() || !w.opt("testSky").is_empty() { condition(l, code) } else { wx.text.as_str() };
        let in_t = if self.moves(w) { self.anim_t(w.id, "forecast") } else { 1.0 };
        let come = |delay: f32| ease_out(((in_t * IN_S - delay) / 0.4).clamp(0.0, 1.0));
        let room = rc.w - 2.0 * EDGE;
        if size == "s" {
            return self.paint_weather_small(dc, w, rc, wx, cond, come(0.0), look);
        }
        self.weather_header(dc, w, rc, look)?;
        let range = wx.days.first().map(|d| format!("\u{2191} {}  \u{2193} {}", deg(d.max), deg(d.min))).unwrap_or_default();
        self.coming_in(dc, Rect::new(0.0, PLACE + 8.0, rc.w, rc.h - PLACE - 8.0), come(0.0), 0.0, 8.0, || {
            // (Beside the temperature: the sun and the moon are on the right.)
            let x = self.weather_figure(dc, wx, look)? + 12.0;
            self.text(dc, cond, Face::Text, 14.0, 600, x, NOW - 9.0 + 4.9, 0.0, (rc.w - EDGE - x).min(170.0), look.fg)?;
            if look.glass {
                // (On glass there is no sky to say it.)
                self.weather_icon(dc, code, wx.day, rc.w - EDGE - 21.0, NOW - 6.0, 46.0, look)?;
            }
            self.win_text(dc, &range, Type::Body, x, NOW + 11.0, 0.0, 170.0, look.fg).map(|_| ())
        })?;
        let (what, large) = (detail(w), size == "l");
        // (The large one has the days anyway: "Daily" is the whole week there, without the hours.)
        let week = large && what == "daily";
        if !week {
            let (top, high) = hours_at(large);
            let strip = Rect::new(EDGE, top, room, high);
            self.coming_in(dc, strip, come(0.12), 0.0, 8.0, || self.weather_strip(dc, w, wx, what, strip, look))?;
        }
        if !large {
            return Ok(());
        }
        let days = &wx.days[..wx.days.len().min(if week { DAYS.1 } else { DAYS.0 })];
        let at = days_at(rc.w, rc.h, week);
        let line = |y: f32| r::fill_rect(dc, r::rect(EDGE, y, room, 1.0), alpha(look.fg, 0.16));
        line(hours_at(true).0 - GAP / 2.0)?;
        if !week {
            line(at.y - GAP / 2.0)?;
        }
        self.coming_in(dc, at, come(if week { 0.12 } else { 0.24 }), 0.0, 8.0, || {
            let high = at.h / days.len().max(1) as f32;
            for (i, d) in days.iter().enumerate() {
                self.weather_day(dc, w, days, i, d, Rect::new(at.x, at.y + i as f32 * high, at.w, high), look)?;
            }
            Ok(())
        })
    }

    /// The temperature now, as large in every size. Where it ends.
    fn weather_figure(&self, dc: &Dc, wx: &data::Weather, look: &Look) -> r::R<f32> {
        // (The degree mark stands apart, half as large, at the figures' top.)
        let figure = deg(wx.temp).trim_end_matches('\u{B0}').to_string();
        let bold = if look.glass { 300 } else { 600 };
        let wide = self.text(dc, &figure, Face::Display, FIGURE, bold, EDGE - FIGURE * 0.04, NOW + FIGURE * 0.35, 0.0, 160.0, look.fg)?;
        let mark = self.text(dc, "\u{B0}", Face::Display, FIGURE * 0.5, bold, EDGE + wide - FIGURE * 0.08, NOW + FIGURE * 0.01, 0.0, 30.0, look.fg)?;
        Ok(EDGE + wide - FIGURE * 0.08 + mark)
    }

    /// The small one: the place, the temperature large, what it is like, the day's highest and lowest.
    #[allow(clippy::too_many_arguments)]
    fn paint_weather_small(&self, dc: &Dc, w: &Widget, rc: Rect, wx: &data::Weather, cond: &str, come: f32, look: &Look) -> r::R<()> {
        let (left, room) = (EDGE, rc.w - 2.0 * EDGE);
        let strong = |s: &str, size: f32, cy: f32, c: Color| self.text(dc, s, Face::Text, size, 600, left, cy + size * 0.35, 0.0, room, c).map(|_| ());
        self.weather_header(dc, w, rc, look)?;
        self.coming_in(dc, Rect::new(0.0, 30.0, rc.w, rc.h - 30.0), come, 0.0, 8.0, || {
            self.weather_figure(dc, wx, look)?;
            // (Over two lines at most, the last one cut off when drawn.)
            let mut lines: Vec<String> = vec![];
            for word in cond.split_whitespace() {
                let longer = lines.last().map(|l| format!("{l} {word}"));
                match longer {
                    Some(l) if lines.len() == 2 || self.text_width(&l, Face::Text, 14.0, 600) <= room => *lines.last_mut().unwrap() = l,
                    _ => lines.push(word.into()),
                }
            }
            if look.glass && lines.len() < 2 {
                self.weather_icon(dc, Self::sky_of(w, wx).0, wx.day, left + 12.0, rc.h - EDGE - 50.0, 28.0, look)?;
            }
            for (i, s) in lines.iter().rev().enumerate() {
                strong(s, 14.0, rc.h - EDGE - 26.0 - 18.0 * i as f32, look.fg)?;
            }
            let range = wx.days.first().map(|d| format!("\u{2191} {}  \u{2193} {}", deg(d.max), deg(d.min))).unwrap_or_default();
            self.win_text(dc, &range, Type::Body, left, rc.h - EDGE - 7.0, 0.0, room, look.fg).map(|_| ())
        })
    }

    /// The next hours or days beside each other, or the rest about now.
    #[allow(clippy::too_many_arguments)]
    fn weather_strip(&self, dc: &Dc, w: &Widget, wx: &data::Weather, what: &str, strip: Rect, look: &Look) -> r::R<()> {
        let facts = if what == "details" { self.weather_facts(w, &wx.more) } else { vec![] };
        if !facts.is_empty() {
            return self.weather_fact_grid(dc, &facts, strip, look);
        }
        // (The hours start with the next: now is over them.)
        let later = usize::from(wx.hours.len() > COLUMNS);
        let columns: Vec<Column> = if what == "daily" {
            wx.days.iter().enumerate().map(|(i, d)| Column { over: day_label(d, i == 0, self.lang), symbol: d.symbol.clone(), code: d.code, day: true, value: deg(d.max), low: Some(deg(d.min)) }).collect()
        } else {
            wx.hours.iter().skip(later).map(|h| Column { over: column_hour(h.h), symbol: h.symbol.clone(), code: h.code, day: h.day, value: deg(h.temp), low: None }).collect()
        };
        let wide = strip.w / COLUMNS as f32;
        for (i, c) in columns.iter().take(COLUMNS).enumerate() {
            let (cx, y) = (column(strip, i), strip.y);
            let ([name, symbol, value], size) = if c.low.is_some() { ([LINES_LOW[0], LINES_LOW[1], LINES_LOW[2]], 18.0) } else { (LINES, 22.0) };
            self.win_text(dc, &c.over, Type::Caption, cx, y + name, 0.5, wide, look.fg2)?;
            self.weather_symbol(dc, &c.symbol, c.code, c.day, cx, y + symbol, size, look)?;
            self.text(dc, &c.value, Face::Text, 14.0, 600, cx, y + value + 4.9, 0.5, wide, look.fg)?;
            if let Some(low) = &c.low {
                self.win_text(dc, low, Type::Caption, cx, y + LINES_LOW[3], 0.5, wide, look.fg2)?;
            }
        }
        Ok(())
    }

    /// Day `i` of `days` in its row: its name, symbol, lowest, its range on the scale of all, highest.
    #[allow(clippy::too_many_arguments)]
    fn weather_day(&self, dc: &Dc, w: &Widget, days: &[data::Day], i: usize, d: &data::Day, row: Rect, look: &Look) -> r::R<()> {
        let (cy, left, right) = (row.y + row.h / 2.0, row.x, row.right());
        self.text(dc, &day_label(d, i == 0, self.lang), Face::Text, 14.0, 600, left, cy + 4.9, 0.0, 60.0, look.fg)?;
        self.weather_symbol(dc, &d.symbol, d.code, true, left + 72.0, cy, 22.0, look)?;
        self.win_text(dc, &deg(d.min), Type::Body, left + 134.0, cy, 1.0, 40.0, look.fg2)?;
        self.win_text(dc, &deg(d.max), Type::Body, right, cy, 1.0, 40.0, look.fg)?;
        // As WinUI's ProgressBar, but from the day's lowest to its highest, in the colors of those
        // temperatures (cold is blue: the accent color can be a red).
        let (x, wide) = (left + 146.0, right - 40.0 - (left + 146.0));
        let (lo, hi) = days.iter().fold((f32::MAX, f32::MIN), |(lo, hi), d| (lo.min(d.min), hi.max(d.max)));
        let at = |t: f32| x + ((t - lo) / (hi - lo).max(1.0)).clamp(0.0, 1.0) * wide;
        let (a, b) = (at(d.min.min(d.max)).min(x + wide - 3.0), at(d.min.max(d.max)));
        let y = (cy * self.scale - 0.5).round() / self.scale;
        if look.glass {
            r::fill_round(dc, r::rect(x, cy - 2.0, wide, 4.0), 2.0, alpha(look.fg, 0.2))?;
        }
        for (from, to) in [(x, a), (b.max(a + 3.0), x + wide)] {
            if to - from > 0.5 && !look.glass {
                r::fill_rect(dc, r::rect(from, y, to - from, 1.0), win::strong(look.light))?;
            }
        }
        let color = |t: f32| temp_color(if units(w) == "f" { (t - 32.0) / 1.8 } else { t });
        let b = b.max(a + 3.0);
        if look.glass {
            return fill_round_b(dc, Rect::new(a, cy - 2.0, (b - a).max(4.0), 4.0), 2.0, &Paint::linear(a, y, b, y, &[(0.0, color(d.min.min(d.max))), (1.0, color(d.min.max(d.max)))]));
        }
        fill_round_b(dc, Rect::new(a, y - 1.0, b - a, 3.0), 1.5, &Paint::linear(a, y, b, y, &[(0.0, color(d.min.min(d.max))), (1.0, color(d.min.max(d.max)))]))
    }

    /// The place's name as the header (privacy mode: a bar). No icon: a city's name says what it is.
    pub(super) fn weather_header(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let (place, left, cy) = (w.opt("place"), EDGE, PLACE);
        let (face, size, weight) = (Face::Text, 14.0, 600);
        // (Old, as the last ones did not come: it says when it is from, under the temperature in the small
        // one, else after the place.)
        let (small, old) = (size_of(w) == "s", self.weather_old_words(w, 130.0));
        let room = if old.is_some() && !small { rc.w * 0.3 } else { rc.w - 2.0 * left };
        if let Some(old) = old {
            let (x, y) = if small { (left, NOW + 32.0) } else { (left + self.text_width(place, face, size, weight).min(room) + 8.0, cy + 0.7) };
            self.win_text(dc, &old, Type::Caption, x, y, 0.0, 130.0, look.fg2)?;
        }
        let (visible, masked) = self.privacy_opacity(self.settings.privacy.place);
        if masked > 0.0 && !place.is_empty() {
            crate::draw::paint_private_bar(dc, crate::draw::private_bar(left, cy - 1.0, place.chars().count(), room), look.fg, masked)?;
        }
        self.text(dc, place, face, size, weight, left, cy + size * 0.35, 0.0, room, alpha(look.fg, look.fg.a * visible)).map(|_| ())
    }

    /// Wind, humidity and the like: up to six in two columns, each with its value at the end of its line.
    fn weather_fact_grid(&self, dc: &Dc, facts: &[(&'static str, String)], at: Rect, look: &Look) -> r::R<()> {
        const BETWEEN: f32 = 24.0;
        let (wide, high) = ((at.w - BETWEEN) / 2.0, at.h / 3.0);
        for (i, (name, value)) in facts.iter().enumerate().take(6) {
            let (x, cy) = (at.x + (i % 2) as f32 * (wide + BETWEEN), at.y + ((i / 2) as f32 + 0.5) * high);
            let said = self.win_text(dc, value, Type::Body, x + wide, cy - 0.5, 1.0, wide * 0.6, look.fg)?;
            self.win_text(dc, name, Type::Caption, x, cy, 0.0, wide - said - 8.0, look.fg2)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_columns_are_centered_and_the_hours_end_inside_the_widget() {
        for (large, high) in [(false, 164.0), (true, 344.0)] {
            let (top, tall) = hours_at(large);
            let strip = Rect::new(EDGE, top, 344.0 - 2.0 * EDGE, tall);
            assert!((column(strip, 0) + column(strip, COLUMNS - 1) - 344.0).abs() < 0.001);
            assert!(strip.bottom() <= high - EDGE && LINES[2] + 7.0 <= tall && LINES_LOW[3] + 6.0 <= tall);
        }
    }

    #[test]
    fn the_days_have_room_for_their_rows() {
        for (count, alone) in [(DAYS.0, false), (DAYS.1, true)] {
            let card = days_at(344.0, 344.0, alone);
            assert!(card.h / count as f32 >= 29.0 && card.bottom() == 344.0 - EDGE, "{count}");
        }
    }
}
