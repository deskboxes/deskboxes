//! The weather as the card in Windows' own widget board shows it: the place, the temperature large
//! with what it is like beside it, over the weather's color and background (`art`). Under that the
//! next hours, and in the large one the next days with their rain and range too: tighter than
//! Windows' card, which has five hours in the same room. (The other look, a sky, is `scene`.)

use super::super::gfx::{alpha, raindrop, Face};
use super::super::{data, size_of, Bg, Look};
use super::{colors, condition, deg, detail, IN_S, RAIN_MARK};
use crate::app::{ease_out, App};
use deskboxes_core::{Rect, Widget};
use deskboxes_i18n::{t, S};
use deskboxes_render::{self as r, rgba, Color, Dc};

/// From the card's edge to its texts (medium and large).
const EDGE: f32 = 16.0;
const COLUMNS: usize = 6;
/// The columns of the forecast, from the top: where they start, how high they are.
const STRIP: (f32, f32) = (80.0, 74.0);
/// Where the days end, and how many there are under the hours, or alone.
const DAYS_END: f32 = 338.0;
const DAYS: (usize, usize) = (5, 7);

/// Where things are, by size: the place's middle and left edge, the temperature's middle and size.
struct Fit {
    left: f32,
    place: (f32, f32),
    now: (f32, f32),
}

fn fit(size: &str) -> Fit {
    match size {
        "s" => Fit { left: 20.0, place: (30.0, 14.0), now: (72.0, 48.0) },
        _ => Fit { left: EDGE, place: (23.0, 14.0), now: (53.0, 38.0) },
    }
}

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

/// Column `i`'s middle: the first and the last stand under the ends of what is above.
fn column(wide: f32, i: usize) -> f32 {
    let first = EDGE + 15.0;
    first + i as f32 * (wide - 2.0 * first) / (COLUMNS - 1) as f32
}

/// The rows of the days: where the first one starts, how high each is.
fn day_rows(count: usize, alone: bool) -> (f32, f32) {
    let top = if alone { STRIP.0 + 2.0 } else { STRIP.0 + STRIP.1 + 9.0 };
    (top, (DAYS_END - top) / count.max(1) as f32)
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

    /// Text in semibold, centered on `cy`. Its width.
    #[allow(clippy::too_many_arguments)]
    fn strong(&self, dc: &Dc, s: &str, size: f32, x: f32, cy: f32, align: f32, max_w: f32, c: Color) -> r::R<f32> {
        self.text(dc, s, Face::Text, size, 600, x, cy + size * 0.35, align, max_w, c)
    }

    /// How far down things fall on a card this large: to its forecast.
    pub(super) fn weather_falls_to(card: Rect) -> f32 {
        if card.w > 200.0 { STRIP.0 } else { card.h }
    }

    pub(super) fn paint_weather_card(&self, dc: &Dc, w: &Widget, rc: Rect, wx: &data::Weather, look: &Look) -> r::R<()> {
        let (l, size) = (self.lang, size_of(w));
        let (code, _) = Self::sky_of(w, wx);
        let f = fit(size);
        let cond = if wx.text.is_empty() || !w.opt("testSky").is_empty() { condition(l, code) } else { wx.text.as_str() };
        let in_t = if self.moves(w) { self.anim_t(w.id, "forecast") } else { 1.0 };
        let come = |delay: f32| ease_out(((in_t * IN_S - delay) / 0.4).clamp(0.0, 1.0));
        self.weather_place(dc, w, f.left, f.place, rc.w - 2.0 * f.left, look)?;
        let range = wx.days.first().map(|d| format!("\u{2191} {}  \u{2193} {}", deg(d.max), deg(d.min))).unwrap_or_default();
        let right = rc.w - f.left;
        self.coming_in(dc, Rect::new(0.0, f.place.0, rc.w, rc.h - f.place.0), come(0.0), 0.0, 8.0, || {
            // (The degree mark stands apart, half as large, at the figures' top.)
            let (cy, tall) = f.now;
            let figure = deg(wx.temp).trim_end_matches('\u{B0}').to_string();
            let wide = self.text(dc, &figure, Face::Display, tall, 600, f.left - tall * 0.04, cy + tall * 0.35, 0.0, 160.0, look.fg)?;
            self.text(dc, "\u{B0}", Face::Display, tall * 0.5, 600, f.left + wide - tall * 0.08, cy - tall * 0.35 + tall * 0.36, 0.0, 30.0, look.fg)?;
            if size == "s" {
                let lines = self.weather_lines(cond, 12.0, rc.w - 2.0 * f.left, 2);
                for (i, s) in lines.iter().rev().enumerate() {
                    self.strong(dc, s, 12.0, f.left, rc.h - 42.0 - 16.0 * i as f32, 0.0, rc.w - 2.0 * f.left, look.fg)?;
                }
                return self.strong(dc, &range, 12.0, f.left, rc.h - 24.0, 0.0, rc.w - 2.0 * f.left, look.fg).map(|_| ());
            }
            // (Beside the temperature: the sun and the moon are on the right.)
            let from = f.left + wide + tall * 0.25 + 10.0;
            let room = (right - from).min(160.0);
            let mut lines = self.weather_lines(cond, 14.0, room, 1);
            if !range.is_empty() {
                lines.push(range.clone());
            }
            for (i, s) in lines.iter().enumerate() {
                self.strong(dc, s, 14.0, from, cy + (i as f32 - (lines.len() - 1) as f32 / 2.0) * 18.0, 0.0, room, look.fg)?;
            }
            Ok(())
        })?;
        if size == "s" {
            return Ok(());
        }
        let (what, large) = (detail(w), size == "l");
        // (The large one has the days anyway: "Daily" is the whole week there, without the hours.)
        let week = large && what == "daily";
        if !week {
            let strip = Rect::new(0.0, STRIP.0, rc.w, STRIP.1);
            self.coming_in(dc, strip, come(0.12), 0.0, 8.0, || self.weather_strip(dc, w, wx, what, strip, look))?;
        }
        if !large {
            return Ok(());
        }
        let days = &wx.days[..wx.days.len().min(if week { DAYS.1 } else { DAYS.0 })];
        let (top, high) = day_rows(days.len(), week);
        for (i, d) in days.iter().enumerate() {
            let e = come(if week { 0.12 } else { 0.3 } + i as f32 * 0.05);
            let row = Rect::new(0.0, top + i as f32 * high, rc.w, high);
            self.coming_in(dc, row, e, 0.0, 8.0, || self.weather_day(dc, w, days, i, d, row, e, look))?;
        }
        Ok(())
    }

    /// The next hours or days beside each other, or the rest about now.
    fn weather_strip(&self, dc: &Dc, w: &Widget, wx: &data::Weather, what: &str, strip: Rect, look: &Look) -> r::R<()> {
        let facts = if what == "details" { self.weather_facts(w, &wx.more) } else { vec![] };
        if !facts.is_empty() {
            return self.weather_fact_grid(dc, &facts, strip, EDGE, look);
        }
        // (The hours start with the next: now is over them.)
        let later = usize::from(wx.hours.len() > COLUMNS);
        let columns: Vec<Column> = if what == "daily" {
            wx.days.iter().enumerate().map(|(i, d)| Column { over: day_label(d, i == 0, self.lang), symbol: d.symbol.clone(), code: d.code, day: true, value: deg(d.max), under: Err(deg(d.min)) }).collect()
        } else {
            wx.hours.iter().skip(later).map(|h| Column { over: column_hour(h.h), symbol: h.symbol.clone(), code: h.code, day: h.day, value: deg(h.temp), under: Ok(h.rain) }).collect()
        };
        let wide = column(strip.w, 1) - column(strip.w, 0);
        for (i, c) in columns.iter().take(COLUMNS).enumerate() {
            let (cx, y) = (column(strip.w, i), strip.y);
            self.strong(dc, &c.over, 12.0, cx, y + 9.0, 0.5, wide, look.fg)?;
            self.weather_symbol(dc, &c.symbol, c.code, c.day, cx, y + 30.0, 22.0, look)?;
            self.strong(dc, &c.value, 14.0, cx, y + 51.0, 0.5, wide, look.fg)?;
            match &c.under {
                Err(low) => self.text(dc, low, Face::Text, 12.0, 400, cx, y + 67.0 + 4.2, 0.5, wide, look.fg2).map(|_| ())?,
                Ok(rain) => {
                    let long = self.text_width(&percent(*rain), Face::Text, 12.0, 400) + RAIN_MARK;
                    self.weather_rain(dc, *rain, cx - long / 2.0, y + 67.0, look)?;
                }
            }
        }
        Ok(())
    }

    /// A chance of rain after its drop, from `x` on.
    fn weather_rain(&self, dc: &Dc, rain: f32, x: f32, cy: f32, look: &Look) -> r::R<()> {
        raindrop(dc, &self.gpu.factory, x + 3.0, cy, look.fg2)?;
        self.text(dc, &percent(rain), Face::Text, 12.0, 400, x + RAIN_MARK, cy + 4.2, 0.0, 40.0, look.fg2).map(|_| ())
    }

    /// Day `i` of `days` in its row: its name, symbol, chance of rain, and its range on the scale of all.
    #[allow(clippy::too_many_arguments)]
    fn weather_day(&self, dc: &Dc, w: &Widget, days: &[data::Day], i: usize, d: &data::Day, row: Rect, e: f32, look: &Look) -> r::R<()> {
        let (cy, right) = (row.y + row.h / 2.0, row.right() - EDGE);
        self.strong(dc, &day_label(d, i == 0, self.lang), 14.0, EDGE, cy, 0.0, 70.0, look.fg)?;
        self.weather_symbol(dc, &d.symbol, d.code, true, EDGE + 86.0, cy, 22.0, look)?;
        if d.rain >= 1.0 {
            self.weather_rain(dc, d.rain, EDGE + 102.0, cy, look)?;
        }
        let bar = Rect::new(EDGE + 176.0, cy - 2.5, right - 40.0 - (EDGE + 176.0), 5.0);
        self.text(dc, &deg(d.min), Face::Text, 14.0, 400, bar.x - 10.0, cy + 4.9, 1.0, 40.0, look.fg2)?;
        self.strong(dc, &deg(d.max), 14.0, right, cy, 1.0, 40.0, look.fg)?;
        self.weather_range(dc, w, days.iter(), d, bar, e, look)
    }

    /// `s` in semibold over at most `most` lines (the last one cut with an ellipsis when drawn).
    fn weather_lines(&self, s: &str, size: f32, room: f32, most: usize) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for word in s.split_whitespace() {
            let longer = out.last().map(|l| format!("{l} {word}"));
            match longer {
                Some(l) if out.len() == most || self.text_width(&l, Face::Text, size, 600) <= room => *out.last_mut().unwrap() = l,
                _ => out.push(word.into()),
            }
        }
        out
    }

    /// The place's name (privacy mode: a bar).
    pub(super) fn weather_place(&self, dc: &Dc, w: &Widget, left: f32, (cy, size): (f32, f32), room: f32, look: &Look) -> r::R<()> {
        let place = w.opt("place");
        let (visible, masked) = self.privacy_opacity(self.settings.privacy.place);
        if masked > 0.0 && !place.is_empty() {
            crate::draw::paint_private_bar(dc, crate::draw::private_bar(left, cy - 1.0, place.chars().count(), room), look.fg, masked)?;
        }
        self.strong(dc, place, size, left, cy, 0.0, room, alpha(look.fg, look.fg.a * visible)).map(|_| ())
    }

    /// Wind, humidity and the like: up to six, three beside each other.
    fn weather_fact_grid(&self, dc: &Dc, facts: &[(&'static str, String)], panel: Rect, left: f32, look: &Look) -> r::R<()> {
        let (wide, high) = ((panel.w - 2.0 * (left - panel.x)) / 3.0, panel.h / 2.0);
        for (i, (name, value)) in facts.iter().enumerate().take(6) {
            let (x, y) = (left + (i % 3) as f32 * wide, panel.y + (i / 3) as f32 * high);
            let gap = if high > 50.0 { 11.0 } else { 7.5 };
            self.text(dc, name, Face::Text, 12.0, 400, x, y + high / 2.0 - gap + 4.2, 0.0, wide - 6.0, look.fg2)?;
            self.strong(dc, value, if high > 50.0 { 14.0 } else { 12.0 }, x, y + high / 2.0 + gap, 0.0, wide - 6.0, look.fg)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_columns_are_centered_and_reach_both_edges() {
        assert!((column(344.0, 0) + column(344.0, COLUMNS - 1) - 344.0).abs() < 0.001);
        assert!(column(344.0, 1) - column(344.0, 0) > 50.0);
    }

    #[test]
    fn nothing_of_now_is_behind_the_forecast_and_the_days_fit() {
        let f = fit("l");
        assert!(f.now.0 + f.now.1 * 0.36 < STRIP.0);
        assert!(f.place.0 + f.place.1 * 0.5 < f.now.0 - f.now.1 * 0.36);
        assert!(STRIP.0 + STRIP.1 <= 164.0 - 10.0);
        for (count, alone) in [(DAYS.0, false), (DAYS.1, true)] {
            let (top, high) = day_rows(count, alone);
            assert!(high >= 32.0 && top + high * count as f32 <= DAYS_END + 0.01, "{count}");
        }
    }
}
