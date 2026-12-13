//! Current conditions, hourly and daily forecasts, and their compact symbols.
//! The atmospheric background is drawn in `scene`.

mod scene;
mod snow;
pub(super) use snow::SnowCache;
mod rain;
mod type_style;
pub(super) use type_style::GlassLetters;

use super::gfx::{self, alpha, blob, crescent, fill, fill_circle_b, polyline, seg, Face};
use super::{bg_of, data, on, size_of, Bg, Look, Part};
use crate::app::{ease_out, App};
use std::sync::OnceLock;
use std::time::Instant;
use deskboxes_core::{Rect, Widget};
use deskboxes_i18n::Lang;
use deskboxes_render::{self as r, rgba, Color, Dc, Paint};

pub(super) fn colors(w: &Widget) -> bool {
    on(w, "sky", true)
}

/// The weather's key (where and in what units) and its place, if it has one.
pub fn key_of(w: &Widget) -> Option<(String, f64, f64, bool)> {
    key_with(w, "")
}

/// `key_of` after `prefix` (made in one go: asked for several times a frame).
fn key_with(w: &Widget, prefix: &str) -> Option<(String, f64, f64, bool)> {
    let lat: f64 = w.opt("lat").parse().ok().filter(|x: &f64| x.is_finite())?;
    let lon: f64 = w.opt("lon").parse().ok().filter(|x: &f64| x.is_finite())?;
    let f = units(w) == "f";
    Some((format!("{prefix}{lat:.3},{lon:.3},{f}"), lat, lon, f))
}

/// "c" or "f" (the user's country's when not chosen).
pub fn units(w: &Widget) -> &'static str {
    match w.opt("units") {
        "f" => "f",
        "c" => "c",
        _ if data::fahrenheit_here() => "f",
        _ => "c",
    }
}

/// How long a new forecast takes to come in (its columns one after another).
pub const IN_S: f32 = 1.0;
const DAILY_TOP: f32 = 163.0;

/// How far apart a calm sky's frames are (5 a second; see `weather_rushes`).
pub const CALM_MS: u64 = 200;

/// Seconds on a clock that only the effects read (wrapping each hour, which no one sees).
fn fx_time() -> f32 {
    static T0: OnceLock<Instant> = OnceLock::new();
    (T0.get_or_init(Instant::now).elapsed().as_secs_f64() % 3600.0) as f32
}

#[derive(Clone, Copy, PartialEq)]
enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Storm,
}

/// WMO weather code → what it looks like.
fn sky(code: u32) -> Sky {
    match code {
        0 => Sky::Clear,
        1 | 2 => Sky::Partly,
        3 => Sky::Cloudy,
        45 | 48 => Sky::Fog,
        51..=57 => Sky::Drizzle,
        61..=67 | 80..=82 => Sky::Rain,
        71..=77 | 85 | 86 => Sky::Snow,
        95..=99 => Sky::Storm,
        _ => Sky::Cloudy,
    }
}

pub fn condition(l: Lang, code: u32) -> &'static str {
    match code {
        0 => deskboxes_i18n::t(l, deskboxes_i18n::S::WClear),
        1 => deskboxes_i18n::t(l, deskboxes_i18n::S::WMostlyClear),
        2 => deskboxes_i18n::t(l, deskboxes_i18n::S::WPartlyCloudy),
        3 => deskboxes_i18n::t(l, deskboxes_i18n::S::WCloudy),
        45 | 48 => deskboxes_i18n::t(l, deskboxes_i18n::S::WFog),
        51 | 53 | 55 => deskboxes_i18n::t(l, deskboxes_i18n::S::WDrizzle),
        56 | 57 => deskboxes_i18n::t(l, deskboxes_i18n::S::WFreezingDrizzle),
        61 => deskboxes_i18n::t(l, deskboxes_i18n::S::WLightRain),
        63 => deskboxes_i18n::t(l, deskboxes_i18n::S::WRain),
        65 => deskboxes_i18n::t(l, deskboxes_i18n::S::WHeavyRain),
        66 | 67 => deskboxes_i18n::t(l, deskboxes_i18n::S::WFreezingRain),
        71 => deskboxes_i18n::t(l, deskboxes_i18n::S::WLightSnow),
        73 => deskboxes_i18n::t(l, deskboxes_i18n::S::WSnow),
        75 => deskboxes_i18n::t(l, deskboxes_i18n::S::WHeavySnow),
        77 => deskboxes_i18n::t(l, deskboxes_i18n::S::WSnowGrains),
        80 | 81 => deskboxes_i18n::t(l, deskboxes_i18n::S::WShowers),
        82 => deskboxes_i18n::t(l, deskboxes_i18n::S::WHeavyShowers),
        85 | 86 => deskboxes_i18n::t(l, deskboxes_i18n::S::WSnowShowers),
        95 | 97 => deskboxes_i18n::t(l, deskboxes_i18n::S::WThunderstorm),
        96 | 99 => deskboxes_i18n::t(l, deskboxes_i18n::S::WThunderstormHail),
        _ => "",
    }
}

fn deg(t: f32) -> String {
    if !t.is_finite() {
        return "—".into();
    }
    let v = t.clamp(-999.0, 999.0).round() as i32;
    // (A real minus sign, as Windows' weather writes it.)
    if v < 0 {
        format!("\u{2212}{}°", -v)
    } else {
        format!("{v}°")
    }
}

/// A temperature's color on the range bar (cold blue … hot orange), in °C.
fn temp_color(c: f32) -> Color {
    let stops = [(-10.0, (0x6E, 0x9B, 0xFF)), (0.0, (0x5A, 0xC8, 0xFA)), (10.0, (0x4C, 0xD9, 0x9A)), (20.0, (0xFF, 0xD0, 0x4A)), (30.0, (0xFF, 0x8A, 0x4C))];
    let c = c.clamp(-10.0, 30.0);
    for w in stops.windows(2) {
        let ((a, ca), (b, cb)) = (w[0], w[1]);
        if c <= b {
            let t = (c - a) / (b - a);
            let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) / 255.0;
            return Color { r: f(ca.0, cb.0), g: f(ca.1, cb.1), b: f(ca.2, cb.2), a: 1.0 };
        }
    }
    rgba(0xFF, 0x8A, 0x4C, 1.0)
}

impl App {
    /// The weather's key with its source's (another source's weather is not this one's), and
    /// its place.
    pub(super) fn weather_key(&self, w: &Widget) -> Option<(String, f64, f64, bool)> {
        let mut source = super::sources::WeatherFrom::id(&self.settings.sources);
        source.push('|');
        key_with(w, &source)
    }

    pub(super) fn weather_of(&self, w: &Widget) -> (Option<&data::Weather>, Option<&str>, bool) {
        let Some((key, ..)) = self.weather_key(w) else { return (None, None, false) };
        match self.wid.weather.get(&key) {
            Some(f) => (f.got.as_ref(), f.err.as_deref(), f.busy),
            None => (None, None, true),
        }
    }

    pub(super) fn weather_has_scene(&self, w: &Widget) -> bool {
        bg_of(w) != Bg::None && (colors(w) || on(w, "effects", true)) && self.weather_of(w).0.is_some()
    }

    /// What the sky is (code, day). (A layout's "testSky" = "code,day" stands in, for trying
    /// each one's picture and effects in a test.)
    fn sky_of(w: &Widget, wx: &data::Weather) -> (u32, bool) {
        w.opt("testSky").split_once(',').and_then(|(c, d)| Some((c.parse().ok()?, d == "1"))).unwrap_or((wx.code, wx.day))
    }

    /// Whether the weather moves: its effects on, it on glass, a place chosen, motion allowed.
    pub(super) fn weather_lives(&self, w: &Widget) -> bool {
        w.kind == "weather" && bg_of(w) != Bg::None && on(w, "effects", true) && self.moves(w) && self.weather_of(w).0.is_some()
    }

    /// Whether its weather needs every frame of the display (rain, snow, a storm falling).
    /// Calm skies (sun, stars, drifting clouds) move under a pixel a second: a few frames a
    /// second are enough, `CALM_MS` apart.
    pub(super) fn weather_rushes(&self, w: &Widget) -> bool {
        let Some(wx) = self.weather_of(w).0 else { return false };
        matches!(sky(Self::sky_of(w, wx).0), Sky::Drizzle | Sky::Rain | Sky::Snow | Sky::Storm)
    }

    pub(super) fn weather_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if key_of(w).is_none() {
            return vec![(rc, Part::Setup)];
        }
        vec![]
    }

    /// The place's name, or dots for it in privacy mode.
    pub(super) fn weather_place<'a>(&self, w: &'a Widget) -> &'a str {
        if self.hides_place() && !w.opt("place").is_empty() {
            "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}"
        } else {
            w.opt("place")
        }
    }

    pub(super) fn paint_weather(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        // (The place fading over to its dots, and back, with privacy mode.)
        let place_c = Color { a: look.fg.a * self.privacy_alpha(self.settings.privacy.place), ..look.fg };
        let text = type_style::WeatherText::new(self, dc, w, look);
        let (got, err, busy) = self.weather_of(w);
        if key_of(w).is_none() {
            self.glyph(dc, "\u{E707}", 26.0, rc.w / 2.0, rc.h / 2.0 - 14.0, look.fg2)?;
            text.draw(deskboxes_i18n::t(l, deskboxes_i18n::S::WChooseAPlace), Face::Text, 14.0, 600, rc.w / 2.0, rc.h / 2.0 + 22.0, 0.5, rc.w - 24.0, look.fg)?;
            return Ok(());
        }
        let Some(wx) = got else {
            let (t, t2) = if busy && err.is_none() { (deskboxes_i18n::t(l, deskboxes_i18n::S::WGettingTheWeather), "") } else { (deskboxes_i18n::t(l, deskboxes_i18n::S::WCanTGetTheWeather), deskboxes_i18n::t(l, deskboxes_i18n::S::WTryingAgainSoon)) };
            text.draw(self.weather_place(w), Face::Text, 13.0, 600, 16.0, 30.0, 0.0, rc.w - 50.0, place_c)?;
            text.draw(t, Face::Text, 13.0, 400, rc.w / 2.0, rc.h / 2.0 + 6.0, 0.5, rc.w - 24.0, look.fg2)?;
            text.draw(t2, Face::Text, 12.0, 400, rc.w / 2.0, rc.h / 2.0 + 24.0, 0.5, rc.w - 24.0, look.fg3)?;
            return Ok(());
        };
        let p = 16.0;
        let place = self.weather_place(w);
        let today = wx.days.first();
        let hl = today.map(|d| (deg(d.max), deg(d.min)));
        let (code, day) = Self::sky_of(w, wx);
        let cond = condition(l, code);
        let illustrated = on(w, "effects", true) && look.bg != Bg::None;
        // A new forecast comes in: the now first, then the hours (or days) one after another.
        let t = if self.moves(w) { self.anim_t(w.id, "forecast") } else { 1.0 };
        let step = |delay: f32| ease_out(((t * IN_S - delay) / 0.4).clamp(0.0, 1.0));
        let whole = Rect::new(0.0, 0.0, rc.w, rc.h);
        if size_of(w) == "s" {
            text.draw(place, Face::Text, 13.0, 600, p, 27.0, 0.0, rc.w - 2.0 * p - 14.0, place_c)?;
            self.coming_in(dc, whole, step(0.0), 0.0, 8.0, || {
                if !illustrated {
                    self.weather_icon(dc, code, day, rc.w - p - 24.0, 64.0, 50.0, look)?;
                }
                let temp = deg(wx.temp);
                let width = rc.w - if illustrated { 68.0 } else { 77.0 };
                let size = 46.0 * (width / self.text_width(&temp, Face::Display, 46.0, 400).max(1.0)).min(1.0);
                text.draw(&temp, Face::Display, size, 400, p - 2.0, 92.0, 0.0, width + 1.0, look.fg)?;
                let available = rc.w - 2.0 * p;
                let size = self.condition_size(cond, 12.5, available);
                text.draw(cond, Face::Text, size, 500, p, 123.0, 0.0, available, look.fg)?;
                self.hi_lo(&text, &hl, p, 145.0, look)
            })?;
            return Ok(());
        }
        // Group the current readings together, leaving open sky on the right.
        text.draw(place, Face::Text, 13.0, 600, p, 26.0, 0.0, rc.w * 0.55, place_c)?;
        self.coming_in(dc, whole, step(0.0), 0.0, 8.0, || {
            let tw = text.draw(&deg(wx.temp), Face::Display, 42.0, 400, p - 2.0, 68.0, 0.0, 150.0, look.fg)?;
            let x = p + tw + 10.0;
            let available = (rc.w * 0.74 - x).max(1.0);
            let size = self.condition_size(cond, 13.0, available);
            text.draw(cond, Face::Text, size, 500, x, 48.0, 0.0, available, look.fg)?;
            self.hi_lo(&text, &hl, x, 66.0, look)?;
            if !illustrated {
                self.weather_icon(dc, code, day, rc.w - p - 21.0, 45.0, 42.0, look)?;
            }
            Ok(())
        })?;
        // The next hours (or days).
        let daily = w.opt("detail") == "daily" && size_of(w) != "l";
        let cols = 6;
        let cw = (rc.w - 2.0 * p) / cols as f32;
        let h24 = data::h24();
        for i in 0..cols {
            let cx = p + (i as f32 + 0.5) * cw;
            let e = step(0.12 + i as f32 * 0.07);
            if e <= 0.0 {
                continue;
            }
            let (label, code, day, t, t2) = if daily {
                let Some(d) = wx.days.get(i) else { break };
                let (y, mo, dd) = d.date;
                let n = data::Now { y, mo, d: dd, ..Default::default() };
                let lab = if i == 0 { deskboxes_i18n::t(l, deskboxes_i18n::S::WToday2).to_string() } else { data::day_name(n.weekday(), false) };
                (lab, d.code, true, deg(d.max), Some(deg(d.min)))
            } else {
                let Some(h) = wx.hours.get(i) else { break };
                let lab = if i == 0 {
                    deskboxes_i18n::t(l, deskboxes_i18n::S::WNow).to_string()
                } else if h24 {
                    format!("{:02}", h.h)
                } else {
                    format!("{}{}", if h.h % 12 == 0 { 12 } else { h.h % 12 }, if h.h < 12 { "a" } else { "p" })
                };
                (lab, h.code, h.day, deg(h.temp), None)
            };
            self.coming_in(dc, Rect::new(cx - cw / 2.0, 80.0, cw, 84.0), e, 0.0, 10.0, || {
                text.draw(&label, Face::Text, 12.0, 500, cx, 101.0, 0.5, cw, look.fg2)?;
                self.weather_icon(dc, code, day, cx, 121.0, 24.0, look)?;
                match &t2 {
                    Some(lo) => {
                        let a = self.text_width(&t, Face::Text, 13.0, 600);
                        let b = self.text_width(lo, Face::Text, 12.0, 400);
                        let k = ((cw - 3.0) / (a + 4.0 + b)).min(1.0);
                        let x = cx - (a + 4.0 + b) * k / 2.0;
                        text.draw(&t, Face::Text, 13.0 * k, 600, x, 148.0, 0.0, cw, look.fg)?;
                        text.draw(lo, Face::Text, 12.0 * k, 400, x + (a + 4.0) * k, 148.0, 0.0, cw, look.fg2)?;
                    }
                    None => {
                        text.draw(&t, Face::Text, 13.0, 600, cx, 148.0, 0.5, cw, look.fg)?;
                    }
                }
                Ok(())
            })?;
        }
        if size_of(w) != "l" {
            return Ok(());
        }
        // The next days: each one's picture, chance of rain and range on the week's scale.
        r::fill_rect(dc, r::rect(p, DAILY_TOP, rc.w - 2.0 * p, 1.0), alpha(look.line, step(0.3)))?;
        let days: Vec<&data::Day> = wx.days.iter().take(5).collect();
        let lo = days.iter().map(|d| d.min).fold(f32::MAX, f32::min);
        let hi = days.iter().map(|d| d.max).fold(f32::MIN, f32::max);
        let f = units(w) == "f";
        let c_of = |t: f32| if f { (t - 32.0) / 1.8 } else { t };
        let (bx0, bx1) = (p + 176.0, rc.w - p - 40.0);
        for (i, d) in days.iter().enumerate() {
            let y = 166.0 + i as f32 * 35.0;
            let e = step(0.4 + i as f32 * 0.07);
            if e <= 0.0 {
                continue;
            }
            self.coming_in(dc, Rect::new(0.0, y, rc.w, 35.0), e, 0.0, 8.0, || {
            let (yy, mo, dd) = d.date;
            let n = data::Now { y: yy, mo, d: dd, ..Default::default() };
            let name = if i == 0 { deskboxes_i18n::t(l, deskboxes_i18n::S::WToday2).to_string() } else { data::day_name(n.weekday(), false) };
            text.draw(&name, Face::Text, 13.0, 600, p, y + 21.0, 0.0, 70.0, look.fg)?;
            self.weather_icon(dc, d.code, true, p + 86.0, y + 16.0, 22.0, look)?;
            if d.rain >= 20.0 {
                let rc_ = if illustrated || (colors(w) && look.bg != Bg::None) { look.fg2 } else if look.light { rgba(0x00, 0x5F, 0xB8, 1.0) } else { rgba(0x7C, 0xC4, 0xFF, 1.0) };
                text.draw(&format!("{}%", d.rain.round()), Face::Small, 11.0, 600, p + 104.0, y + 20.0, 0.0, 40.0, rc_)?;
            }
            text.draw(&deg(d.min), Face::Text, 13.0, 400, bx0 - 10.0, y + 21.0, 1.0, 40.0, look.fg2)?;
            text.draw(&deg(d.max), Face::Text, 13.0, 600, rc.w - p, y + 21.0, 1.0, 40.0, look.fg)?;
            // The range bar.
            let by = y + 15.0;
            r::fill_round(dc, r::rect(bx0, by, bx1 - bx0, 5.0), 2.5, alpha(look.fg, 0.12))?;
            let span = (hi - lo).max(1.0);
            let (dmin, dmax) = (d.min.min(d.max), d.min.max(d.max));
            let a = bx0 + (dmin - lo) / span * (bx1 - bx0);
            let b = bx0 + (dmax - lo) / span * (bx1 - bx0);
            let b = b.max(a + 5.0);
            // (The bar grows out to its range as the row comes in.)
            let b = a + (b - a) * e;
            let br = Paint::linear(a, by, b, by, &[(0.0, temp_color(c_of(d.min))), (1.0, temp_color(c_of(d.max)))]);
            gfx::fill_round_b(dc, Rect::new(a, by, b - a, 5.0), 2.5, &br)?;
            Ok(())
            })?;
        }
        Ok(())
    }

    fn condition_size(&self, cond: &str, preferred: f32, available: f32) -> f32 {
        let width = self.text_width(cond, Face::Text, preferred, 500);
        (preferred * (available - 1.0) / width.max(1.0)).clamp(10.5, preferred)
    }

    /// Today's high and low, each after an arrow.
    fn hi_lo(&self, text: &type_style::WeatherText<'_>, hl: &Option<(String, String)>, x: f32, y: f32, look: &Look) -> r::R<()> {
        let Some((hi, lo)) = hl else { return Ok(()) };
        let (a, g) = (9.0, 2.0);
        let (wh, wl) = (self.text_width(hi, Face::Text, 12.0, 500), self.text_width(lo, Face::Text, 12.0, 500));
        let mut cx = x;
        for (glyph, t, tw) in [("\u{E74A}", hi, wh), ("\u{E74B}", lo, wl)] {
            self.glyph(text.dc, glyph, a, cx + a / 2.0, y - 4.5, look.fg2)?;
            text.draw(t, Face::Text, 12.0, 500, cx + a + g, y, 0.0, tw + 2.0, look.fg2)?;
            cx += a + g + tw + 10.0;
        }
        Ok(())
    }

    /// Compact forecast symbol, centered on (cx, cy).
    #[allow(clippy::too_many_arguments)]
    fn weather_icon(&self, dc: &Dc, code: u32, day: bool, cx: f32, cy: f32, s: f32, look: &Look) -> r::R<()> {
        let kind = sky(code);
        let f = &self.gpu.factory;
        let sh = self.shapes()?;
        let st = &sh.round;
        let sun = |dc: &Dc, x: f32, y: f32, k: f32| -> r::R<()> {
            for i in 0..8 {
                let (sn, cs) = (i as f32 * 45.0).to_radians().sin_cos();
                let (r0, r1) = (s * 0.3 * k, s * 0.42 * k);
                seg(dc, x + sn * r0, y - cs * r0, x + sn * r1, y - cs * r1, rgba(0xFF, 0xC1, 0x3B, 1.0), (s * 0.06 * k).max(1.2), st)?;
            }
            let br = Paint::radial(x, y, s * 0.22 * k, -s * 0.05 * k, -s * 0.05 * k, &[(0.0, rgba(0xFF, 0xE0, 0x7A, 1.0)), (1.0, rgba(0xFF, 0xAE, 0x1F, 1.0))]);
            fill_circle_b(dc, x, y, s * 0.22 * k, &br)
        };
        let moon = |dc: &Dc, x: f32, y: f32, k: f32| -> r::R<()> {
            let g = crescent(f, x, y, s * 0.27 * k, (0.42, -0.32))?;
            // (On light glass a golden moon: a pale one would not show.)
            let (a, b) = if look.light { (rgba(0xF7, 0xD3, 0x6B, 1.0), rgba(0xDB, 0xA1, 0x32, 1.0)) } else { (rgba(0xFA, 0xF6, 0xE4, 1.0), rgba(0xD6, 0xCF, 0xB0, 1.0)) };
            let br = Paint::linear(x - s * 0.2 * k, y - s * 0.25 * k, x + s * 0.2 * k, y + s * 0.25 * k, &[(0.0, a), (1.0, b)]);
            fill(dc, &g, &br)
        };
        // (A cloud's puffs and base as one shape: no seams where they overlap.)
        let cloud = |dc: &Dc, x: f32, y: f32, k: f32, dark: bool| -> r::R<()> {
            let u = s * k;
            let g = blob(f, &[(x - 0.17 * u, y + 0.04 * u, 0.16 * u), (x + 0.03 * u, y - 0.07 * u, 0.22 * u), (x + 0.21 * u, y + 0.06 * u, 0.14 * u)], &[(Rect::new(x - 0.33 * u, y + 0.03 * u, 0.68 * u, 0.17 * u), 0.085 * u)])?;
            let (a, b) = match (dark, look.light) {
                (true, _) => (rgba(0xE2, 0xEA, 0xF5, 1.0), rgba(0x8B, 0xA3, 0xBF, 1.0)),
                (false, true) => (rgba(0xFC, 0xFD, 0xFF, 1.0), rgba(0xC4, 0xCE, 0xDB, 1.0)),
                (false, false) => (rgba(0xFF, 0xFF, 0xFF, 1.0), rgba(0xD5, 0xDC, 0xE6, 1.0)),
            };
            let br = Paint::linear(x + 0.10 * u, y - 0.26 * u, x, y + 0.22 * u,
                &[(0.0, a), (0.46, gfx::mix(a, b, 0.22)), (1.0, b)]);
            // Outline behind the opaque fill so the overlapping lobes have no internal seams.
            if look.light {
                gfx::stroke_c(dc, &g, rgba(0x40, 0x50, 0x68, 0.32), 1.6, st)?;
            }
            fill(dc, &g, &br)?;
            Ok(())
        };
        let drops = |dc: &Dc, n: usize, snow: bool| -> r::R<()> {
            for i in 0..n {
                let x = cx + (i as f32 - (n - 1) as f32 * 0.5) * s * 0.16;
                let y = cy + s * 0.27;
                if snow {
                    let c = if look.light { rgba(0x45, 0x72, 0x9E, 1.0) } else { rgba(0xF4, 0xF8, 0xFF, 1.0) };
                    r::fill_round(dc, r::rect(x - s * 0.04, y - s * 0.02, s * 0.08, s * 0.08), s * 0.04, c)?;
                } else {
                    seg(dc, x + s * 0.03, y - s * 0.04, x - s * 0.03, y + s * 0.1, if look.light { rgba(0x19, 0x68, 0xB6, 1.0) } else { rgba(0x75, 0xCA, 0xFF, 1.0) }, (s * 0.055).max(1.2), st)?;
                }
            }
            Ok(())
        };
        match kind {
            Sky::Clear if day => sun(dc, cx, cy, 1.0),
            Sky::Clear => moon(dc, cx, cy, 1.0),
            Sky::Partly => {
                if day {
                    sun(dc, cx - s * 0.12, cy - s * 0.12, 0.78)?;
                } else {
                    moon(dc, cx - s * 0.1, cy - s * 0.14, 0.8)?;
                }
                cloud(dc, cx + s * 0.06, cy + s * 0.08, 0.82, false)
            }
            Sky::Cloudy => {
                cloud(dc, cx + s * 0.12, cy - s * 0.1, 0.7, true)?;
                cloud(dc, cx - s * 0.02, cy + s * 0.04, 0.95, false)
            }
            Sky::Fog => {
                cloud(dc, cx, cy - s * 0.08, 0.9, false)?;
                for (i, wd) in [(0, 0.5), (1, 0.38)] {
                    let y = cy + s * (0.24 + 0.11 * i as f32);
                    seg(dc, cx - s * wd / 2.0, y, cx + s * wd / 2.0, y, rgba(0xC9, 0xD1, 0xDB, 1.0), (s * 0.06).max(1.2), st)?;
                }
                Ok(())
            }
            Sky::Drizzle | Sky::Rain => {
                cloud(dc, cx, cy - s * 0.1, 0.95, kind == Sky::Rain)?;
                drops(dc, if kind == Sky::Rain { 3 } else { 2 }, false)
            }
            Sky::Snow => {
                cloud(dc, cx, cy - s * 0.1, 0.95, false)?;
                drops(dc, 3, true)
            }
            Sky::Storm => {
                cloud(dc, cx, cy - s * 0.12, 0.95, true)?;
                let u = s;
                let pts = [(cx + 0.02 * u, cy + 0.02 * u), (cx - 0.1 * u, cy + 0.24 * u), (cx - 0.01 * u, cy + 0.24 * u), (cx - 0.06 * u, cy + 0.42 * u), (cx + 0.12 * u, cy + 0.17 * u), (cx + 0.03 * u, cy + 0.17 * u), (cx + 0.09 * u, cy + 0.02 * u)];
                let g = polyline(f, &pts, true)?;
                gfx::fill_c(dc, &g, rgba(0xFF, 0xC8, 0x3D, 1.0))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_forecast_code_has_day_and_night_colors_and_both_labels() {
        for code in [0, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82, 85, 86, 95, 96, 97, 99] {
            for lang in [Lang::En, Lang::Pl] {
                assert!(!condition(lang, code).is_empty(), "{code}");
            }
            assert_ne!(scene::sky_colors(sky(code), true), scene::sky_colors(sky(code), false));
        }
    }
}
