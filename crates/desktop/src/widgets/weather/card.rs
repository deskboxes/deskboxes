//! The weather in Windows' look (`win`: its text sizes, cards and bars, drawn by us), over the
//! weather's color and background (`art`): the place in the header, now, the next hours on a card
//! and, in the large one, the next days on another. (The other look, a sky, is `scene`.)

use super::super::gfx::{alpha, fill_round_b, raindrop, Face};
use super::super::win::{self, Type, EDGE, HEADER};
use super::super::{data, size_of, Bg, Look};
use super::{colors, condition, deg, detail, temp_color, units, IN_S, RAIN_MARK};
use crate::app::{ease_out, App};
use deskboxes_core::{Rect, Widget};
use deskboxes_i18n::{t, S};
use deskboxes_render::{self as r, rgba, Color, Dc, Paint};

const COLUMNS: usize = 6;
/// The card with the hours, by whether it is the large widget: where it starts, how high it is, and
/// the middles of its four lines (their gaps to its edges are about as wide as those left and right).
const fn hours_card(large: bool) -> (f32, f32, [f32; 4]) {
    if large { (80.0, 86.0, [16.0, 35.0, 54.0, 70.0]) } else { (72.0, 80.0, [15.0, 32.0, 50.0, 65.5]) }
}
/// Over the first and under the last day on their card.
const DAYS_PAD: f32 = 5.0;
/// Between two cards.
const GAP: f32 = 4.0;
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
fn column_hour(h: u32) -> String {
    if data::h24() { format!("{h:02}:00") } else { format!("{}{}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }) }
}

fn day_label(d: &data::Day, first: bool, l: deskboxes_i18n::Lang) -> String {
    let (y, mo, d) = d.date;
    if first { t(l, S::WToday2).into() } else { data::day_name(data::Now { y, mo, d, ..Default::default() }.weekday(), false) }
}

/// Column `i`'s middle on `strip`.
fn column(strip: Rect, i: usize) -> f32 {
    strip.x + (i as f32 + 0.5) * strip.w / COLUMNS as f32
}

/// The card with the days, on a widget `high`: under the hours, or alone.
fn days_card(wide: f32, high: f32, alone: bool) -> Rect {
    let (top, hours, _) = hours_card(true);
    let top = if alone { top } else { top + hours + GAP };
    Rect::new(EDGE, top, wide - 2.0 * EDGE, high - EDGE - top)
}

fn percent(rain: f32) -> String {
    format!("{}%", rain.clamp(0.0, 100.0).round())
}

/// What stands in a column, from the top.
struct Column {
    over: String,
    symbol: String,
    code: u32,
    day: bool,
    value: String,
    /// How likely rain is, or the day's lowest.
    under: Result<f32, String>,
}

impl App {
    /// Whether it is Microsoft's card, in the weather's colors, now.
    pub(in crate::widgets) fn weather_card_colors(&self, w: &Widget) -> bool {
        w.kind == "weather" && colors(w) && super::super::bg_of(w) != Bg::None && self.weather_of(w).0.is_some() && !self.weather_real(w)
    }

    /// How far down things fall on a card this large: to its forecast.
    pub(super) fn weather_falls_to(card: Rect) -> f32 {
        if card.w > 200.0 { hours_card(card.h > 200.0).0 } else { card.h }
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
        self.coming_in(dc, Rect::new(0.0, HEADER, rc.w, rc.h - HEADER), come(0.0), 0.0, 8.0, || {
            let (cy, tall) = if size == "m" { (49.0, 36.0) } else { (56.0, 36.0) };
            let wide = self.text(dc, &deg(wx.temp), Face::Display, tall, 600, EDGE - 1.0, cy + tall * 0.35, 0.0, room, look.fg)?;
            // (Beside the temperature: the sun and the moon are on the right.)
            let x = EDGE + wide + 8.0;
            self.win_text(dc, cond, Type::Body, x, cy - 8.0, 0.0, (rc.w - EDGE - x).min(170.0), look.fg)?;
            self.win_text(dc, &range, Type::Caption, x, cy + 10.0, 0.0, 170.0, look.fg2).map(|_| ())
        })?;
        let (what, large) = (detail(w), size == "l");
        // (The large one has the days anyway: "Daily" is the whole week there, without the hours.)
        let week = large && what == "daily";
        if !week {
            let (top, high, _) = hours_card(large);
            let strip = Rect::new(EDGE, top, room, high);
            self.coming_in(dc, strip, come(0.12), 0.0, 8.0, || {
                self.win_card(dc, strip, 0.0, look)?;
                self.weather_strip(dc, w, wx, what, strip, large, look)
            })?;
        }
        if !large {
            return Ok(());
        }
        let days = &wx.days[..wx.days.len().min(if week { DAYS.1 } else { DAYS.0 })];
        let card = days_card(rc.w, rc.h, week);
        self.coming_in(dc, card, come(if week { 0.12 } else { 0.24 }), 0.0, 8.0, || {
            self.win_card(dc, card, 0.0, look)?;
            let high = (card.h - 2.0 * DAYS_PAD) / days.len().max(1) as f32;
            for (i, d) in days.iter().enumerate() {
                self.weather_day(dc, w, days, i, d, Rect::new(card.x, card.y + DAYS_PAD + i as f32 * high, card.w, high), look)?;
            }
            Ok(())
        })
    }

    /// The small one: the place, the temperature large, what it is like, the day's highest and lowest.
    #[allow(clippy::too_many_arguments)]
    fn paint_weather_small(&self, dc: &Dc, w: &Widget, rc: Rect, wx: &data::Weather, cond: &str, come: f32, look: &Look) -> r::R<()> {
        let (left, room) = (20.0, rc.w - 40.0);
        let strong = |s: &str, size: f32, cy: f32, c: Color| self.text(dc, s, Face::Text, size, 600, left, cy + size * 0.35, 0.0, room, c).map(|_| ());
        self.weather_header(dc, w, rc, look)?;
        self.coming_in(dc, Rect::new(0.0, 30.0, rc.w, rc.h - 30.0), come, 0.0, 8.0, || {
            // (The degree mark stands apart, half as large, at the figures' top.)
            let (cy, tall) = (72.0, 48.0);
            let figure = deg(wx.temp).trim_end_matches('\u{B0}').to_string();
            let wide = self.text(dc, &figure, Face::Display, tall, 600, left - tall * 0.04, cy + tall * 0.35, 0.0, 160.0, look.fg)?;
            self.text(dc, "\u{B0}", Face::Display, tall * 0.5, 600, left + wide - tall * 0.08, cy - tall * 0.35 + tall * 0.36, 0.0, 30.0, look.fg)?;
            // (Over two lines at most, the last one cut off when drawn.)
            let mut lines: Vec<String> = vec![];
            for word in cond.split_whitespace() {
                let longer = lines.last().map(|l| format!("{l} {word}"));
                match longer {
                    Some(l) if lines.len() == 2 || self.text_width(&l, Face::Text, 12.0, 600) <= room => *lines.last_mut().unwrap() = l,
                    _ => lines.push(word.into()),
                }
            }
            for (i, s) in lines.iter().rev().enumerate() {
                strong(s, 12.0, rc.h - 42.0 - 16.0 * i as f32, look.fg)?;
            }
            let range = wx.days.first().map(|d| format!("\u{2191} {}  \u{2193} {}", deg(d.max), deg(d.min))).unwrap_or_default();
            strong(&range, 12.0, rc.h - 24.0, look.fg)
        })
    }

    /// The next hours or days beside each other, or the rest about now.
    #[allow(clippy::too_many_arguments)]
    fn weather_strip(&self, dc: &Dc, w: &Widget, wx: &data::Weather, what: &str, strip: Rect, large: bool, look: &Look) -> r::R<()> {
        let facts = if what == "details" { self.weather_facts(w, &wx.more) } else { vec![] };
        if !facts.is_empty() {
            return self.weather_fact_grid(dc, &facts, Rect::new(strip.x + 12.0, strip.y, strip.w - 12.0, strip.h), look);
        }
        // (The hours start with the next: now is over them.)
        let later = usize::from(wx.hours.len() > COLUMNS);
        let columns: Vec<Column> = if what == "daily" {
            wx.days.iter().enumerate().map(|(i, d)| Column { over: day_label(d, i == 0, self.lang), symbol: d.symbol.clone(), code: d.code, day: true, value: deg(d.max), under: Err(deg(d.min)) }).collect()
        } else {
            wx.hours.iter().skip(later).map(|h| Column { over: column_hour(h.h), symbol: h.symbol.clone(), code: h.code, day: h.day, value: deg(h.temp), under: Ok(h.rain) }).collect()
        };
        let wide = strip.w / COLUMNS as f32;
        let (_, _, line) = hours_card(large);
        for (i, c) in columns.iter().take(COLUMNS).enumerate() {
            let (cx, y) = (column(strip, i), strip.y);
            self.win_text(dc, &c.over, Type::Caption, cx, y + line[0], 0.5, wide, look.fg2)?;
            self.weather_symbol(dc, &c.symbol, c.code, c.day, cx, y + line[1], if large { 20.0 } else { 18.0 }, look)?;
            self.win_text(dc, &c.value, Type::Body, cx, y + line[2], 0.5, wide, look.fg)?;
            match &c.under {
                Err(low) => self.win_text(dc, low, Type::Caption, cx, y + line[3], 0.5, wide, look.fg2).map(|_| ())?,
                Ok(rain) => {
                    let long = self.win_width(&percent(*rain), Type::Caption) + RAIN_MARK;
                    self.weather_rain(dc, *rain, cx - long / 2.0, y + line[3], look)?;
                }
            }
        }
        Ok(())
    }

    /// A chance of rain after its drop, from `x` on.
    fn weather_rain(&self, dc: &Dc, rain: f32, x: f32, cy: f32, look: &Look) -> r::R<()> {
        raindrop(dc, &self.gpu.factory, x + 3.0, cy, look.fg2)?;
        self.win_text(dc, &percent(rain), Type::Caption, x + RAIN_MARK, cy, 0.0, 40.0, look.fg2).map(|_| ())
    }

    /// Day `i` of `days` in its row: its name, symbol, chance of rain, and its range on the scale of all.
    #[allow(clippy::too_many_arguments)]
    fn weather_day(&self, dc: &Dc, w: &Widget, days: &[data::Day], i: usize, d: &data::Day, row: Rect, look: &Look) -> r::R<()> {
        let (cy, left, right) = (row.y + row.h / 2.0, row.x + 12.0, row.right() - 12.0);
        self.win_text(dc, &day_label(d, i == 0, self.lang), Type::Body, left, cy, 0.0, 60.0, look.fg)?;
        self.weather_symbol(dc, &d.symbol, d.code, true, left + 74.0, cy, 20.0, look)?;
        if d.rain >= 1.0 {
            self.weather_rain(dc, d.rain, left + 90.0, cy, look)?;
        }
        self.win_text(dc, &deg(d.min), Type::Body, left + 160.0, cy, 1.0, 40.0, look.fg2)?;
        self.win_text(dc, &deg(d.max), Type::Body, right, cy, 1.0, 40.0, look.fg)?;
        // As WinUI's ProgressBar, but from the day's lowest to its highest, in the colors of those
        // temperatures (cold is blue: the accent color can be a red).
        let (x, wide) = (left + 172.0, right - 40.0 - (left + 172.0));
        let (lo, hi) = days.iter().fold((f32::MAX, f32::MIN), |(lo, hi), d| (lo.min(d.min), hi.max(d.max)));
        let at = |t: f32| x + ((t - lo) / (hi - lo).max(1.0)).clamp(0.0, 1.0) * wide;
        let (a, b) = (at(d.min.min(d.max)).min(x + wide - 3.0), at(d.min.max(d.max)));
        let y = (cy * self.scale - 0.5).round() / self.scale;
        for (from, to) in [(x, a), (b.max(a + 3.0), x + wide)] {
            if to - from > 0.5 {
                r::fill_rect(dc, r::rect(from, y, to - from, 1.0), win::strong(look.light))?;
            }
        }
        let color = |t: f32| temp_color(if units(w) == "f" { (t - 32.0) / 1.8 } else { t });
        let b = b.max(a + 3.0);
        fill_round_b(dc, Rect::new(a, y - 1.0, b - a, 3.0), 1.5, &Paint::linear(a, y, b, y, &[(0.0, color(d.min.min(d.max))), (1.0, color(d.min.max(d.max)))]))
    }

    /// The place's name as the header (privacy mode: a bar). No icon: a city's name says what it is.
    pub(super) fn weather_header(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let small = size_of(w) == "s";
        let (place, left, cy) = if small { (w.opt("place"), 20.0, 30.0) } else { (w.opt("place"), EDGE, HEADER / 2.0) };
        let (face, size, weight) = if small { (Face::Text, 14.0, 600) } else { (Face::Small, 12.0, 400) };
        let room = rc.w - 2.0 * left;
        let (visible, masked) = self.privacy_opacity(self.settings.privacy.place);
        if masked > 0.0 && !place.is_empty() {
            crate::draw::paint_private_bar(dc, crate::draw::private_bar(left, cy - 1.0, place.chars().count(), room), look.fg, masked)?;
        }
        self.text(dc, place, face, size, weight, left, cy + size * 0.35, 0.0, room, alpha(look.fg, look.fg.a * visible)).map(|_| ())
    }

    /// Wind, humidity and the like: up to six, three beside each other.
    fn weather_fact_grid(&self, dc: &Dc, facts: &[(&'static str, String)], at: Rect, look: &Look) -> r::R<()> {
        let (wide, high) = (at.w / 3.0, (at.h - 8.0) / 2.0);
        for (i, (name, value)) in facts.iter().enumerate().take(6) {
            let (x, cy) = (at.x + (i % 3) as f32 * wide, at.y + 4.0 + ((i / 3) as f32 + 0.5) * high);
            self.win_text(dc, name, Type::Caption, x, cy - 8.0, 0.0, wide - 6.0, look.fg2)?;
            self.win_text(dc, value, Type::Body, x, cy + 8.0, 0.0, wide - 6.0, look.fg)?;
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
            let (top, tall, line) = hours_card(large);
            let strip = Rect::new(EDGE, top, 320.0, tall);
            assert!((column(strip, 0) + column(strip, COLUMNS - 1) - 344.0).abs() < 0.001);
            assert!(strip.bottom() <= high - EDGE && line[3] + 6.0 < tall);
        }
    }

    #[test]
    fn the_days_have_room_for_their_rows() {
        for (count, alone) in [(DAYS.0, false), (DAYS.1, true)] {
            let card = days_card(344.0, 344.0, alone);
            assert!((card.h - 2.0 * DAYS_PAD) / count as f32 >= 30.0 && card.bottom() == 344.0 - EDGE, "{count}");
        }
    }
}
