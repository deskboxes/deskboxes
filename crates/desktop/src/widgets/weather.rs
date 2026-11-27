//! The weather: the place, the temperature large with its picture, what it is like and the
//! day's highs and lows; the next hours (medium) and the next days with their range of
//! temperatures (large). The pictures are drawn, not icons: a sun with rays, clouds as one
//! soft shape, rain, snow, lightning, fog. Optionally the card is the sky (day, night, cloud).

use super::gfx::{self, alpha, blob, crescent, fill, fill_circle_b, hash01, linear, polyline, radial, seg, Face};
use super::{bg_of, data, on, size_of, tr, Bg, Look, Part};
use crate::app::{ease_out, App};
use std::sync::OnceLock;
use std::time::Instant;
use deskboxes_core::{Rect, Widget};
use deskboxes_i18n::Lang;
use deskboxes_render::{self as r, rgba, Color, Dc};
use windows::core::Interface;

/// The weather's key (where and in what units) and its place, if it has one.
pub fn key_of(w: &Widget) -> Option<(String, f64, f64, bool)> {
    let lat: f64 = w.opt("lat").parse().ok()?;
    let lon: f64 = w.opt("lon").parse().ok()?;
    let f = units(w) == "f";
    Some((format!("{lat:.3},{lon:.3},{f}"), lat, lon, f))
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
        0 => tr(l, "Clear", "Bezchmurnie"),
        1 => tr(l, "Mostly clear", "Przeważnie bezchmurnie"),
        2 => tr(l, "Partly cloudy", "Częściowe zachmurzenie"),
        3 => tr(l, "Cloudy", "Pochmurno"),
        45 | 48 => tr(l, "Fog", "Mgła"),
        51 | 53 | 55 => tr(l, "Drizzle", "Mżawka"),
        56 | 57 => tr(l, "Freezing drizzle", "Marznąca mżawka"),
        61 => tr(l, "Light rain", "Słaby deszcz"),
        63 => tr(l, "Rain", "Deszcz"),
        65 => tr(l, "Heavy rain", "Ulewa"),
        66 | 67 => tr(l, "Freezing rain", "Marznący deszcz"),
        71 => tr(l, "Light snow", "Słaby śnieg"),
        73 => tr(l, "Snow", "Śnieg"),
        75 => tr(l, "Heavy snow", "Intensywny śnieg"),
        77 => tr(l, "Snow grains", "Krupa śnieżna"),
        80 | 81 => tr(l, "Showers", "Przelotne opady"),
        82 => tr(l, "Heavy showers", "Silne przelotne opady"),
        85 | 86 => tr(l, "Snow showers", "Przelotny śnieg"),
        95 => tr(l, "Thunderstorm", "Burza"),
        96 | 99 => tr(l, "Thunderstorm, hail", "Burza z gradem"),
        _ => "",
    }
}

fn deg(t: f32) -> String {
    let v = t.round() as i32;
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
    fn weather_of(&self, w: &Widget) -> (Option<&data::Weather>, Option<&str>, bool) {
        let Some((key, ..)) = key_of(w) else { return (None, None, false) };
        match self.wid.weather.get(&key) {
            Some(f) => (f.got.as_ref(), f.err.as_deref(), f.busy),
            None => (None, None, true),
        }
    }

    /// What the sky is (code, day). (A layout's "testSky" = "code,day" stands in, for trying
    /// each one's picture and effects in a test.)
    fn sky_of(w: &Widget, wx: &data::Weather) -> (u32, bool) {
        w.opt("testSky").split_once(',').and_then(|(c, d)| Some((c.parse().ok()?, d == "1"))).unwrap_or((wx.code, wx.day))
    }

    /// Whether the weather moves: its effects on, it on glass, a place chosen, motion allowed.
    pub(super) fn weather_lives(&self, w: &Widget) -> bool {
        w.kind == "weather" && bg_of(w) != Bg::None && on(w, "effects", true) && self.moves(w) && key_of(w).is_some()
    }

    /// The time the pictures move by, when they do.
    fn life(&self, w: &Widget) -> Option<f32> {
        (self.weather_lives(w) && !self.effects_paused()).then(fx_time)
    }

    /// Behind the weather, the weather itself: rain falling, snow drifting, lightning, stars
    /// twinkling (and now and then one shooting), the sun's glow, clouds and fog passing.
    pub(super) fn paint_weather_fx(&self, dc: &Dc, w: &Widget, at: Rect, rad: f32, look: &Look) -> r::R<()> {
        let (Some(wx), ..) = self.weather_of(w) else { return Ok(()) };
        let t = fx_time();
        let (code, day) = Self::sky_of(w, wx);
        let kind = sky(code);
        let light = look.light;
        let st = &self.shapes().round;
        gfx::round_clipped(dc, &self.gpu.factory, at, rad, || {
            // (How many: by the card's size, so a big one is not sparse nor a small one crowded.)
            let area = at.w * at.h / (344.0 * 164.0);
            let count = |n: f32| ((n * area).round() as u32).max(4);
            match kind {
                Sky::Clear | Sky::Partly if day => {
                    // The sun's warmth from the top corner, breathing slowly, its rays turning.
                    let k = 1.0 + 0.06 * (t * 0.7).sin();
                    let (gx, gy, gr) = (at.right() - at.w * 0.1, at.y + at.h * 0.02, at.h.max(at.w * 0.5) * 0.95 * k);
                    let a = if light { 0.26 } else { 0.34 };
                    let br = radial(dc, gx, gy, gr, 0.0, 0.0, &[(0.0, rgba(0xFF, 0xD2, 0x6A, a)), (0.4, rgba(0xFF, 0xB8, 0x48, a * 0.4)), (1.0, rgba(0xFF, 0xA0, 0x30, 0.0))])?;
                    fill_circle_b(dc, gx, gy, gr, &br);
                    let len = at.w.max(at.h) * 1.1;
                    for i in 0..5u32 {
                        let ang = (118.0 + i as f32 * 24.0 + 7.0 * (t * 0.11 + i as f32 * 1.3).sin()).to_radians();
                        let wid = (5.0 + 3.0 * hash01(i, 40)).to_radians();
                        let tip = |a: f32| (gx + a.cos() * len, gy + a.sin() * len);
                        let g = gfx::polyline(&self.gpu.factory, &[(gx, gy), tip(ang - wid), tip(ang + wid)], true)?;
                        let pulse = 0.5 + 0.5 * (t * 0.5 + i as f32 * 2.1).sin();
                        let (ex, ey) = tip(ang);
                        let ra = (if light { 0.07 } else { 0.09 }) * (0.5 + 0.5 * pulse);
                        let br = linear(dc, gx, gy, ex, ey, &[(0.0, rgba(0xFF, 0xE0, 0x90, ra)), (0.7, rgba(0xFF, 0xE0, 0x90, ra * 0.25)), (1.0, rgba(0xFF, 0xE0, 0x90, 0.0))])?;
                        fill(dc, &g.cast()?, &br);
                    }
                }
                Sky::Clear | Sky::Partly => {
                    // Stars, each twinkling at its own pace.
                    let c = if light { rgba(0xB8, 0x8A, 0x22, 1.0) } else { rgba(0xFF, 0xFC, 0xF0, 1.0) };
                    for i in 0..count(30.0) {
                        let x = at.x + hash01(i, 1) * at.w;
                        let y = at.y + hash01(i, 2) * at.h * 0.8;
                        let tw = 0.5 + 0.5 * (t * (0.8 + hash01(i, 3) * 1.6) + hash01(i, 4) * 6.3).sin();
                        let bright = hash01(i, 5) < 0.22;
                        let size = if bright { 1.3 + hash01(i, 26) * 0.5 } else { 0.7 + hash01(i, 26) * 0.6 };
                        if bright {
                            let br = radial(dc, x, y, size * 5.0, 0.0, 0.0, &[(0.0, alpha(c, 0.3 * tw)), (1.0, alpha(c, 0.0))])?;
                            fill_circle_b(dc, x, y, size * 5.0, &br);
                            // (At its brightest, a little cross of light.)
                            let s4 = size * (2.0 + 3.5 * tw * tw);
                            seg(dc, x - s4, y, x + s4, y, alpha(c, 0.55 * tw * tw), 0.8, st)?;
                            seg(dc, x, y - s4, x, y + s4, alpha(c, 0.55 * tw * tw), 0.8, st)?;
                        }
                        r::fill_round(dc, r::rect(x - size, y - size, size * 2.0, size * 2.0), size, alpha(c, 0.22 + 0.7 * tw * tw))?;
                    }
                    // Now and then (about one in three of each 12 s), a star shoots across.
                    let (n, ph) = ((t / 12.0) as u32, (t % 12.0) / 12.0 * 12.0);
                    if hash01(n, 6) < 0.34 && ph < 0.9 {
                        let e = ph / 0.9;
                        let (x0, y0) = (at.x + at.w * (0.25 + 0.5 * hash01(n, 7)), at.y + at.h * 0.08);
                        let (dx, dy) = (-at.w * 0.32, at.h * 0.32);
                        let (hx, hy) = (x0 + dx * e, y0 + dy * e);
                        let len = 0.35;
                        let (tx, ty) = (hx - dx * len * e.min(0.6), hy - dy * len * e.min(0.6));
                        let fade = (1.0 - e).min(e * 4.0).min(1.0);
                        let br = linear(dc, hx, hy, tx, ty, &[(0.0, alpha(c, 0.85 * fade)), (1.0, alpha(c, 0.0))])?;
                        let g = gfx::polyline(&self.gpu.factory, &[(hx, hy), (tx, ty)], false)?;
                        unsafe { dc.DrawGeometry(&g.cast::<windows::Win32::Graphics::Direct2D::ID2D1Geometry>()?, &br, 1.6, st) };
                    }
                }
                _ => {}
            }
            // Clouds passing, soft and slow.
            if matches!(kind, Sky::Partly | Sky::Cloudy | Sky::Rain | Sky::Drizzle | Sky::Storm | Sky::Snow) {
                let c = if light { rgba(0x5A, 0x6A, 0x80, 1.0) } else { rgba(0xFF, 0xFF, 0xFF, 1.0) };
                let a = match kind {
                    Sky::Partly => 0.07,
                    Sky::Storm => 0.05,
                    _ => 0.09,
                };
                for i in 0..3u32 {
                    let speed = 5.0 + hash01(i, 8) * 6.0;
                    let span = at.w + 260.0;
                    let x = at.x - 130.0 + (hash01(i, 9) * span + t * speed) % span;
                    let y = at.y + at.h * (0.1 + 0.35 * hash01(i, 10));
                    let rr = 70.0 + 40.0 * hash01(i, 11);
                    let br = radial(dc, x, y, rr, 0.0, 0.0, &[(0.0, alpha(c, a)), (0.6, alpha(c, a * 0.5)), (1.0, alpha(c, 0.0))])?;
                    gfx::scaled(dc, x, y, 1.7, 0.6, || {
                        fill_circle_b(dc, x, y, rr, &br);
                        Ok(())
                    })?;
                }
            }
            // Fog: bands drifting to and fro.
            if kind == Sky::Fog {
                let c = if light { rgba(0x70, 0x7C, 0x8C, 1.0) } else { rgba(0xE4, 0xEA, 0xF2, 1.0) };
                for i in 0..4u32 {
                    let y = at.y + at.h * (0.2 + 0.22 * i as f32);
                    let x = at.x + at.w * 0.5 + (t * (0.12 + 0.05 * i as f32) + i as f32 * 1.7).sin() * at.w * 0.3;
                    let rr = at.w * 0.45;
                    let br = radial(dc, x, y, rr, 0.0, 0.0, &[(0.0, alpha(c, 0.22)), (0.7, alpha(c, 0.08)), (1.0, alpha(c, 0.0))])?;
                    gfx::scaled(dc, x, y, 1.4, 0.16, || {
                        fill_circle_b(dc, x, y, rr, &br);
                        Ok(())
                    })?;
                }
            }
            // Rain, slanting a little; drizzle finer and slower.
            if matches!(kind, Sky::Rain | Sky::Drizzle | Sky::Storm) {
                let drizzle = kind == Sky::Drizzle;
                let c = if light { rgba(0x2E, 0x5C, 0x9A, 1.0) } else { rgba(0xD8, 0xE8, 0xFF, 1.0) };
                let n = count(if drizzle { 20.0 } else if kind == Sky::Storm { 46.0 } else { 38.0 });
                let slant = 0.2;
                for i in 0..n {
                    let speed = if drizzle { 150.0 } else { 420.0 } * (0.8 + 0.4 * hash01(i, 12));
                    let len = if drizzle { 7.0 } else { 12.0 + 10.0 * hash01(i, 13) };
                    let span = at.h + len + 20.0;
                    let y = at.y - len - 10.0 + (hash01(i, 14) * span + t * speed) % span;
                    let x = at.x + (hash01(i, 15) * (at.w + 40.0)) - (y - at.y) * slant;
                    let a = (if drizzle { 0.26 } else { 0.3 }) + 0.2 * hash01(i, 16);
                    seg(dc, x, y, x - len * slant, y + len, alpha(c, if light { a * 1.2 } else { a }), if drizzle { 1.0 } else { 1.3 }, st)?;
                }
            }
            // Snow, swaying as it falls.
            if kind == Sky::Snow {
                let c = if light { rgba(0x7A, 0xA6, 0xD8, 1.0) } else { rgba(0xFF, 0xFF, 0xFF, 1.0) };
                for i in 0..count(34.0) {
                    let near = hash01(i, 18);
                    let speed = 12.0 + 26.0 * near;
                    let size = 1.2 + 1.9 * near;
                    let span = at.h + 10.0;
                    let y = at.y - 5.0 + (hash01(i, 19) * span + t * speed) % span;
                    let x = at.x + hash01(i, 20) * at.w + (t * (0.6 + 0.5 * hash01(i, 21)) + hash01(i, 22) * 6.3).sin() * 7.0;
                    let a = 0.5 + 0.45 * hash01(i, 23);
                    r::fill_round(dc, r::rect(x - size, y - size, size * 2.0, size * 2.0), size, alpha(c, a))?;
                }
            }
            // Lightning: now and then (about one in two of each 6 s), the sky flashes twice.
            if kind == Sky::Storm {
                let (n, ph) = ((t / 6.0) as u32, t % 6.0);
                if hash01(n, 24) < 0.5 {
                    let at0 = 1.0 + 3.0 * hash01(n, 25);
                    let d = ph - at0;
                    let flash = |d: f32| if (0.0..0.5).contains(&d) { (1.0 - d / 0.5).powi(2) } else { 0.0 };
                    let k = flash(d).max(0.7 * flash(d - 0.16));
                    if k > 0.0 {
                        r::fill_rect(dc, r::rect(at.x, at.y, at.w, at.h), rgba(0xE8, 0xEE, 0xFF, 0.22 * k))?;
                    }
                }
            }
            Ok(())
        })
    }

    pub(super) fn weather_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if key_of(w).is_none() {
            return vec![(rc, Part::Setup)];
        }
        vec![]
    }

    /// The card as the sky: its color by what the weather is and whether it is day.
    pub(super) fn paint_sky(&self, dc: &Dc, w: &Widget, at: Rect, rad: f32) -> r::R<()> {
        let (Some(wx), ..) = self.weather_of(w) else { return Ok(()) };
        let (code, day) = Self::sky_of(w, wx);
        let (a, b) = match (sky(code), day) {
            (Sky::Clear | Sky::Partly, true) => ((0x2F, 0x7B, 0xD9), (0x6C, 0xB4, 0xF0)),
            (Sky::Clear | Sky::Partly, false) => ((0x0D, 0x1B, 0x3E), (0x2A, 0x3D, 0x6E)),
            (Sky::Storm, _) => ((0x2B, 0x30, 0x3B), (0x4A, 0x52, 0x63)),
            (Sky::Snow, true) => ((0x7E, 0x93, 0xAD), (0xB7, 0xC6, 0xD6)),
            (_, true) => ((0x58, 0x67, 0x7C), (0x8D, 0x9B, 0xAD)),
            (_, false) => ((0x1E, 0x25, 0x33), (0x3A, 0x44, 0x55)),
        };
        let br = linear(dc, at.x, at.y, at.x, at.bottom(), &[(0.0, rgba(a.0, a.1, a.2, 0.94)), (1.0, rgba(b.0, b.1, b.2, 0.94))])?;
        gfx::fill_round_b(dc, at, rad, &br);
        Ok(())
    }

    pub(super) fn paint_weather(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let (got, err, busy) = self.weather_of(w);
        if key_of(w).is_none() {
            self.glyph(dc, "\u{E707}", 26.0, rc.w / 2.0, rc.h / 2.0 - 14.0, look.fg2)?;
            self.text(dc, tr(l, "Choose a place", "Wybierz miejsce"), Face::Text, 14.0, 600, rc.w / 2.0, rc.h / 2.0 + 22.0, 0.5, rc.w - 24.0, look.fg)?;
            return Ok(());
        }
        let Some(wx) = got else {
            let (t, t2) = if busy && err.is_none() { (tr(l, "Getting the weather…", "Pobieranie pogody…"), "") } else { (tr(l, "Can't get the weather", "Nie można pobrać pogody"), tr(l, "Trying again soon", "Ponowna próba wkrótce")) };
            self.text(dc, w.opt("place"), Face::Text, 13.0, 600, 16.0, 30.0, 0.0, rc.w - 50.0, look.fg)?;
            self.text(dc, t, Face::Text, 13.0, 400, rc.w / 2.0, rc.h / 2.0 + 6.0, 0.5, rc.w - 24.0, look.fg2)?;
            self.text(dc, t2, Face::Text, 12.0, 400, rc.w / 2.0, rc.h / 2.0 + 24.0, 0.5, rc.w - 24.0, look.fg3)?;
            return Ok(());
        };
        let p = 16.0;
        let place = w.opt("place");
        let today = wx.days.first();
        let hl = today.map(|d| (deg(d.max), deg(d.min)));
        let (code, day) = Self::sky_of(w, wx);
        let cond = condition(l, code);
        let life = self.life(w);
        // A new forecast comes in: the now first, then the hours (or days) one after another.
        let t = if self.moves(w) { self.anim_t(w.id, "forecast") } else { 1.0 };
        let step = |delay: f32| ease_out(((t * IN_S - delay) / 0.4).clamp(0.0, 1.0));
        let whole = Rect::new(0.0, 0.0, rc.w, rc.h);
        if size_of(w) == "s" {
            self.text(dc, place, Face::Text, 13.0, 600, p, 27.0, 0.0, rc.w - 2.0 * p - 14.0, look.fg)?;
            self.coming_in(dc, whole, step(0.0), 0.0, 8.0, || {
                self.weather_icon(dc, code, day, rc.w - p - 24.0, 64.0, 50.0, look, life)?;
                self.text(dc, &deg(wx.temp), Face::Display, 46.0, 400, p - 2.0, 92.0, 0.0, rc.w - 70.0, look.fg)?;
                self.text(dc, cond, Face::Text, 12.5, 500, p, 123.0, 0.0, rc.w - 2.0 * p, look.fg)?;
                self.hi_lo(dc, &hl, p, 145.0, 0.0, look)
            })?;
            return Ok(());
        }
        // The top: the place and the temperature with its picture; what it is like on the right.
        // (Spaced evenly: 16 from the card's edges, as across.)
        self.text(dc, place, Face::Text, 13.0, 600, p, 26.0, 0.0, rc.w / 2.0, look.fg)?;
        self.coming_in(dc, whole, step(0.0), 0.0, 8.0, || {
            let tw = self.text(dc, &deg(wx.temp), Face::Display, 42.0, 400, p - 2.0, 68.0, 0.0, 150.0, look.fg)?;
            self.weather_icon(dc, code, day, p + tw + 24.0, 54.0, 38.0, look, life)?;
            let rx = rc.w - p;
            self.text(dc, cond, Face::Text, 13.0, 500, rx, 50.0, 1.0, rc.w / 2.0 - 30.0, look.fg)?;
            self.hi_lo(dc, &hl, rx, 68.0, 1.0, look)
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
                let lab = if i == 0 { tr(l, "Today", "Dziś").to_string() } else { data::day_name(n.weekday(), false) };
                (lab, d.code, true, deg(d.max), Some(deg(d.min)))
            } else {
                let Some(h) = wx.hours.get(i) else { break };
                let lab = if i == 0 {
                    tr(l, "Now", "Teraz").to_string()
                } else if h24 {
                    format!("{:02}", h.h)
                } else {
                    format!("{}{}", if h.h % 12 == 0 { 12 } else { h.h % 12 }, if h.h < 12 { "a" } else { "p" })
                };
                (lab, h.code, h.day, deg(h.temp), None)
            };
            self.coming_in(dc, Rect::new(cx - cw / 2.0, 80.0, cw, 84.0), e, 0.0, 10.0, || {
                self.text(dc, &label, Face::Text, 12.0, 500, cx, 101.0, 0.5, cw, look.fg2)?;
                self.weather_icon(dc, code, day, cx, 121.0, 24.0, look, None)?;
                match &t2 {
                    Some(lo) => {
                        let a = self.text_width(&t, Face::Text, 13.0, 600);
                        let b = self.text_width(lo, Face::Text, 12.0, 400);
                        let x = cx - (a + 4.0 + b) / 2.0;
                        self.text(dc, &t, Face::Text, 13.0, 600, x, 148.0, 0.0, cw, look.fg)?;
                        self.text(dc, lo, Face::Text, 12.0, 400, x + a + 4.0, 148.0, 0.0, cw, look.fg2)?;
                    }
                    None => {
                        self.text(dc, &t, Face::Text, 13.0, 600, cx, 148.0, 0.5, cw, look.fg)?;
                    }
                }
                Ok(())
            })?;
        }
        if size_of(w) != "l" {
            return Ok(());
        }
        // The next days: each one's picture, chance of rain and range on the week's scale.
        r::fill_rect(dc, r::rect(p, 163.0, rc.w - 2.0 * p, 1.0), alpha(look.line, step(0.3)))?;
        let days: Vec<&data::Day> = wx.days.iter().take(5).collect();
        let lo = days.iter().map(|d| d.min).fold(f32::MAX, f32::min);
        let hi = days.iter().map(|d| d.max).fold(f32::MIN, f32::max);
        let f = units(w) == "f";
        let c_of = |t: f32| if f { (t - 32.0) / 1.8 } else { t };
        let (bx0, bx1) = (p + 168.0, rc.w - p - 40.0);
        for (i, d) in days.iter().enumerate() {
            let y = 166.0 + i as f32 * 35.0;
            let e = step(0.4 + i as f32 * 0.07);
            if e <= 0.0 {
                continue;
            }
            self.coming_in(dc, Rect::new(0.0, y, rc.w, 35.0), e, 0.0, 8.0, || {
            let (yy, mo, dd) = d.date;
            let n = data::Now { y: yy, mo, d: dd, ..Default::default() };
            let name = if i == 0 { tr(l, "Today", "Dziś").to_string() } else { data::day_name(n.weekday(), false) };
            self.text(dc, &name, Face::Text, 13.0, 600, p, y + 21.0, 0.0, 70.0, look.fg)?;
            self.weather_icon(dc, d.code, true, p + 86.0, y + 16.0, 22.0, look, None)?;
            if d.rain >= 20.0 {
                let rc_ = if look.light { rgba(0x00, 0x5F, 0xB8, 1.0) } else { rgba(0x7C, 0xC4, 0xFF, 1.0) };
                self.text(dc, &format!("{}%", d.rain.round()), Face::Small, 11.0, 600, p + 104.0, y + 20.0, 0.0, 40.0, rc_)?;
            }
            self.text(dc, &deg(d.min), Face::Text, 13.0, 400, bx0 - 10.0, y + 21.0, 1.0, 40.0, look.fg2)?;
            self.text(dc, &deg(d.max), Face::Text, 13.0, 600, rc.w - p, y + 21.0, 1.0, 40.0, look.fg)?;
            // The range bar.
            let by = y + 15.0;
            r::fill_round(dc, r::rect(bx0, by, bx1 - bx0, 5.0), 2.5, alpha(look.fg, 0.12))?;
            let span = (hi - lo).max(1.0);
            let a = bx0 + (d.min - lo) / span * (bx1 - bx0);
            let b = bx0 + (d.max - lo) / span * (bx1 - bx0);
            let b = b.max(a + 5.0);
            // (The bar grows out to its range as the row comes in.)
            let b = a + (b - a) * e;
            let br = linear(dc, a, by, b, by, &[(0.0, temp_color(c_of(d.min))), (1.0, temp_color(c_of(d.max)))])?;
            gfx::fill_round_b(dc, Rect::new(a, by, b - a, 5.0), 2.5, &br);
            Ok(())
            })?;
        }
        Ok(())
    }

    /// Today's high and low, each after an arrow, from `x` (`align` 0) or to it (1).
    fn hi_lo(&self, dc: &Dc, hl: &Option<(String, String)>, x: f32, y: f32, align: f32, look: &Look) -> r::R<()> {
        let Some((hi, lo)) = hl else { return Ok(()) };
        let (a, g) = (9.0, 2.0);
        let (wh, wl) = (self.text_width(hi, Face::Text, 12.0, 500), self.text_width(lo, Face::Text, 12.0, 500));
        let total = a + g + wh + 10.0 + a + g + wl;
        let mut cx = x - total * align;
        for (glyph, t, tw) in [("\u{E74A}", hi, wh), ("\u{E74B}", lo, wl)] {
            self.glyph(dc, glyph, a, cx + a / 2.0, y - 4.5, look.fg2)?;
            self.text(dc, t, Face::Text, 12.0, 500, cx + a + g, y, 0.0, tw + 2.0, look.fg2)?;
            cx += a + g + tw + 10.0;
        }
        Ok(())
    }

    /// The picture of weather `code` (day or night) centered on (cx, cy), `s` across; with
    /// `life` (seconds), alive: the sun's rays turning, clouds bobbing, rain and snow falling.
    #[allow(clippy::too_many_arguments)]
    fn weather_icon(&self, dc: &Dc, code: u32, day: bool, cx: f32, cy: f32, s: f32, look: &Look, life: Option<f32>) -> r::R<()> {
        let kind = sky(code);
        let lt = life.unwrap_or(0.0);
        let alive = life.is_some();
        let bob = if alive { (lt * 1.1).sin() * s * 0.025 } else { 0.0 };
        let f = &self.gpu.factory;
        let sh = self.shapes();
        let st = &sh.round;
        let sun = |dc: &Dc, x: f32, y: f32, k: f32| -> r::R<()> {
            let (turn, grow) = if alive { (lt * 12.0, 1.0 + 0.05 * (lt * 1.6).sin()) } else { (0.0, 1.0) };
            for i in 0..8 {
                let (sn, cs) = (i as f32 * 45.0 + turn).to_radians().sin_cos();
                let (r0, r1) = (s * 0.3 * k, s * 0.42 * k * grow);
                seg(dc, x + sn * r0, y - cs * r0, x + sn * r1, y - cs * r1, rgba(0xFF, 0xC1, 0x3B, 1.0), (s * 0.06 * k).max(1.2), st)?;
            }
            let br = radial(dc, x, y, s * 0.22 * k, -s * 0.05 * k, -s * 0.05 * k, &[(0.0, rgba(0xFF, 0xE0, 0x7A, 1.0)), (1.0, rgba(0xFF, 0xAE, 0x1F, 1.0))])?;
            fill_circle_b(dc, x, y, s * 0.22 * k, &br);
            Ok(())
        };
        let moon = |dc: &Dc, x: f32, y: f32, k: f32| -> r::R<()> {
            let g = crescent(f, x, y, s * 0.27 * k, (0.42, -0.32))?;
            // (On light glass a golden moon: a pale one would not show.)
            let (a, b) = if look.light { (rgba(0xF7, 0xD3, 0x6B, 1.0), rgba(0xDB, 0xA1, 0x32, 1.0)) } else { (rgba(0xFA, 0xF6, 0xE4, 1.0), rgba(0xD6, 0xCF, 0xB0, 1.0)) };
            let br = linear(dc, x - s * 0.2 * k, y - s * 0.25 * k, x + s * 0.2 * k, y + s * 0.25 * k, &[(0.0, a), (1.0, b)])?;
            fill(dc, &g.cast()?, &br);
            Ok(())
        };
        // (A cloud's puffs and base as one shape: no seams where they overlap.)
        let cloud = |dc: &Dc, x: f32, y: f32, k: f32, dark: bool| -> r::R<()> {
            let y = y + bob;
            let u = s * k;
            let g = blob(f, &[(x - 0.17 * u, y + 0.04 * u, 0.16 * u), (x + 0.03 * u, y - 0.07 * u, 0.22 * u), (x + 0.21 * u, y + 0.06 * u, 0.14 * u)], &[(Rect::new(x - 0.33 * u, y + 0.03 * u, 0.68 * u, 0.17 * u), 0.085 * u)])?;
            let (a, b) = match (dark, look.light) {
                (true, _) => (rgba(0xB4, 0xBE, 0xCC, 1.0), rgba(0x7E, 0x8B, 0x9E, 1.0)),
                (false, true) => (rgba(0xFC, 0xFD, 0xFF, 1.0), rgba(0xC4, 0xCE, 0xDB, 1.0)),
                (false, false) => (rgba(0xFF, 0xFF, 0xFF, 1.0), rgba(0xD5, 0xDC, 0xE6, 1.0)),
            };
            let br = linear(dc, x, y - 0.3 * u, x, y + 0.2 * u, &[(0.0, a), (1.0, b)])?;
            let g: windows::Win32::Graphics::Direct2D::ID2D1Geometry = g.cast()?;
            fill(dc, &g, &br);
            // (On light glass a white cloud needs its edge.)
            if look.light {
                gfx::stroke_c(dc, &g, rgba(0x40, 0x50, 0x68, 0.22), 1.0, st)?;
            }
            Ok(())
        };
        let drops = |dc: &Dc, n: usize, snow: bool| -> r::R<()> {
            for i in 0..n {
                // (Alive: each falls from under the cloud and fades, one after another.)
                let (fall, a) = if alive {
                    let ph = (lt * if snow { 0.7 } else { 1.6 } + i as f32 * 0.37) % 1.0;
                    (ph * s * 0.16 - s * 0.05, (1.0 - ph).min(ph * 5.0).min(1.0))
                } else {
                    (0.0, 1.0)
                };
                let sway = if alive && snow { (lt * 2.0 + i as f32).sin() * s * 0.03 } else { 0.0 };
                let x = cx - s * 0.16 + i as f32 * s * 0.16 - if snow { 0.0 } else { fall * 0.3 } + sway;
                let y = cy + s * 0.27 + fall;
                if snow {
                    let c = if look.light { rgba(0x8C, 0xB8, 0xE8, a) } else { rgba(0xF4, 0xF8, 0xFF, a) };
                    r::fill_round(dc, r::rect(x - s * 0.04, y - s * 0.02, s * 0.08, s * 0.08), s * 0.04, c)?;
                } else {
                    seg(dc, x + s * 0.03, y - s * 0.04, x - s * 0.03, y + s * 0.1, rgba(0x4F, 0xA8, 0xFF, a), (s * 0.055).max(1.2), st)?;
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
                // (Alive: it flickers now and then.)
                let a = if alive && (lt % 3.0) < 0.3 { 0.35 + 0.65 * ((lt % 3.0) * 40.0).sin().abs() } else { 1.0 };
                gfx::fill_c(dc, &g.cast()?, rgba(0xFF, 0xC8, 0x3D, a))
            }
        }
    }
}
