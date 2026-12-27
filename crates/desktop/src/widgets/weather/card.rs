//! The weather as Microsoft's own widget shows it: the place in the header, now with a large symbol,
//! the days (or hours) on cards, and on the large one the next hours as a curve. A soft color of the
//! weather over whatever the widget is made of. (The other look, a sky, is `scene`.)

use super::super::gfx::{alpha, polyline, raindrop, Face};
use super::super::win::{self, Type, EDGE, HEADER, ICON, TEXT};
use super::super::{bg_of, data, size_of, Bg, Look};
use super::{colors, condition, deg, detail, rain_mark, sky, Sky, IN_S, RAIN_MARK};
use crate::app::{ease_out, App};
use deskboxes_core::{Rect, Widget};
use deskboxes_i18n::{t, S};
use deskboxes_render::{self as r, rgba, Dc, Paint, Shape};

/// What the weather lends the background, in the corner across from the header's: on light, on dark.
fn wash(sky: Sky, day: bool) -> [u32; 2] {
    match (sky, day) {
        (Sky::Clear, true) => [0xFFEBA6, 0x5C4510],
        (Sky::Clear, false) => [0xCDD6F4, 0x1D2C5C],
        (Sky::Partly, true) => [0xF8ECC0, 0x494326],
        (Sky::Partly, false) => [0xD2D9EC, 0x27324F],
        (Sky::Cloudy, _) => [0xD3DCE6, 0x364350],
        (Sky::Fog, _) => [0xDBDFE2, 0x40464B],
        (Sky::Drizzle, _) => [0xC8E0F1, 0x1E4359],
        (Sky::Rain, _) => [0xBAD6F0, 0x163E61],
        (Sky::Snow, _) => [0xD8EBF7, 0x355363],
        (Sky::Storm, _) => [0xD3CBEB, 0x3A2F5C],
    }
}

fn day_label(d: &data::Day, first: bool, l: deskboxes_i18n::Lang) -> String {
    let (y, mo, d) = d.date;
    if first { t(l, S::WToday2).into() } else { data::day_name(data::Now { y, mo, d, ..Default::default() }.weekday(), false) }
}

pub(super) fn hour_label(h: u32) -> String {
    if data::h24() { format!("{h:02}") } else { format!("{}{}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "a" } else { "p" }) }
}

/// `n` cards beside each other in `at`, 4 apart.
fn cards(at: Rect, n: usize) -> impl Iterator<Item = Rect> {
    let w = (at.w - 4.0 * (n - 1) as f32) / n as f32;
    (0..n).map(move |i| Rect::new(at.x + i as f32 * (w + 4.0), at.y, w, at.h))
}

/// A line through `p` without corners (Catmull-Rom), kept between its lowest and highest.
fn curve(p: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q.1), b.max(q.1)));
    let at = |i: isize| p[i.clamp(0, p.len() as isize - 1) as usize];
    let mut out = vec![];
    for i in 0..p.len() as isize - 1 {
        let (a, b, c, d) = (at(i - 1).1, at(i).1, at(i + 1).1, at(i + 2).1);
        for k in 0..12 {
            let t = k as f32 / 12.0;
            let y = 0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t);
            out.push((at(i).0 + (at(i + 1).0 - at(i).0) * t, y.clamp(lo, hi)));
        }
    }
    out.extend(p.last());
    out
}

impl App {
    /// Its color, over what it is made of.
    pub(in crate::widgets) fn paint_weather_wash(&self, dc: &Dc, w: &Widget, at: Rect, rad: f32, look: &Look) -> r::R<()> {
        let Some(wx) = self.weather_of(w).0.filter(|_| colors(w) && bg_of(w) != Bg::None) else { return Ok(()) };
        let (code, day) = Self::sky_of(w, wx);
        let c = wash(sky(code), day)[usize::from(!look.light)];
        let c = rgba((c >> 16) as u8, (c >> 8) as u8, c as u8, 1.0);
        // (Inside its outline. From the header's corner to the one across, as Microsoft's.)
        let at = at.inflate(-1.0);
        let paint = Paint::linear(at.x, at.y, at.right(), at.y + at.w.min(at.h), &[(0.12, alpha(c, 0.0)), (1.0, alpha(c, if look.light { 0.9 } else { 0.8 }))]);
        dc.fill(Shape::Round(super::super::rf(at), (rad - 1.0).max(0.0)), paint)
    }

    /// How likely rain is, after a drop, up to `right`. Its width.
    fn weather_rain(&self, dc: &Dc, percent: f32, right: f32, cy: f32, look: &Look) -> r::R<f32> {
        let said = format!("{}%", percent.clamp(0.0, 100.0).round());
        let wide = self.win_text(dc, &said, Type::Caption, right, cy, 1.0, 40.0, look.fg2)?;
        raindrop(dc, &self.gpu.factory, right - wide - RAIN_MARK + 3.0, cy - 0.3, rain_mark(look))?;
        Ok(wide + RAIN_MARK)
    }

    pub(super) fn paint_weather_card(&self, dc: &Dc, w: &Widget, rc: Rect, wx: &data::Weather, look: &Look) -> r::R<()> {
        let (l, size) = (self.lang, size_of(w));
        let (code, day) = Self::sky_of(w, wx);
        let cond = if wx.text.is_empty() || !w.opt("testSky").is_empty() { condition(l, code) } else { wx.text.as_str() };
        let in_t = if self.moves(w) { self.anim_t(w.id, "forecast") } else { 1.0 };
        let step = |delay: f32| ease_out(((in_t * IN_S - delay) / 0.4).clamp(0.0, 1.0));
        let come = |i: usize| step(0.12 + i as f32 * 0.07);
        self.weather_icon(dc, code, day, ICON, HEADER / 2.0, 22.0, look)?;
        self.weather_place(dc, w, rc.w - EDGE - TEXT, look)?;

        let at = win::content(rc);
        let rain = wx.hours.first().map(|h| h.rain).or(wx.days.first().map(|d| d.rain)).filter(|r| r.is_finite()).unwrap_or(0.0);
        let range = wx.days.first().map_or(String::new(), |d| format!("\u{2191} {}  \u{2193} {}", deg(d.max), deg(d.min)));
        // Now: the symbol, the temperature, and beside them (on the small one under them) the rest.
        let (cy, icon, figure) = match size { "s" => (at.y + 20.0, 46.0, 40.0), "m" => (at.y + 17.0, 44.0, 38.0), _ => (at.y + 30.0, 64.0, 52.0) };
        self.coming_in(dc, Rect::new(0.0, HEADER, rc.w, rc.h - HEADER), step(0.0), 0.0, 8.0, || {
            self.weather_icon(dc, code, day, at.x + icon * 0.45, cy, icon, look)?;
            let (temp, x) = (deg(wx.temp), at.x + icon * 0.9 + 10.0);
            let room = if size == "s" { at.right() - x + 4.0 } else { 110.0 };
            let figure = figure * (room / self.text_width(&temp, Face::Display, figure, 400).max(1.0)).min(1.0);
            let wide = self.text(dc, &temp, Face::Display, figure, 400, x, cy + figure * 0.35, 0.0, room + 1.0, look.fg)?;
            if size == "s" {
                let lines = self.win_wrap(cond, Type::Caption, at.w, 2);
                for (i, s) in lines.iter().enumerate() {
                    self.win_text(dc, s, Type::Caption, at.x, at.y + 54.0 + 15.0 * i as f32 + if lines.len() == 1 { 6.0 } else { 0.0 }, 0.0, at.w, look.fg)?;
                }
                self.weather_rain(dc, rain, at.right(), at.bottom() - 8.0, look)?;
                return self.win_text(dc, &range, Type::Caption, at.x, at.bottom() - 8.0, 0.0, at.w - 36.0, look.fg2).map(|_| ());
            }
            let right = at.right();
            self.win_text(dc, cond, Type::Body, right, cy - 10.0, 1.0, right - x - wide - 12.0, look.fg)?;
            let wet = self.weather_rain(dc, rain, right, cy + 10.0, look)?;
            self.win_text(dc, &range, Type::Caption, right - wet - 10.0, cy + 10.0, 1.0, 120.0, look.fg2).map(|_| ())
        })?;
        if size == "s" {
            return Ok(());
        }
        let what = detail(w, false);
        let facts = if what == "details" { self.weather_facts(w, &wx.more) } else { vec![] };
        if size == "m" {
            let row = Rect::new(at.x, at.y + 40.0, at.w, at.h - 40.0);
            if !facts.is_empty() {
                return self.weather_fact_cards(dc, &facts, row, &come, look);
            }
            if what == "hours" {
                for (i, (h, c)) in wx.hours.iter().zip(cards(row, 6)).enumerate() {
                    let label = if i == 0 { t(l, S::WNow).to_string() } else { hour_label(h.h) };
                    self.weather_card(dc, c, come(i), (&label, h.code, h.day), (&deg(h.temp), None), look)?;
                }
                return Ok(());
            }
            for (i, (d, c)) in wx.days.iter().zip(cards(row, 5)).enumerate() {
                self.weather_card(dc, c, come(i), (&day_label(d, i == 0, l), d.code, true), (&deg(d.max), Some(&deg(d.min))), look)?;
            }
            return Ok(());
        }
        let days = Rect::new(at.x, at.y + 68.0, at.w, 88.0);
        for (i, (d, c)) in wx.days.iter().zip(cards(days, 5)).enumerate() {
            self.weather_card(dc, c, come(i), (&day_label(d, i == 0, l), d.code, true), (&deg(d.max), Some(&deg(d.min))), look)?;
        }
        let under = Rect::new(at.x, days.bottom() + 8.0, at.w, at.bottom() - days.bottom() - 8.0);
        if facts.is_empty() { self.weather_curve(dc, wx, under, step(0.5), look) } else { self.weather_fact_cards(dc, &facts, under, &|i| come(i + 4), look) }
    }

    /// The place's name in the header (privacy mode: a bar).
    pub(super) fn weather_place(&self, dc: &Dc, w: &Widget, room: f32, look: &Look) -> r::R<()> {
        let (place, cy) = (w.opt("place"), HEADER / 2.0);
        let (visible, masked) = self.privacy_opacity(self.settings.privacy.place);
        if masked > 0.0 && !place.is_empty() {
            crate::draw::paint_private_bar(dc, crate::draw::private_bar(TEXT, cy - 1.0, place.chars().count(), room), look.fg, masked)?;
        }
        self.win_text(dc, place, Type::Caption, TEXT, cy, 0.0, room, alpha(look.fg, look.fg.a * visible)).map(|_| ())
    }

    /// A day or an hour: when, its symbol, how warm (and the lowest, under it where there is room).
    fn weather_card(&self, dc: &Dc, at: Rect, e: f32, (when, code, day): (&str, u32, bool), (warm, low): (&str, Option<&str>), look: &Look) -> r::R<()> {
        self.coming_in(dc, at, e, 0.0, 8.0, || {
            self.win_card(dc, at, 0.0, look)?;
            let (cx, tall) = (at.x + at.w / 2.0, at.h > 70.0);
            self.win_text(dc, when, Type::Caption, cx, at.y + if tall { 15.0 } else { 11.0 }, 0.5, at.w - 4.0, look.fg2)?;
            self.weather_icon(dc, code, day, cx, at.y + if tall { 37.0 } else { 29.0 }, if tall { 28.0 } else { 22.0 }, look)?;
            let y = at.y + if tall { 58.0 } else { at.h - 11.0 };
            match low {
                Some(low) if tall => {
                    self.win_text(dc, warm, Type::Strong, cx, y, 0.5, at.w - 4.0, look.fg)?;
                    self.win_text(dc, low, Type::Caption, cx, y + 17.0, 0.5, at.w - 4.0, look.fg2)?;
                }
                Some(low) => {
                    let (a, b) = (self.win_width(warm, Type::Caption), self.win_width(low, Type::Caption));
                    let x = cx - (a + 5.0 + b) / 2.0;
                    self.win_text(dc, warm, Type::Caption, x, y, 0.0, a + 1.0, look.fg)?;
                    self.win_text(dc, low, Type::Caption, x + a + 5.0, y, 0.0, b + 1.0, look.fg2)?;
                }
                None => {
                    self.win_text(dc, warm, Type::Body, cx, y, 0.5, at.w - 4.0, look.fg)?;
                }
            }
            Ok(())
        })
    }

    /// Wind, humidity and the like: up to six, three beside each other.
    fn weather_fact_cards(&self, dc: &Dc, facts: &[(&'static str, String)], at: Rect, come: &dyn Fn(usize) -> f32, look: &Look) -> r::R<()> {
        let high = (at.h - 4.0) / 2.0;
        for (i, (name, value)) in facts.iter().enumerate() {
            let row = Rect::new(at.x, at.y + (i / 3) as f32 * (high + 4.0), at.w, high);
            let Some(c) = cards(row, 3).nth(i % 3) else { continue };
            self.coming_in(dc, c, come(i), 0.0, 8.0, || {
                if high > 40.0 {
                    self.win_card(dc, c, 0.0, look)?;
                    self.win_text(dc, name, Type::Caption, c.x + 8.0, c.y + 17.0, 0.0, c.w - 16.0, look.fg2)?;
                    return self.win_text(dc, value, Type::Body, c.x + 8.0, c.y + 36.0, 0.0, c.w - 16.0, look.fg).map(|_| ());
                }
                self.win_text(dc, name, Type::Caption, c.x, c.y + 6.0, 0.0, c.w - 4.0, look.fg2)?;
                self.win_text(dc, value, Type::Caption, c.x, c.y + 20.0, 0.0, c.w - 4.0, look.fg).map(|_| ())
            })?;
        }
        Ok(())
    }

    /// The next hours: a curve with how warm it is over it, how likely rain is and when under it.
    fn weather_curve(&self, dc: &Dc, wx: &data::Weather, at: Rect, e: f32, look: &Look) -> r::R<()> {
        const N: usize = 6;
        let every = (wx.hours.len().saturating_sub(1) / (N - 1)).clamp(1, 3);
        let hours: Vec<_> = wx.hours.iter().step_by(every).take(N).collect();
        if hours.len() < 2 {
            return Ok(());
        }
        let (lo, hi) = hours.iter().fold((f32::MAX, f32::MIN), |(a, b), h| (a.min(h.temp), b.max(h.temp)));
        let (top, low, foot) = (at.y + 28.0, at.y + 54.0, at.bottom() - 34.0);
        let wide = at.w / hours.len() as f32;
        // (A day as warm throughout is a line in the middle.)
        let y = |t: f32| if hi - lo < 0.5 { (top + low) / 2.0 } else { low - (t - lo) / (hi - lo) * (low - top) };
        let p: Vec<(f32, f32)> = hours.iter().enumerate().map(|(i, h)| (at.x + (i as f32 + 0.5) * wide, y(h.temp))).collect();
        self.coming_in(dc, at.inflate(EDGE), e, 0.0, 8.0, || {
            // (On to both edges, as level as it starts and ends.)
            let mut line = vec![(at.x - EDGE + 1.0, p[0].1)];
            line.extend(curve(&p));
            line.push((at.right() + EDGE - 1.0, p[p.len() - 1].1));
            let mut area = line.clone();
            area.extend([(at.right() + EDGE - 1.0, foot), (at.x - EDGE + 1.0, foot)]);
            let ink = |a: f32| alpha(look.fg, a);
            let fade = Paint::linear(0.0, top, 0.0, foot, &[(0.0, ink(0.09)), (1.0, ink(0.0))]);
            super::super::gfx::fill(dc, &polyline(&self.gpu.factory, &area, true)?, &fade)?;
            super::super::gfx::stroke_c(dc, &polyline(&self.gpu.factory, &line, false)?, ink(0.3), 1.5, &self.shapes()?.round)?;
            for (h, (x, y)) in hours.iter().zip(&p) {
                self.win_text(dc, &deg(h.temp), Type::Body, *x, y - 14.0, 0.5, wide, look.fg)?;
                let said = self.win_width(&format!("{}%", h.rain.clamp(0.0, 100.0).round()), Type::Caption) + RAIN_MARK;
                self.weather_rain(dc, h.rain, x + said / 2.0, at.bottom() - 24.0, look)?;
                self.win_text(dc, &hour_label(h.h), Type::Caption, *x, at.bottom() - 7.0, 0.5, wide, look.fg2)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_weather_lends_a_color_of_its_own() {
        let all = [0, 2, 3, 45, 51, 61, 71, 95].map(sky);
        for light in 0..2 {
            let mut seen: Vec<u32> = all.iter().map(|s| wash(*s, true)[light]).chain([wash(Sky::Clear, false)[light], wash(Sky::Partly, false)[light]]).collect();
            // (Pale on light and deep on dark: the texts stay those of the theme.)
            for c in &seen {
                let sum = (c >> 16) + (c >> 8 & 255) + (c & 255);
                assert!(if light == 0 { sum > 570 } else { sum < 250 }, "{c:06X}");
            }
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), 10);
        }
    }

    #[test]
    fn the_curve_goes_through_every_hour_and_no_further() {
        let p = [(0.0, 10.0), (10.0, 30.0), (20.0, 12.0), (30.0, 12.0)];
        let c = curve(&p);
        assert!(p.iter().all(|q| c.iter().any(|x| (x.0 - q.0).abs() < 1e-3 && (x.1 - q.1).abs() < 1e-3)));
        assert!(c.iter().all(|q| (10.0..=30.0).contains(&q.1)) && c.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn cards_fill_the_width() {
        let at = Rect::new(16.0, 0.0, 312.0, 60.0);
        for n in [3, 5, 6] {
            let c: Vec<_> = cards(at, n).collect();
            assert!((c[n - 1].right() - 328.0).abs() < 0.01 && c.windows(2).all(|w| (w[1].x - w[0].right() - 4.0).abs() < 0.01));
        }
    }
}
