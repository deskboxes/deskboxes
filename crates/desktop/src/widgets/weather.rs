//! Current conditions, hourly and daily forecasts, and their compact symbols.
//! Drawn as the card in Windows' own widget board (`card`, `art`), or over a sky that moves (`scene`, "Realistic").

pub(in crate::widgets) mod art;
pub(in crate::widgets) mod card;
mod scene;
mod set;
mod snow;
pub(super) use snow::SnowCache;
mod rain;
mod type_style;
pub(super) use type_style::GlassLetters;

use super::icons;
use super::gfx::{self, alpha, Face};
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

/// Which weathers have the realistic look where each is picked (option "look" = "each"), in `Sky`'s order.
pub(super) const REAL: [&str; 8] = ["lookClear", "lookPartly", "lookCloudy", "lookFog", "lookDrizzle", "lookRain", "lookSnow", "lookStorm"];

/// Whether weather `code` is shown as a realistic sky.
fn real_for(w: &Widget, code: u32) -> bool {
    match w.opt("look") {
        "real" => true,
        "each" => w.opt(REAL[sky(code) as usize]) == "real",
        _ => false,
    }
}

/// What a medium or large one shows besides now: "hours", "daily" or "details".
pub(super) fn detail(w: &Widget) -> &'static str {
    match w.opt("detail") {
        "details" => "details",
        "daily" => "daily",
        _ => "hours",
    }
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
    #[cfg(all(debug_assertions, feature = "settings-art"))]
    if let Some(t) = *ART_T.lock().unwrap() {
        return t as f32;
    }
    static T0: OnceLock<Instant> = OnceLock::new();
    (T0.get_or_init(Instant::now).elapsed().as_secs_f64() % 3600.0) as f32
}

/// That clock in the gallery's pictures (tools/art/gallery.py).
#[cfg(all(debug_assertions, feature = "settings-art"))]
pub(super) static ART_T: std::sync::Mutex<Option<f64>> = std::sync::Mutex::new(None);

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
/// Forecast symbols, in `Icon` order.
const ICONS: [&[u8]; 11] = [
    include_bytes!("../../../../res/weather/icons/clear-day.png"),
    include_bytes!("../../../../res/weather/icons/clear-night.png"),
    include_bytes!("../../../../res/weather/icons/mostly-day.png"),
    include_bytes!("../../../../res/weather/icons/partly-day.png"),
    include_bytes!("../../../../res/weather/icons/partly-night.png"),
    include_bytes!("../../../../res/weather/icons/cloudy.png"),
    include_bytes!("../../../../res/weather/icons/fog.png"),
    include_bytes!("../../../../res/weather/icons/showers-day.png"),
    include_bytes!("../../../../res/weather/icons/rain.png"),
    include_bytes!("../../../../res/weather/icons/snow.png"),
    include_bytes!("../../../../res/weather/icons/storm.png"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Icon { ClearDay, ClearNight, MostlyDay, PartlyDay, PartlyNight, Cloudy, Fog, ShowersDay, Rain, Snow, Storm }

/// The symbol for a WMO weather code, by day or night.
fn icon_of(code: u32, day: bool) -> Icon {
    match code {
        0 if day => Icon::ClearDay,
        0 => Icon::ClearNight,
        1 if day => Icon::MostlyDay,
        2 if day => Icon::PartlyDay,
        1 | 2 => Icon::PartlyNight,
        45 | 48 => Icon::Fog,
        51..=57 | 80..=82 if day => Icon::ShowersDay,
        51..=57 | 61..=67 | 80..=82 => Icon::Rain,
        71..=77 | 85 | 86 => Icon::Snow,
        95..=99 => Icon::Storm,
        _ => Icon::Cloudy,
    }
}

/// White clouds in blue-gray, as Windows' are on light: there white is not seen. What has a color keeps it.
fn on_light(bgra: &mut [u8]) {
    for p in bgra.chunks_exact_mut(4).filter(|p| p[3] > 0) {
        let (lo, hi) = (p[..3].iter().min().copied().unwrap_or(0), p[..3].iter().max().copied().unwrap_or(0));
        // (Premultiplied: against its own opacity.)
        let (pale, bright) = (1.0 - f32::from(hi - lo) / f32::from(hi.max(1)), f32::from(hi) / f32::from(p[3]));
        let k = ((pale - 0.6) / 0.25).clamp(0.0, 1.0) * ((bright - 0.55) / 0.25).clamp(0.0, 1.0);
        for (c, shade) in p.iter_mut().zip([0.87f32, 0.77, 0.68]) {
            *c = (f32::from(*c) * (1.0 + (shade - 1.0) * k)).round() as u8;
        }
    }
}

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

/// The room the drop before a chance of rain takes.
const RAIN_MARK: f32 = 8.5;

/// That drop's color.
fn rain_mark(look: &Look) -> Color {
    if look.light { rgba(0x00, 0x5F, 0xB8, 1.0) } else { rgba(0x7C, 0xC4, 0xFF, 1.0) }
}

/// The least chance of rain (%) worth a mention.
const RAIN_FROM: f32 = 20.0;

/// Where a wind from `d` degrees comes from.
fn compass(d: f32) -> &'static str {
    ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][((d.rem_euclid(360.0) + 22.5) / 45.0) as usize % 8]
}

/// Minutes after midnight on the user's clock.
pub(crate) fn clock_text(m: u32) -> String {
    let (h, m) = (m / 60, m % 60);
    if data::h24() {
        format!("{h}:{m:02}")
    } else {
        format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, data::am_pm(h >= 12))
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
        if source.is_empty() {
            // (MSN names the weather in a language: another language is asked for again.)
            source.push_str(self.lang.code());
        }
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

    /// Whether it is a realistic sky now (none known yet: as it will be where that does not depend on it).
    pub(super) fn weather_real(&self, w: &Widget) -> bool {
        self.weather_of(w).0.map_or(w.opt("look") == "real", |wx| real_for(w, Self::sky_of(w, wx).0))
    }

    pub(super) fn weather_has_scene(&self, w: &Widget) -> bool {
        self.weather_real(w) && bg_of(w) != Bg::None && (colors(w) || on(w, "effects", true)) && self.weather_of(w).0.is_some()
    }

    /// What the sky is (code, day). (A layout's "testSky" = "code,day" stands in, for trying
    /// each one's picture and effects in a test.)
    fn sky_of(w: &Widget, wx: &data::Weather) -> (u32, bool) {
        w.opt("testSky").split_once(',').and_then(|(c, d)| Some((c.parse().ok()?, d == "1"))).unwrap_or((wx.code, wx.day))
    }

    /// Whether the weather moves: its effects on, it on glass, a place chosen, motion allowed.
    pub(super) fn weather_lives(&self, w: &Widget) -> bool {
        w.kind == "weather" && bg_of(w) != Bg::None && self.moves(w) && self.weather_of(w).0.is_some()
            // (Microsoft's plays while it is pointed at. The effects are the realistic sky's.)
            && (self.weather_real(w) && on(w, "effects", true) || colors(w) && self.wid.hover.current.is_some_and(|(id, _)| id == w.id) && self.weather_art_moves(w))
    }

    /// Whether its weather needs every frame of the display (rain, snow, a storm falling).
    /// Calm skies (sun, stars, drifting clouds) move under a pixel a second: a few frames a
    /// second are enough, `CALM_MS` apart.
    pub(super) fn weather_rushes(&self, w: &Widget) -> bool {
        let Some(wx) = self.weather_of(w).0 else { return false };
        !self.weather_real(w) || matches!(sky(Self::sky_of(w, wx).0), Sky::Drizzle | Sky::Rain | Sky::Snow | Sky::Storm)
    }

    pub(super) fn weather_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if key_of(w).is_none() {
            return vec![(self.win_ask_places(rc, deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WChooseAPlace), self.widget_label("wOpenSettings")).3, Part::Setup)];
        }
        vec![]
    }

    pub(super) fn paint_weather(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let text = type_style::WeatherText::new(self, dc, w, look);
        let p = 16.0;
        let draw_place = |baseline: f32, max_w: f32| -> r::R<()> {
            let place = w.opt("place");
            let (visible, masked) = self.privacy_opacity(self.settings.privacy.place);
            if masked > 0.0 && !place.is_empty() {
                let bar = crate::draw::private_bar(p, baseline - 5.0, place.chars().count(), max_w);
                crate::draw::paint_private_bar(dc, bar, look.fg, masked)?;
            }
            if visible > 0.0 {
                text.draw(place, Face::Text, 14.0, 600, p, baseline, 0.0, max_w, alpha(look.fg, visible))?;
            }
            Ok(())
        };
        let (got, err, busy) = self.weather_of(w);
        if key_of(w).is_none() {
            return self.win_ask(dc, rc, &icons::LOCATION, deskboxes_i18n::t(l, deskboxes_i18n::S::WChooseAPlace), self.widget_label("wOpenSettings"), self.widget_hot(w.id, Part::Setup), look);
        }
        let Some(wx) = got else {
            let (t, t2) = if busy && err.is_none() { (deskboxes_i18n::t(l, deskboxes_i18n::S::WGettingTheWeather), "") } else { (deskboxes_i18n::t(l, deskboxes_i18n::S::WCanTGetTheWeather), deskboxes_i18n::t(l, deskboxes_i18n::S::WTryingAgainSoon)) };
            if !self.weather_real(w) {
                self.weather_header(dc, w, rc, look)?;
                return self.win_empty(dc, Rect::new(0.0, super::win::HEADER, rc.w, rc.h - super::win::HEADER), &icons::NONE, t, t2, look);
            }
            draw_place(30.0, rc.w - 50.0)?;
            text.draw(t, Face::Text, 14.0, 400, rc.w / 2.0, rc.h / 2.0 + 6.0, 0.5, rc.w - 24.0, look.fg2)?;
            text.draw(t2, Face::Text, 12.0, 400, rc.w / 2.0, rc.h / 2.0 + 24.0, 0.5, rc.w - 24.0, look.fg2)?;
            return Ok(());
        };
        if !real_for(w, Self::sky_of(w, wx).0) {
            return self.paint_weather_card(dc, w, rc, wx, look);
        }
        let today = wx.days.first();
        let hl = today.map(|d| (deg(d.max), deg(d.min)));
        let (code, day) = Self::sky_of(w, wx);
        // (As the source calls it: the taskbar's own words.)
        let cond = if wx.text.is_empty() || !w.opt("testSky").is_empty() { condition(l, code) } else { wx.text.as_str() };
        let illustrated = on(w, "effects", true) && look.bg != Bg::None;
        // A new forecast comes in: the now first, then the hours (or days) one after another.
        let t = if self.moves(w) { self.anim_t(w.id, "forecast") } else { 1.0 };
        let step = |delay: f32| ease_out(((t * IN_S - delay) / 0.4).clamp(0.0, 1.0));
        let whole = Rect::new(0.0, 0.0, rc.w, rc.h);
        if size_of(w) == "s" {
            draw_place(27.0, rc.w - 2.0 * p - 14.0)?;
            self.coming_in(dc, whole, step(0.0), 0.0, 8.0, || {
                if !illustrated {
                    self.weather_icon(dc, code, day, rc.w - p - 24.0, 64.0, 50.0, look)?;
                }
                let temp = deg(wx.temp);
                let width = rc.w - if illustrated { 68.0 } else { 77.0 };
                let size = 46.0 * (width / self.text_width(&temp, Face::Display, 46.0, 400).max(1.0)).min(1.0);
                text.draw(&temp, Face::Display, size, 400, p - 2.0, 92.0, 0.0, width + 1.0, look.fg)?;
                let available = rc.w - 2.0 * p;
                let size = self.condition_size(cond, 14.0, available);
                text.draw(cond, Face::Text, size, 400, p, 123.0, 0.0, available, look.fg)?;
                self.hi_lo(&text, &hl, p, 145.0, look)
            })?;
            return Ok(());
        }
        // Group the current readings together, leaving open sky on the right.
        draw_place(26.0, rc.w * 0.55)?;
        self.coming_in(dc, whole, step(0.0), 0.0, 8.0, || {
            let tw = text.draw(&deg(wx.temp), Face::Display, 42.0, 400, p - 2.0, 68.0, 0.0, 150.0, look.fg)?;
            let x = p + tw + 10.0;
            let available = (rc.w * 0.74 - x).max(1.0);
            let size = self.condition_size(cond, 14.0, available);
            text.draw(cond, Face::Text, size, 400, x, 48.0, 0.0, available, look.fg)?;
            self.hi_lo(&text, &hl, x, 66.0, look)?;
            if !illustrated {
                self.weather_icon(dc, code, day, rc.w - p - 21.0, 45.0, 42.0, look)?;
            }
            Ok(())
        })?;
        // The next hours (or days, or the rest about now).
        let facts = if w.opt("detail") == "details" { self.weather_facts(w, &wx.more) } else { vec![] };
        for (i, (label, value)) in facts.iter().enumerate() {
            let cw = (rc.w - 2.0 * p) / 3.0;
            let (x, y) = (p + (i % 3) as f32 * cw, 98.0 + (i / 3) as f32 * 36.0);
            self.coming_in(dc, Rect::new(x, y - 14.0, cw, 34.0), step(0.12 + i as f32 * 0.07), 0.0, 10.0, || {
                text.draw(label, Face::Text, 12.0, 400, x, y, 0.0, cw - 8.0, look.fg2)?;
                text.draw(value, Face::Text, 14.0, 400, x, y + 17.0, 0.0, cw - 8.0, look.fg).map(|_| ())
            })?;
        }
        let daily = w.opt("detail") == "daily" && size_of(w) != "l";
        let cols = if facts.is_empty() { 6 } else { 0 };
        // (A chance of rain worth saying in one of the hours: every temperature moves up for it.)
        let wet = !daily && wx.hours.iter().take(cols).any(|h| h.rain >= RAIN_FROM);
        let (icon_y, temp_y) = if wet { (118.0, 143.0) } else { (121.0, 148.0) };
        let cw = (rc.w - 2.0 * p) / 6.0;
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
                } else {
                    card::hour_label(h.h)
                };
                (lab, h.code, h.day, deg(h.temp), None)
            };
            self.coming_in(dc, Rect::new(cx - cw / 2.0, 80.0, cw, 84.0), e, 0.0, 10.0, || {
                text.draw(&label, Face::Text, 12.0, 400, cx, 101.0, 0.5, cw, look.fg2)?;
                self.weather_icon(dc, code, day, cx, icon_y, 24.0, look)?;
                match &t2 {
                    Some(lo) => {
                        let a = self.text_width(&t, Face::Text, 14.0, 400);
                        let b = self.text_width(lo, Face::Text, 12.0, 400);
                        let k = ((cw - 3.0) / (a + 4.0 + b)).min(1.0);
                        let x = cx - (a + 4.0 + b) * k / 2.0;
                        text.draw(&t, Face::Text, 14.0 * k, 400, x, 148.0, 0.0, cw, look.fg)?;
                        text.draw(lo, Face::Text, 12.0 * k, 400, x + (a + 4.0) * k, 148.0, 0.0, cw, look.fg2)?;
                    }
                    None => {
                        text.draw(&t, Face::Text, 14.0, 400, cx, temp_y, 0.5, cw, look.fg)?;
                        if let Some(h) = wx.hours.get(i).filter(|h| wet && h.rain >= RAIN_FROM) {
                            // (A drop before it says what it is; the two in the middle.)
                            let s = format!("{}%", h.rain.round());
                            let x = cx - (self.text_width(&s, Face::Small, 12.0, 400) + RAIN_MARK) / 2.0;
                            gfx::raindrop(dc, &self.gpu.factory, x + 3.0, 152.0, rain_mark(look))?;
                            text.draw(&s, Face::Small, 12.0, 400, x + RAIN_MARK, 155.5, 0.0, cw, self.rain_ink(w, look))?;
                        }
                    }
                }
                Ok(())
            })?;
        }
        if size_of(w) != "l" {
            return Ok(());
        }
        // The next days: each one's picture, chance of rain and range on the week's scale.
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
            text.draw(&name, Face::Text, 14.0, 400, p, y + 21.0, 0.0, 70.0, look.fg)?;
            self.weather_icon(dc, d.code, true, p + 86.0, y + 16.0, 22.0, look)?;
            if d.rain >= RAIN_FROM {
                gfx::raindrop(dc, &self.gpu.factory, p + 103.5, y + 16.2, rain_mark(look))?;
                text.draw(&format!("{}%", d.rain.round()), Face::Small, 12.0, 400, p + 100.5 + RAIN_MARK, y + 20.0, 0.0, 36.0, self.rain_ink(w, look))?;
            }
            text.draw(&deg(d.min), Face::Text, 14.0, 400, bx0 - 10.0, y + 21.0, 1.0, 40.0, look.fg2)?;
            text.draw(&deg(d.max), Face::Text, 14.0, 400, rc.w - p, y + 21.0, 1.0, 40.0, look.fg)?;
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

    /// A chance of rain: blue, but on a colored sky as the other quiet text.
    fn rain_ink(&self, w: &Widget, look: &Look) -> Color {
        if self.weather_real(w) && look.bg != Bg::None && (on(w, "effects", true) || colors(w)) {
            look.fg2
        } else if look.light {
            rgba(0x00, 0x5F, 0xB8, 1.0)
        } else {
            rgba(0x7C, 0xC4, 0xFF, 1.0)
        }
    }

    /// What the source says about now besides the temperature: (what, how much), six at most.
    fn weather_facts(&self, w: &Widget, m: &data::Details) -> Vec<(&'static str, String)> {
        let speed = if units(w) == "f" { "mph" } else { "km/h" };
        let wind = m.wind.map(|v| match m.wind_from {
            Some(d) if v >= 0.5 => format!("{} {speed} {}", v.round(), compass(d)),
            _ => format!("{} {speed}", v.round()),
        });
        [
            ("wFeels", m.feels.map(deg)),
            ("wHumidity", m.humidity.map(|h| format!("{}%", h.round()))),
            ("wWind", wind),
            ("wUv", m.uv.map(|u| u.round().to_string())),
            ("wSunrise", m.sunrise.map(clock_text)),
            ("wSunset", m.sunset.map(clock_text)),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some((self.widget_label(k), v?)))
        .collect()
    }

    fn condition_size(&self, cond: &str, preferred: f32, available: f32) -> f32 {
        let width = self.text_width(cond, Face::Text, preferred, 400);
        (preferred * (available - 1.0) / width.max(1.0)).clamp(12.0, preferred)
    }

    /// Today's high and low, each after an arrow.
    fn hi_lo(&self, text: &type_style::WeatherText<'_>, hl: &Option<(String, String)>, x: f32, y: f32, look: &Look) -> r::R<()> {
        let Some((hi, lo)) = hl else { return Ok(()) };
        let (a, g) = (9.0, 2.0);
        let (wh, wl) = (self.text_width(hi, Face::Text, 12.0, 400), self.text_width(lo, Face::Text, 12.0, 400));
        let mut cx = x;
        for (glyph, t, tw) in [("\u{E74A}", hi, wh), ("\u{E74B}", lo, wl)] {
            self.glyph(text.dc, glyph, a, cx + a / 2.0, y - 4.5, look.fg2)?;
            text.draw(t, Face::Text, 12.0, 400, cx + a + g, y, 0.0, tw + 2.0, look.fg2)?;
            cx += a + g + tw + 10.0;
        }
        Ok(())
    }

    /// Compact forecast symbol, centered on (cx, cy), about `s` across: Meteocons
    /// (res/weather/icons, tools/art/meteocons.py); on light its clouds are shaded (`on_light`).
    #[allow(clippy::too_many_arguments)]
    fn weather_icon(&self, dc: &Dc, code: u32, day: bool, cx: f32, cy: f32, s: f32, look: &Look) -> r::R<()> {
        let kind = icon_of(code, day);
        // (The pictures fill their square; the drawn symbols they replace filled about 85 %.)
        let s = s * 0.9;
        let px = (s * self.scale).round().clamp(8.0, 512.0) as u32;
        let mut cache = self.wid.weather_icons.borrow_mut();
        let key = (kind as u8 | if look.light { 0x80 } else { 0 }, px);
        let b = match cache.get(&key) {
            Some(b) => b.clone(),
            None => {
                let mut image = data::decode_bytes(ICONS[kind as usize], (px, px))?;
                if look.light {
                    on_light(&mut image.bgra);
                }
                let b = self.gpu.bitmap(&image)?;
                cache.insert(key, b.clone());
                b
            }
        };
        r::draw_bitmap(dc, &b, r::rect(cx - s / 2.0, cy - s / 2.0, s, s), 1.0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_place_fits_the_label_even_for_long_city_names() {
        let line = crate::draw::private_bar(16.0, 22.0, 70, 118.0);
        assert_eq!((line.x, line.y, line.w, line.h), (16.0, 19.0, 118.0, 6.0));
        assert_eq!(crate::draw::private_bar(16.0, 22.0, 1, 118.0).w, 14.0);
    }

    #[test]
    fn clouds_are_shaded_on_light_and_the_sun_is_not() {
        // (White, half see-through white, the sun, a dark raindrop.)
        let mut px = [255, 255, 255, 255, 128, 128, 128, 128, 20, 180, 250, 255, 120, 60, 20, 255];
        on_light(&mut px);
        assert_eq!((&px[..3], px[3]), (&[222, 196, 173][..], 255));
        assert!(px[4] < 128 && px[7] == 128);
        assert_eq!(&px[8..], &[20, 180, 250, 255, 120, 60, 20, 255]);
    }

    #[test]
    fn each_weather_can_have_its_own_look() {
        let w = |o: &[(&str, &str)]| Widget { kind: "weather".into(), opts: o.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() };
        let codes = [0, 2, 3, 45, 51, 61, 71, 95];
        assert!(codes.iter().all(|c| !real_for(&w(&[]), *c) && real_for(&w(&[("look", "real")]), *c)));
        for (i, key) in REAL.iter().enumerate() {
            let one = w(&[("look", "each"), (key, "real")]);
            assert!(codes.iter().enumerate().all(|(j, c)| real_for(&one, *c) == (i == j)), "{key}");
            // (Picked, but not asked for.)
            assert!(!real_for(&w(&[(key, "real")]), codes[i]));
        }
        assert_eq!((detail(&w(&[])), detail(&w(&[("detail", "daily")])), detail(&w(&[("detail", "details")]))), ("hours", "daily", "details"));
    }

    #[test]
    fn winds_have_their_names() {
        for (d, n) in [(0.0, "N"), (22.0, "N"), (23.0, "NE"), (180.0, "S"), (256.0, "W"), (338.0, "N"), (360.0, "N"), (-45.0, "NW")] {
            assert_eq!(compass(d), n, "{d}");
        }
    }

    #[test]
    fn every_forecast_code_has_day_and_night_colors_and_both_labels() {
        for code in [0, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82, 85, 86, 95, 96, 97, 99] {
            for lang in [Lang::En, Lang::Pl] {
                assert!(!condition(lang, code).is_empty(), "{code}");
            }
            assert_ne!(scene::sky_colors(sky(code), true), scene::sky_colors(sky(code), false));
            // A symbol for every code; the sun only by day, the moon only by night.
            let (d, n) = (icon_of(code, true), icon_of(code, false));
            assert!(!matches!(n, Icon::ClearDay | Icon::MostlyDay | Icon::PartlyDay | Icon::ShowersDay), "{code}");
            assert!(!matches!(d, Icon::ClearNight | Icon::PartlyNight), "{code}");
        }
    }
}
