use super::{data, fx_time, gfx, on, size_of, sky, App, Color, Dc, Look, Paint, Rect, Sky, Widget, DAILY_TOP};
use deskboxes_render::{self as r, rgba, Bitmap, Shape};
use gfx::{alpha, hash01, rf};

const CUMULUS: &[u8] = include_bytes!("../../../../../res/weather/cumulus.png");
const RAIN_BANK: &[u8] = include_bytes!("../../../../../res/weather/rain-bank.png");
const OVERCAST: &[u8] = include_bytes!("../../../../../res/weather/overcast.jpg");
// NASA Scientific Visualization Studio, Moon Phase and Libration (SVS 5587).
// The gibbous Moon is an illustration of the night scene.
const MOON: &[u8] = include_bytes!("../../../../../res/weather/moon.png");

#[derive(Clone, Copy)]
enum Clouds {
    Cumulus,
    RainBank,
    Overcast,
}

/// Grade clouds for daylight or moonlight, pale gray for a
/// dark pane, or slate for a light one (a white cloud on white glass would not show).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Shade {
    Sky,
    Pale,
    Slate,
}

impl Shade {
    pub(super) fn index(self, day: bool) -> usize {
        match self {
            Self::Sky => usize::from(day),
            Self::Pale => 2,
            Self::Slate => 3,
        }
    }
}

pub(super) fn rgb(hex: u32) -> Color {
    rgba((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 1.0)
}

pub(super) fn pixel(c: Color, opacity: f32) -> [u8; 4] {
    let a = 255.0 * opacity.clamp(0.0, 1.0);
    [c.b * a, c.g * a, c.r * a, a].map(|v| v.round() as u8)
}

pub(super) fn sky_colors(kind: Sky, day: bool) -> [Color; 3] {
    let colors = match (kind, day) {
        (Sky::Clear | Sky::Partly, true) => [0x07549e, 0x379eef, 0x9bd6f9],
        (Sky::Clear | Sky::Partly, false) => [0x080e2a, 0x244580, 0x876dab],
        (Sky::Snow, true) => [0x204566, 0x688dad, 0xa2c8e5],
        (Sky::Fog, true) => [0x53728b, 0xc3d2db, 0x7d919e],
        (Sky::Cloudy, true) => [0x425974, 0x8097aa, 0xc4c9c4],
        (Sky::Storm, true) => [0x242b43, 0x536279, 0x92979e],
        (Sky::Drizzle, true) => [0x365263, 0x80999e, 0x628293],
        (Sky::Rain, true) => [0x133756, 0x386484, 0x42596e],
        (Sky::Snow, false) => [0x101e3c, 0x38587a, 0x192f52],
        (Sky::Fog, false) => [0x283246, 0x465971, 0x75818f],
        (Sky::Storm, false) => [0x10102a, 0x303052, 0x42456a],
        (Sky::Cloudy, false) => [0x19213e, 0x3c517a, 0x5b6989],
        (_, false) => [0x081831, 0x203c59, 0x406078],
    };
    colors.map(rgb)
}

fn luminance(c: Color) -> f32 {
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

/// Keep the sky's hue in the reading area. Solve against the worst possible
/// highlight or shadow, including the slightly translucent secondary labels.
fn text_backing(fg: Color, tint: Color, secondary: f32) -> Color {
    let l = luminance(fg);
    let dark_text = 1.05 / (l + 0.05) > (l + 0.05) / 0.05;
    let (paper, extreme) = if dark_text { (rgb(0xffffff), rgb(0)) } else { (rgb(0), rgb(0xffffff)) };
    let contrast = |bg: Color| {
        let a = luminance(gfx::mix(bg, fg, secondary));
        let b = luminance(bg);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    let mut ink = gfx::mix(paper, tint, if dark_text { 0.64 } else { 0.58 });
    if contrast(ink) < 4.62 {
        ink = paper;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..9 {
        let mid = (lo + hi) * 0.5;
        if contrast(gfx::mix(extreme, ink, mid)) >= 4.62 {
            hi = mid
        } else {
            lo = mid
        }
    }
    alpha(ink, hi)
}

fn smooth(x: f32) -> f32 {
    let v = x.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

/// Keep exposure fixed while clouds and precipitation cross the readings.
/// The only unprotected space is the open sky beyond the actual text.
fn exposure_mask(ink: Color, w: u32, h: u32, right: f32) -> deskboxes_core::snapshot::IconImage {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    let small = w < 200;
    // Taper toward the light in two dimensions. Bound the clear opening by
    // the nearest label, even with a long place name or negative temperature.
    let center = if small { 139.0 } else { 288.0 };
    let feather = (center - right).clamp(if small { 32.0 } else { 53.0 }, if small { 70.0 } else { 145.0 });
    for row in 0..h {
        let y = row as f32;
        let dy = (y - if small { 42.0 } else { 16.0 }) / if small { 66.0 } else { 71.0 };
        for col in 0..w {
            let x = col as f32;
            let dx = ((right + feather - x) / feather).max(0.0);
            let protection = smooth(((dx * dx + dy * dy).sqrt() - 0.23) / 0.77);
            // A fixed subpixel of noise breaks up gradient bands without shimmering.
            let noise = hash01(row * w + col, 17) / 255.0;
            bgra.extend(pixel(ink, (ink.a + noise) * protection));
        }
    }
    deskboxes_core::snapshot::IconImage { w, h, bgra }
}

pub(super) fn wind(t: f32) -> f32 {
    (t * 0.39).sin() + 0.46 * (t * 0.83 + 0.7).sin()
}

/// A shower passes in waves. Steady precipitation has no abrupt density changes.
pub(super) fn shower(code: u32, t: f32) -> f32 {
    if matches!(code, 80..=82 | 85 | 86) {
        0.80 + 0.15 * (t * 0.32 + 0.7).sin() + 0.03 * wind(t)
    } else {
        1.0
    }
}

pub(super) fn glow(dc: &Dc, x: f32, y: f32, radius: f32, c: Color) -> r::R<()> {
    let brush = Paint::radial(x, y, radius, 0.0, 0.0, &[(0.0, c), (0.32, alpha(c, 0.37)), (1.0, alpha(c, 0.0))]);
    gfx::fill_circle_b(dc, x, y, radius, &brush)
}

impl App {
    pub(in crate::widgets) fn weather_pane(&self, w: &Widget) -> Color {
        self.weather_of(w).0.map_or(rgb(0x282e36), |wx| {
            let (code, day) = Self::sky_of(w, wx);
            gfx::mix(sky_colors(sky(code), day)[0], rgb(0), 0.35)
        })
    }

    fn protect_readings(&self, dc: &Dc, w: &Widget, at: Rect, look: &Look, wx: &data::Weather, tint: Color) -> r::R<()> {
        use gfx::Face;
        use std::hash::{DefaultHasher, Hash, Hasher};
        // One static mask per widget. No per-frame layout, readback or
        // changes to the light as particles pass over the forecast.
        let mut key = DefaultHasher::new();
        let code = Self::sky_of(w, wx).0;
        let size = size_of(w);
        (size, w.opt("place"), w.opt("font"), self.lang as u8, code, wx.temp.to_bits()).hash(&mut key);
        wx.days.first().map(|d| (d.max.to_bits(), d.min.to_bits())).hash(&mut key);
        for c in [look.fg, look.fg2, tint] {
            [c.r, c.g, c.b, c.a].map(f32::to_bits).hash(&mut key);
        }
        let key = key.finish();
        let mut cache = self.wid.weather_exposure.borrow_mut();
        if let Some((_, image)) = cache.get(&w.id).filter(|(k, _)| *k == key) {
            r::draw_bitmap(dc, image, rf(at), 1.0);
            return Ok(());
        }
        let small = size == "s";
        let (width, height) = super::super::dims(w);
        let place = self.text_width(w.opt("place"), Face::Text, 14.0, 600);
        let temp = self.text_width(&super::deg(wx.temp), Face::Display, if small { 46.0 } else { 42.0 }, 400);
        let right = if small {
            (16.0 + temp.min(96.0)).max(16.0 + place.min(118.0))
        } else {
            let cond = super::condition(self.lang, code);
            let mut extent = self.text_width(cond, Face::Text, 14.0, 400).min(width * 0.74 - 26.0 - temp);
            if let Some(d) = wx.days.first() {
                let digits = |v| self.text_width(&super::deg(v), Face::Text, 12.0, 400);
                extent = extent.max(32.0 + digits(d.max) + digits(d.min));
            }
            (26.0 + temp + extent).max(16.0 + place.min(width * 0.55))
        };
        let mut ink = text_backing(look.fg, tint, look.fg2.a);
        // (A text color of the user's own can be one no sky is dark or bright enough for: it stays a sky.)
        if !w.opt("text").is_empty() {
            let paper = if luminance(ink) > 0.5 { rgb(0xffffff) } else { rgb(0) };
            ink = alpha(gfx::mix(paper, tint, 0.3), ink.a.min(0.8));
        }
        let image = exposure_mask(ink, width as u32, height as u32, right.ceil() + 3.0);
        let mask = self.gpu.bitmap(&image)?;
        r::draw_bitmap(dc, &mask, rf(at), 1.0);
        cache.insert(w.id, (key, mask));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn celestial_light(&self, dc: &Dc, at: Rect, small: bool, day: bool, cover: f32, t: f32, shade: Shade) -> r::R<()> {
        let x = at.x + at.w * if small { 0.85 } else { 0.83 };
        let y = at.y + if small { 49.0 } else { 36.0 };
        let strength = 1.0 - 0.76 * cover;
        if day {
            let sun = rgb(if shade == Shade::Slate { 0xffb13a } else { 0xffedc4 });
            if shade == Shade::Sky {
                glow(dc, x, y, 162.0, alpha(sun, 0.34 - 0.10 * cover))?;
            }
            glow(dc, x, y, 75.0, alpha(sun, 0.56 * strength))?;
            glow(dc, x, y, 31.0, alpha(rgb(0xfff6df), 0.72 * strength))?;
            let core = Paint::radial(x, y, 15.0, 0.0, 0.0, &[
                (0.0, alpha(rgb(0xffffff), strength)),
                (0.41, alpha(rgb(0xfffffa), strength)),
                (0.50, alpha(rgb(0xfff9e9), strength * 0.92)),
                (0.65, alpha(sun, strength * 0.27)),
                (1.0, alpha(sun, 0.0)),
            ]);
            return gfx::fill_circle_b(dc, x, y, 15.0, &core);
        }
        if shade == Shade::Sky {
            glow(dc, x, y, 113.0, alpha(rgb(0x779fff), 0.39 * strength))?;
            glow(dc, at.x + at.w * 0.55, at.bottom(), at.w * 0.7, alpha(rgb(0xab72b3), 0.22))?;
        }
        for i in 0..if small { 38 } else { 68 } {
            let sx = at.x + hash01(i, 1) * at.w;
            let sy = at.y + hash01(i, 2).powf(1.24) * at.h;
            let magnitude = hash01(i, 5).powi(3);
            let twinkle = (t * (0.49 + 0.73 * hash01(i, 3)) + std::f32::consts::TAU * hash01(i, 4)).sin();
            let distance = smooth(((sx - x).hypot(sy - y) - 13.0) / 44.0);
            let c = alpha(rgb(if shade == Shade::Slate { 0x334968 } else { 0xe7eeff }),
                distance * (0.40 + magnitude * (0.50 + 0.09 * twinkle)) * (1.0 - 0.35 * cover));
            if magnitude > 0.7 {
                glow(dc, sx, sy, 3.8, alpha(c, 0.36))?;
            }
            dc.fill(Shape::Circle(sx, sy, 0.44 + 0.49 * magnitude), c)?;
        }
        let mut moon = self.wid.weather_moon.borrow_mut();
        if moon.is_none() {
            *moon = Some(self.gpu.bitmap(&data::decode_bytes(MOON, (160, 160))?)?);
        }
        let size = if small { 24.0 } else { 27.0 };
        glow(dc, x, y, 49.0, alpha(rgb(0xc8dfff), 0.41 * strength))?;
        r::draw_bitmap(dc, moon.as_ref().unwrap(), r::rect(x - size / 2.0, y - size / 2.0, size, size), 0.86 * strength);
        glow(dc, x + 3.0, y - 2.0, 26.0, alpha(rgb(0xd7e9ff), 0.30 * strength))
    }

    fn cloud_image(&self, art: Clouds, shade: Shade, day: bool) -> r::R<Bitmap> {
        let mut clouds = self.wid.weather_clouds.borrow_mut();
        let slot = &mut clouds[art as usize + 3 * shade.index(day)];
        if let Some(b) = slot {
            return Ok(b.clone());
        }
        let (bytes, limit) = match art {
            Clouds::Cumulus => (CUMULUS, (832, 400)),
            Clouds::RainBank => (RAIN_BANK, (832, 400)),
            Clouds::Overcast => (OVERCAST, (1040, 480)),
        };
        let mut image = data::decode_bytes(bytes, limit)?;
        // Grade the source photographs once. At night the shadows stay dense
        // enough to hide stars and the moon even at the cloud's darkest points.
        let (low, high) = match shade {
            Shade::Sky if day => (rgb(0x102e52), rgb(0xfff9ec)),
            Shade::Sky => (rgb(0x060d22), rgb(0x849ed0)),
            Shade::Pale => (rgb(0x192132), rgb(0xd0dbeb)),
            Shade::Slate => (rgb(0x25354b), rgb(0x99acbf)),
        };
        let width = image.w as usize;
        let height = image.h as usize;
        for (i, p) in image.bgra.chunks_exact_mut(4).enumerate() {
            if p[3] == 0 { continue; }
            let a = p[3] as f32;
            let y = (i / width) as f32 / height as f32;
            let l = (p[0] as f32 + 2.0 * p[1] as f32 + p[2] as f32) / (4.0 * a);
            let density = match art {
                Clouds::Overcast => 1.0,
                Clouds::Cumulus => smooth((1.0 - y) * 3.9),
                Clouds::RainBank => smooth((1.0 - y) * 2.3),
            };
            let value = (l * 1.25 - 0.13 + 0.08 * (0.5 - y)).clamp(0.0, 1.0);
            let color = gfx::mix(low, high, value);
            p.copy_from_slice(&pixel(color, density * a / 255.0));
        }
        let b = self.gpu.bitmap(&image)?;
        *slot = Some(b.clone());
        Ok(b)
    }

    pub(in crate::widgets) fn paint_weather_scene(&self, dc: &Dc, w: &Widget, at: Rect, rad: f32, look: &Look) -> r::R<()> {
        let colors = super::colors(w);
        let effects = on(w, "effects", true);
        let (Some(wx), ..) = self.weather_of(w) else { return Ok(()) };
        let (code, day) = Self::sky_of(w, wx);
        let kind = sky(code);
        let small = size_of(w) == "s";
        let large = size_of(w) == "l";
        let opacity = look.opacity.clamp(0.0, 1.0);
        let [a, b, c] = sky_colors(kind, day);
        gfx::round_clipped(dc, &self.gpu.factory, at, rad, || {
            // Only the pane follows the transparency; the weather on it keeps its strength.
            if colors {
                let [a, b, c] = [a, b, c].map(|color| alpha(color, opacity));
                // (Top to bottom only: the same on the left as on the right.)
                let brush = if large {
                    let pane = alpha(look.tint, opacity);
                    let end = at.y + DAILY_TOP.min(at.h);
                    Paint::linear(at.x, at.y, at.x, end, &[(0.0, a), (0.37, b), (0.62, gfx::mix(c, b, 0.45)), (1.0, pane)])
                } else {
                    Paint::linear(at.x, at.y, at.x, at.bottom(), &[(0.0, a), (0.6, b), (1.0, c)])
                };
                dc.fill(Shape::Rect(rf(at)), brush)?;
            } else {
                dc.fill(Shape::Rect(rf(at)), look.fill())?;
            }
            if effects {
                let t = if self.moves(w) && !self.effects_paused(w.id) { fx_time() } else { 0.0 };
                let shade = if colors {
                    Shade::Sky
                } else if look.light {
                    Shade::Slate
                } else {
                    Shade::Pale
                };
                let paint = |at: Rect| self.weather_atmosphere(dc, w, at, kind, code, day, small, shade, opacity, t);
                if large {
                    let hero = Rect::new(at.x, at.y, at.w, at.h.min(DAILY_TOP));
                    gfx::faded(dc, hero, 59.0, false, true, || paint(hero))?;
                } else {
                    paint(at)?;
                }
            }
            let tint = if !colors {
                look.tint
            } else if day {
                // Reflected skylight gives diffuse weather a brighter cast.
                match kind {
                    Sky::Clear | Sky::Partly => rgb(0x0478da),
                    Sky::Snow => rgb(if matches!(code, 75 | 86) { 0x597c9f } else { 0x446a93 }),
                    Sky::Cloudy => rgb(0x4c6988),
                    Sky::Rain if matches!(code, 80..=82) => rgb(0x295a7f),
                    Sky::Rain if matches!(code, 61 | 66) => rgb(0x395875),
                    Sky::Drizzle => rgb(0x537485),
                    _ => a,
                }
            } else {
                a
            };
            self.protect_readings(dc, w, at, look, wx, tint)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn weather_atmosphere(
        &self,
        dc: &Dc,
        w: &Widget,
        at: Rect,
        kind: Sky,
        code: u32,
        day: bool,
        small: bool,
        shade: Shade,
        opacity: f32,
        t: f32,
    ) -> r::R<()> {
        let colors = shade == Shade::Sky;
        let weather = shower(code, t);
        let drift = |rate: f32| (t * rate + 0.18 * (t * 0.047).sin() + 0.006 * wind(t)).sin();
        let power = if colors { 1.0 } else { 0.46 };
        if matches!(kind, Sky::Clear | Sky::Partly) {
            let width = at.w * if code == 1 { 0.64 } else if small { 1.06 } else { 0.97 };
            let height = width * if small { 0.45 } else { 0.34 };
            let x = at.x + at.w * (if code == 1 { 0.72 } else { 0.69 } - 0.175 * drift(0.026));
            let y = at.y + if small { 29.0 } else { 9.0 } + if code == 1 { 21.0 } else { 0.0 };
            // The tall, dense part of cumulus is near the right edge of the photo.
            let light = at.x + at.w * if small { 0.85 } else { 0.83 };
            let cover = if code == 2 { smooth(1.0 - ((light - x) / width - 0.34).abs() * 5.2) } else { 0.0 };
            self.celestial_light(dc, at, small, day, cover, t, shade)?;
            if kind == Sky::Partly {
                let cloud = self.cloud_image(Clouds::Cumulus, shade, day)?;
                let far = r::rect(at.x - at.w * (0.36 + 0.09 * drift(0.018)), at.y + 52.0, at.w * 1.1, 62.0);
                r::draw_bitmap(dc, &cloud, far, power * if code == 1 { 0.20 } else { 0.42 });
                r::draw_bitmap(dc, &cloud, r::rect(x - width * 0.5, y, width, height), if colors { 1.0 } else { 0.79 });
                if colors {
                    glow(dc, light, at.y + if small { 49.0 } else { 36.0 }, 56.0,
                        alpha(rgb(if day { 0xffefd1 } else { 0xc3dcff }), 0.13 + 0.29 * cover))?;
                }
            }
            return Ok(());
        }

        let deck = self.cloud_image(Clouds::Overcast, shade, day)?;
        let height = at.h * 1.22;
        let width = (height * 2.50).max(at.w * 1.16);
        let x = at.x - (width - at.w) * (0.49 + 0.21 * drift(0.017));
        let y = at.y - at.h * (0.09 + 0.024 * drift(0.031));
        let exposure = match kind {
            Sky::Cloudy => 0.92,
            Sky::Fog => if code == 48 { 0.16 } else { 0.26 },
            Sky::Snow => 0.51,
            Sky::Storm => 0.53,
            _ => 0.65,
        };
        r::draw_bitmap(dc, &deck, r::rect(x, y, width, height), exposure * (0.46 + 0.54 * opacity) * power);

        if kind == Sky::Fog {
            let mist = match shade {
                Shade::Slate => rgb(0x596c86),
                _ if code == 48 => rgb(0xcce6ff),
                _ if day => rgb(0xe4e4da),
                _ => rgb(0x8c9fb8),
            };
            // Stretch the low-frequency texture along the horizon. Two soft
            // bands drift independently, losing detail in denser rime fog.
            let veil = self.cloud_image(Clouds::RainBank, shade, day)?;
            for (y, speed) in [(25.0, 0.038), (58.0, 0.051)] {
                let left = at.x - at.w * (0.48 + 0.32 * drift(speed));
                let dst = r::rect(left, at.y + y, at.w * 2.05, 54.0);
                r::draw_bitmap(dc, &veil, dst, if code == 48 { 0.17 } else { 0.24 } * power);
            }
            let x = at.x + at.w * (0.79 - 0.14 * drift(0.026));
            glow(dc, x, at.y + 54.0, 211.0, alpha(mist, power * 0.39))?;
            return gfx::scaled(dc, x, at.y + 76.0, 1.0, 0.41, || {
                glow(dc, x, at.y + 76.0, 236.0, alpha(mist, power * 0.39))
            });
        }
        if kind == Sky::Snow {
            return self.snowfall(dc, at, code, day, shade, t);
        }

        let bank = self.cloud_image(Clouds::RainBank, shade, day)?;
        let width = at.w.max(260.0) * 1.46;
        let left = at.x - (width - at.w) * (0.50 + 0.24 * drift(0.028));
        let flash = if kind == Sky::Storm { lightning(t) } else { None };
        if let Some((x, intensity, seed)) = flash {
            let x = at.x + at.w * x;
            let light = rgb(if shade == Shade::Slate { 0x525a99 } else { 0xe7eaff });
            glow(dc, x, at.y + 32.0, 101.0, alpha(light, 0.82 * intensity))?;
            let mut pts = Vec::with_capacity(17);
            pts.push((x, at.y + 9.0));
            let mut dx = 0.0;
            for i in 1..=16 {
                dx += (hash01(seed, i) - 0.58) * 8.0;
                pts.push((x + dx, at.y + 9.0 + i as f32 * 3.3));
            }
            let bolt = gfx::polyline(&self.gpu.factory, &pts, false)?;
            if hash01(seed, 44) > 0.48 {
                let (x, y) = pts[7];
                let branch = gfx::polyline(&self.gpu.factory, &[
                    (x, y), (x + 5.0, y + 4.0), (x + 4.0, y + 6.0), (x + 10.0, y + 13.0),
                ], false)?;
                gfx::stroke_c(dc, &branch, alpha(light, 0.52 * intensity), 0.55, &self.shapes()?.round)?;
            }
            for (width, a) in [(4.0, 0.15), (0.90, 0.97)] {
                gfx::stroke_c(dc, &bolt, alpha(light, intensity * intensity * a), width, &self.shapes()?.round)?;
            }
        }
        let pulse = flash.map_or(0.0, |f| f.1);
        let cover = match kind {
            Sky::Storm => 0.74 - 0.28 * pulse,
            Sky::Drizzle => 0.44,
            Sky::Rain => 0.74 * weather,
            _ => 0.36,
        };
        r::draw_bitmap(dc, &bank, r::rect(left, at.y - 0.157 * width, width, 0.33 * width), power * cover);
        if kind == Sky::Cloudy {
            return Ok(());
        }
        let strength = rain_weight(code) * weather;
        if colors {
            let light = rgb(match (day, code) {
                (false, _) => 0x7893c3,
                (true, 56 | 57 | 66 | 67) => 0xc0dfff,
                _ => 0xb7d8d5,
            });
            glow(dc, at.x + at.w * 0.76, at.y + 105.0, 181.0, alpha(light, 0.11 + 0.10 * strength))?;
        }
        self.falling_rain(dc, at, code, t, strength * (0.91 + 0.38 * pulse), shade == Shade::Slate)?;
        self.wet_glass(dc, w, at, code, t, (0.24 + 0.37 * strength) * (1.0 + 0.44 * pulse))
    }
}

fn rain_weight(code: u32) -> f32 {
    match code {
        51 => 0.58,
        53 | 56 => 0.75,
        55 | 57 => 0.94,
        61 | 66 | 80 => 0.82,
        63 | 81 | 95 => 0.91,
        96 => 0.94,
        _ => 1.0,
    }
}

// One soft, local flash per interval. No flash on the still frame.
fn lightning(t: f32) -> Option<(f32, f32, u32)> {
    let seed = (t / 19.0) as u32;
    let elapsed = t % 19.0 - (5.0 + 9.0 * hash01(seed, 39));
    let pulse = elapsed / if elapsed < 0.0 { 0.105 } else { 0.38 };
    (pulse.abs() < 2.8).then(|| (0.72 + 0.19 * hash01(seed, 40), (-pulse * pulse).exp(), seed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_glass_never_reuses_a_day_or_night_sky() {
        let slots = [Shade::Sky.index(true), Shade::Sky.index(false), Shade::Pale.index(true), Shade::Slate.index(true)];
        for (i, &slot) in slots.iter().enumerate() {
            assert!(slot < 4 && !slots[..i].contains(&slot));
        }
        for shade in [Shade::Pale, Shade::Slate] {
            assert_eq!(shade.index(true), shade.index(false));
        }
    }

    #[test]
    fn readings_stay_protected_in_the_actual_mask() {
        for (w, h, right, row) in [(164, 164, 102, 108), (344, 164, 180, 87), (344, 344, 252, 87)] {
            for (fg, tint, extreme) in [(0xffffff, 0x0478da, 1.0), (0, 0xe7d5e0, 0.0)] {
                let ink = text_backing(rgb(fg), rgb(tint), 0.95);
                let image = exposure_mask(ink, w, h, right as f32);
                let at = |x, y| {
                    let i = ((y * w + x) * 4) as usize;
                    &image.bgra[i..i + 4]
                };
                assert!(at(w - 1, 36)[3] < 48);
                for (x, y) in [(16, 20), (right - 1, 45), (w - 17, row), (w / 2, h - 18)] {
                    let p = at(x, y);
                    let under = extreme * (255 - p[3]) as f32;
                    let channel = |v| (v as f32 + under) as u8;
                    let bg = rgba(channel(p[2]), channel(p[1]), channel(p[0]), 1.0);
                    let a = luminance(gfx::mix(bg, rgb(fg), 0.95));
                    let b = luminance(bg);
                    assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn storms_rest_when_paused_and_showers_vary_smoothly() {
        assert!(lightning(0.0).is_none());
        for i in 0..5 {
            let time = 19.0 * i as f32 + 5.0 + 9.0 * hash01(i, 39);
            let (_, peak, seed) = lightning(time).unwrap();
            assert_eq!(seed, i);
            assert!(peak > 0.99);
            assert!(lightning(time + 1.2).is_none());
        }
        for i in 0..600 {
            let t = i as f32 / 10.0;
            assert_eq!(shower(63, t), 1.0);
            assert!((0.59..=1.0).contains(&shower(86, t)));
            assert!((shower(86, t + 0.1) - shower(86, t)).abs() < 0.01);
        }
    }

    #[test]
    fn weather_labels_keep_contrast_over_cloud_and_shadow() {
        for color in [0xffffff, 0, 0x777777, 0x757575, 0x3976b9, 0xc98d36, 0x31a05e] {
            let fg = rgb(color);
            let secondary = if color == 0xffffff { 0.95 } else { 1.0 };
            for tint in [rgb(0x226cad), rgb(0x181e31), rgb(0xf3eeee)] {
                let ink = text_backing(fg, tint, secondary);
                for sky in [rgb(0), rgb(0xffffff), rgb(0x719bbb), rgb(0xe0d4c6)] {
                    let bg = gfx::mix(sky, ink, ink.a);
                    let a = luminance(gfx::mix(bg, fg, secondary));
                    let b = luminance(bg);
                    assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5, "{color:06x}");
                }
            }
        }
    }
}
