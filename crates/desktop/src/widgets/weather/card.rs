//! The weather as the card in Windows' own widget board shows it: the place, the temperature large
//! with what it is like beside it, and a panel with the next hours (or days), over the weather's
//! color and background (`art`). The large one has that card's measures, on its 298 x 366; the
//! smaller two the same parts closer together. (The other look, a sky, is `scene`.)

use super::super::gfx::{alpha, raindrop, Face};
use super::super::{data, size_of, Bg, Look};
use super::{colors, condition, deg, detail, IN_S, RAIN_MARK};
use crate::app::{ease_out, App};
use deskboxes_core::{Rect, Widget};
use deskboxes_i18n::{t, S};
use deskboxes_render::{self as r, rgba, Color, Dc};

/// From the card's edge to the panel, and the panel's own margin left and right.
const INSET: f32 = 13.0;
const PAD: f32 = 4.0;
const COLUMNS: usize = 5;

/// Where things are, by size: the place's middle and left edge, the temperature's middle and size,
/// the panel's height.
struct Fit {
    left: f32,
    place: (f32, f32),
    now: (f32, f32),
    panel: f32,
}

fn fit(size: &str) -> Fit {
    match size {
        "s" => Fit { left: 20.0, place: (30.0, 14.0), now: (72.0, 48.0), panel: 0.0 },
        "m" => Fit { left: 20.0, place: (25.0, 14.0), now: (56.0, 36.0), panel: 62.0 },
        _ => Fit { left: 33.0, place: (42.0, 20.0), now: (94.0, 52.0), panel: 194.0 },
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

/// Column `i`'s middle in the panel.
fn column(panel: Rect, i: usize) -> f32 {
    panel.x + PAD + (i as f32 + 0.5) * (panel.w - 2.0 * PAD) / COLUMNS as f32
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
        if card.h < 200.0 && card.w > 200.0 { card.h - INSET - fit("m").panel - 2.0 } else { 251.0f32.min(card.h) }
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
            // (Three lines at most on the large one, as wide as there. On the medium one the sun and the
            // moon are where they would be: beside the temperature instead.)
            let beside = size == "m";
            let from = f.left + wide + tall * 0.25 + if beside { 10.0 } else { 16.0 };
            let room = (right - from).min(160.0);
            let mut lines = self.weather_lines(cond, 14.0, room, if beside { 1 } else { 2 });
            if !range.is_empty() {
                lines.push(range.clone());
            }
            let ((x, align), high) = (if beside { (from, 0.0) } else { (right, 1.0) }, if beside { 18.0 } else { 20.0 });
            for (i, s) in lines.iter().enumerate() {
                self.strong(dc, s, 14.0, x, cy + (i as f32 - (lines.len() - 1) as f32 / 2.0) * high, align, room, look.fg)?;
            }
            Ok(())
        })?;
        if size == "s" {
            return Ok(());
        }
        // (Without its frame the first and last column stand under the ends of what is above.)
        let inset = if size == "m" { 2.0 } else { INSET };
        let panel = Rect::new(inset, rc.h - INSET - f.panel, rc.w - 2.0 * inset, f.panel);
        let e = come(0.12);
        self.coming_in(dc, panel, e, 0.0, 8.0, || {
            // (The medium one has no frame: with one the forecast was half of it.)
            if size == "m" {
            } else if self.weather_card_colors(w) {
                r::fill_round(dc, super::super::rf(panel), 4.0, self.weather_base(w, wx))?;
                r::fill_round(dc, super::super::rf(panel), 4.0, if look.light { rgba(255, 255, 255, 0.45) } else { rgba(157, 168, 217, 0.10) })?;
            } else {
                self.win_card(dc, panel, 0.0, look)?;
            }
            let what = detail(w);
            let facts = if what == "details" { self.weather_facts(w, &wx.more) } else { vec![] };
            if !facts.is_empty() {
                return self.weather_fact_grid(dc, &facts, panel, if size == "m" { f.left } else { panel.x + 12.0 }, look);
            }
            // (The hours start with the next: now is over them.)
            let later = usize::from(wx.hours.len() > COLUMNS);
            let columns: Vec<Column> = if what == "daily" {
                wx.days.iter().enumerate().map(|(i, d)| Column { over: day_label(d, i == 0, l), symbol: d.symbol.clone(), code: d.code, day: true, value: deg(d.max), under: Err(deg(d.min)) }).collect()
            } else {
                wx.hours.iter().skip(later).map(|h| Column { over: column_hour(h.h), symbol: h.symbol.clone(), code: h.code, day: h.day, value: deg(h.temp), under: Ok(h.rain) }).collect()
            };
            for (i, c) in columns.iter().take(COLUMNS).enumerate() {
                self.weather_column(dc, c, column(panel, i), panel, size == "m", look)?;
            }
            Ok(())
        })
    }

    fn weather_column(&self, dc: &Dc, c: &Column, cx: f32, panel: Rect, compact: bool, look: &Look) -> r::R<()> {
        let wide = (panel.w - 2.0 * PAD) / COLUMNS as f32;
        if compact {
            self.strong(dc, &c.over, 12.0, cx, panel.y + 12.0, 0.5, wide, look.fg)?;
            self.weather_symbol(dc, &c.symbol, c.code, c.day, cx, panel.y + 31.0, 20.0, look)?;
            // (The day's lowest beside its highest: they fit in one line.)
            let value = match &c.under { Err(low) => format!("{} {low}", c.value), Ok(_) => c.value.clone() };
            return self.strong(dc, &value, 12.0, cx, panel.y + 50.0, 0.5, wide, look.fg).map(|_| ());
        }
        self.strong(dc, &c.over, 14.0, cx, panel.y + 34.0, 0.5, wide, look.fg)?;
        self.weather_symbol(dc, &c.symbol, c.code, c.day, cx, panel.y + 80.0, 24.0, look)?;
        self.strong(dc, &c.value, 14.0, cx, panel.y + 118.0, 0.5, wide, look.fg)?;
        match &c.under {
            Err(low) => self.text(dc, low, Face::Text, 14.0, 400, cx, panel.y + 156.9, 0.5, wide, look.fg).map(|_| ()),
            Ok(rain) => {
                let said = format!("{}%", rain.clamp(0.0, 100.0).round());
                let long = self.text_width(&said, Face::Text, 14.0, 600) + RAIN_MARK;
                raindrop(dc, &self.gpu.factory, cx - long / 2.0 + 3.0, panel.y + 151.7, look.fg)?;
                self.strong(dc, &said, 14.0, cx + long / 2.0, panel.y + 152.0, 1.0, wide, look.fg).map(|_| ())
            }
        }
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
    fn five_columns_are_centered_in_the_panel() {
        let panel = Rect::new(13.0, 137.0, 318.0, 194.0);
        assert_eq!(column(panel, 2), 172.0);
        assert!((column(panel, 0) - panel.x - (panel.right() - column(panel, 4))).abs() < 0.001);
    }

    #[test]
    fn nothing_of_now_is_behind_the_panel() {
        for (size, h) in [("m", 164.0), ("l", 344.0)] {
            let f = fit(size);
            assert!(f.now.0 + f.now.1 * 0.36 < h - INSET - f.panel, "{size}");
            assert!(f.place.0 + f.place.1 * 0.5 < f.now.0 - f.now.1 * 0.36, "{size}");
        }
    }
}
