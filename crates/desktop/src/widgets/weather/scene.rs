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

/// How a cloud picture is colored: as photographed (the weather's own sky), pale gray for a
/// dark pane, or slate for a light one (a white cloud on white glass would not show).
#[derive(Clone, Copy, PartialEq)]
enum Shade {
    Sky,
    Pale,
    Slate,
}

fn rgb(hex: u32) -> Color {
    rgba((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 1.0)
}

fn sky_colors(kind: Sky, day: bool) -> [Color; 3] {
    let colors = match (kind, day) {
        (Sky::Clear | Sky::Partly, true) => [0x226cad, 0x549dd0, 0x9ec9db],
        (Sky::Clear | Sky::Partly, false) => [0x0b1431, 0x202e51, 0x4c597a],
        (Sky::Snow, true) => [0x596f8b, 0x91a9bc, 0xd4dce0],
        (Sky::Fog, true) => [0x687d8e, 0xabb9bd, 0xc3c7c1],
        (Sky::Cloudy, true) => [0x425974, 0x8097aa, 0xc4c9c4],
        (Sky::Storm, true) => [0x242b43, 0x536279, 0x92979e],
        (Sky::Rain | Sky::Drizzle, true) => [0x273b4d, 0x557683, 0x91a9ad],
        (Sky::Snow | Sky::Fog, false) => [0x283246, 0x465971, 0x75818f],
        (_, false) => [0x181e31, 0x334156, 0x566579],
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
    let mut ink = gfx::mix(paper, tint, if dark_text { 0.15 } else { 0.67 });
    if contrast(ink) < 4.55 {
        ink = paper;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..9 {
        let mid = (lo + hi) * 0.5;
        if contrast(gfx::mix(extreme, ink, mid)) >= 4.55 {
            hi = mid
        } else {
            lo = mid
        }
    }
    alpha(ink, hi)
}

/// Keep the labels readable over bright clouds: an even veil over the whole card (never
/// darker on one side than the other), a little deeper under the forecast row.
fn protect_text(dc: &Dc, at: Rect, small: bool, c: Color) -> r::R<()> {
    let (top, bottom) = if small { (68.0, 120.0) } else { (52.0, 100.0) };
    let under = alpha(c, c.a * 0.55);
    let veil = alpha(c, c.a * 0.22);
    let brush = Paint::linear(at.x, at.y + top, at.x, at.y + bottom, &[(0.0, veil), (1.0, under)]);
    dc.fill(Shape::Rect(rf(at)), brush)
}

fn glow(dc: &Dc, x: f32, y: f32, radius: f32, c: Color) -> r::R<()> {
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

    #[allow(clippy::too_many_arguments)]
    fn celestial_light(&self, dc: &Dc, at: Rect, small: bool, day: bool, clear: bool, t: f32, shade: Shade) -> r::R<()> {
        let strength = 1.0;
        let x = at.x + at.w * if small { 0.79 } else { 0.84 };
        let y = at.y + if small { 48.0 } else { 31.0 };
        if day {
            // (On light glass a pale glow would not show: a warmer, deeper one.)
            let sun = alpha(rgb(if shade == Shade::Slate { 0xffb13a } else { 0xfff0cf }), strength);
            let outer = 0.66 + 0.035 * (t * 0.21).sin();
            glow(dc, x, y, 65.0, alpha(sun, outer))?;
            gfx::scaled(dc, x, y, 1.65, 0.47, || glow(dc, x, y, 22.0, alpha(sun, 0.41)))?;
            gfx::scaled(dc, x, y, 0.58, 1.47, || glow(dc, x, y, 20.0, alpha(sun, 0.48)))?;
            let core = Paint::radial(
                x,
                y,
                11.0,
                0.0,
                0.0,
                &[
                    (0.0, alpha(rgb(0xfffef9), strength)),
                    (0.54, alpha(rgb(0xfffdf5), strength)),
                    (0.78, alpha(rgb(0xfff3d9), strength * 0.78)),
                    (1.0, alpha(sun, 0.0)),
                ],
            );
            return gfx::fill_circle_b(dc, x, y, 11.0, &core);
        }

        let count = if small { 51 } else { 83 };
        let sky_height = at.h.min(195.0);
        for i in 0..count {
            let sx = at.x + hash01(i, 1) * at.w;
            let sy = at.y + hash01(i, 2).powf(1.24) * sky_height;
            let dist = (sx - x).hypot(sy - y);
            if dist < 16.0 {
                continue;
            }
            let magnitude = hash01(i, 5).powf(3.0);
            let sparkling = magnitude > 0.71;
            let twinkle = (t * (0.49 + 0.73 * hash01(i, 3)) + std::f32::consts::TAU * hash01(i, 4)).sin();
            let opacity = strength * (0.52 + 0.42 * magnitude + 0.06 * magnitude * twinkle);
            let near_moon = ((dist - 13.0) / 35.0).clamp(0.36, 1.0);
            let tint = if shade == Shade::Slate {
                [0x3d4a63, 0x4a5874, 0x2f3d58, 0x56607a][i as usize % 4]
            } else {
                [0xf8e8d2, 0xe7eeff, 0xb9d3ff, 0xf3f1e7][i as usize % 4]
            };
            let c = alpha(rgb(tint), opacity * near_moon * if clear { 1.0 } else { 0.68 });
            let radius = 0.46 + 0.68 * magnitude;
            if sparkling {
                glow(dc, sx, sy, radius * 2.85, alpha(c, 0.43))?;
            }
            dc.fill(Shape::Circle(sx, sy, radius), c)?;
        }

        let mut moon = self.wid.weather_moon.borrow_mut();
        if moon.is_none() {
            *moon = Some(self.gpu.bitmap(&data::decode_bytes(MOON, (160, 160))?)?);
        }
        let size = if small { 27.0 } else { 30.0 };
        glow(dc, x + 3.0, y - 2.0, 42.0, alpha(rgb(0x9caee2), strength * 0.24))?;
        r::draw_bitmap(dc, moon.as_ref().unwrap(), r::rect(x - size / 2.0, y - size / 2.0, size, size), strength);
        Ok(())
    }

    fn cloud_image(&self, art: Clouds, shade: Shade) -> r::R<Bitmap> {
        let mut clouds = self.wid.weather_clouds.borrow_mut();
        let slot = &mut clouds[art as usize + 3 * shade as usize];
        if let Some(b) = slot {
            return Ok(b.clone());
        }
        let (bytes, limit) = match art {
            Clouds::Cumulus => (CUMULUS, (832, 400)),
            Clouds::RainBank => (RAIN_BANK, (832, 400)),
            Clouds::Overcast => (OVERCAST, (1040, 480)),
        };
        let mut pixels = data::decode_bytes(bytes, limit)?;
        if shade != Shade::Sky {
            // (Premultiplied: a pixel's color stays within its alpha.)
            let (gain, lift) = if shade == Shade::Pale { (0.62, 0.0) } else { (0.48, 0.10) };
            for p in pixels.bgra.chunks_exact_mut(4) {
                let a = f32::from(p[3]);
                let gray = (f32::from(p[0]) + 2.0 * f32::from(p[1]) + f32::from(p[2])) / 4.0;
                let v = (gray * gain + a * lift).min(a);
                let blue = if shade == Shade::Slate { (v * 1.12).min(a) } else { v };
                p[0] = blue.round() as u8;
                p[1] = v.round() as u8;
                p[2] = (v * 0.96).round() as u8;
            }
        }
        let b = self.gpu.bitmap(&pixels)?;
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
                dc.fill(Shape::Rect(rf(at)), Color { a: opacity, ..look.tint })?;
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
            if !colors {
                return Ok(());
            }
            let tint = if large { look.tint } else { a };
            let backing = text_backing(look.fg, tint, look.fg2.a);
            protect_text(dc, at, small, alpha(backing, backing.a * (0.35 + 0.65 * opacity)))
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
        let overcast = matches!(kind, Sky::Cloudy | Sky::Drizzle | Sky::Rain | Sky::Storm | Sky::Fog);
        if overcast {
            // The overcast deck is a whole picture (no clear sky in it): on a see-through pane it
            // stays a veil, so the wallpaper still shows through it.
            let deck = self.cloud_image(Clouds::Overcast, shade)?;
            let height = at.h * 1.17;
            let width = (height * 2.50).max(at.w * 1.14);
            let drift = (t * 0.036).sin();
            let x = at.x - (width - at.w) * (0.50 + 0.14 * drift);
            let y = at.y - at.h * (0.09 + 0.025 * drift);
            let exposure = match (kind, day) {
                (Sky::Cloudy, true) => 0.86,
                (Sky::Fog, _) => 0.20,
                (_, true) => 0.57,
                (_, false) => 0.29,
            };
            let see_through = 0.45 + 0.55 * opacity;
            let own = if colors { 1.0 } else { 0.4 };
            r::draw_bitmap(dc, &deck, r::rect(x, y, width, height), exposure * see_through * own);
        }
        if matches!(kind, Sky::Clear | Sky::Partly) {
            self.celestial_light(dc, at, small, day, kind == Sky::Clear, t, shade)?;
        }
        if kind != Sky::Clear {
            let bank = kind != Sky::Partly;
            let cloud = self.cloud_image(if bank { Clouds::RainBank } else { Clouds::Cumulus }, shade)?;
            let drift = (t * if bank { 0.058 } else { 0.083 }).sin();
            // (A night sky's clouds are dim against its dark blue; on a pane of one's own color
            // they keep enough light to be seen.)
            let opacity = if day { 1.0 } else if colors { 0.42 } else { 0.8 };
            // (Without the deck's sky behind them, the clouds themselves carry the weather.)
            let own: f32 = if colors { 1.0 } else if bank { 1.2 } else { 0.7 };
            let width = at.w
                * if !bank && code == 1 {
                    0.73
                } else if small && !bank {
                    1.0
                } else if bank {
                    1.42
                } else {
                    1.02
                };
            let cx = at.x + at.w * (if small && !bank { 0.70 } else { 0.69 } + 0.10 * drift);
            let (top, depth) = match kind {
                Sky::Partly if small => (20.0, 0.40),
                Sky::Partly => (2.0, 0.35),
                Sky::Fog => (28.0, 0.18),
                Sky::Cloudy | Sky::Snow => (-18.0, 0.31),
                _ => (-39.0, 0.34),
            };
            let far_x = at.x - at.w * (0.32 + 0.08 * (t * 0.041).sin());
            let far = if small && !bank {
                // Larger cloud deck feathering into the lower half of the square card.
                r::rect(far_x - 17.0, at.y + 73.0, at.w * 1.27, 52.0)
            } else {
                r::rect(far_x, at.y + 58.0, at.w * 1.18, at.w * 0.16)
            };
            r::draw_bitmap(dc, &cloud, far, opacity * (own * if small && !bank { 0.57 } else { 0.35 }).min(1.0));
            let cover = own * match kind {
                Sky::Snow => 0.57,
                Sky::Fog => 0.34,
                Sky::Cloudy | Sky::Drizzle | Sky::Rain | Sky::Storm => 0.52,
                _ => 1.0,
            };
            let cover = cover.min(1.0);
            r::draw_bitmap(dc, &cloud, r::rect(cx - width * 0.5, at.y + top, width, width * depth), opacity * cover);
            if kind == Sky::Fog {
                let mist = match shade {
                    Shade::Slate => rgb(0x5d6878),
                    _ => rgb(0xd8dedb),
                };
                glow(dc, at.x + at.w * 0.5, at.y + 76.0, at.w * 0.68, alpha(mist, if colors { 0.58 } else { 0.4 }))?;
            }
            let dark = shade == Shade::Slate;
            if matches!(kind, Sky::Drizzle | Sky::Rain | Sky::Storm) {
                if colors {
                    // (Light from below the clouds, across the whole card.)
                    let light = if day { rgb(0xb7d8d5) } else { rgb(0x677994) };
                    glow(dc, at.x + at.w * 0.5, at.y + at.h * 0.75, at.w * 0.92, alpha(light, 0.3))?;
                }
                self.falling_rain(dc, at, code, t, 1.0, dark)?;
            }
            if kind == Sky::Snow {
                self.snowfall(dc, at, code, t, 1.0, dark)?;
            }
            if kind == Sky::Storm {
                let pulse = ((t % 13.0 - 7.0) / 0.37).powi(2);
                if pulse < 8.0 {
                    let flash = if dark { rgb(0x6a74a8) } else { rgb(0xdee3ff) };
                    glow(dc, cx, at.y + 32.0, at.w * 0.52, alpha(flash, 0.5 * (-pulse).exp()))?;
                }
            }
            if matches!(kind, Sky::Drizzle | Sky::Rain | Sky::Storm) {
                self.wet_glass(dc, w, at, code, t, 0.32)?;
            }
        }
        Ok(())
    }

    fn snowfall(&self, dc: &Dc, at: Rect, code: u32, t: f32, strength: f32, dark: bool) -> r::R<()> {
        let density = match code {
            71 => 24.0,
            75 | 86 => 64.0,
            _ => 44.0,
        };
        let n = (density * at.w * at.h / (344.0 * 164.0)).round() as u32;
        for i in 0..n {
            let depth = hash01(i, 12);
            let speed = 12.0 + 26.0 * depth;
            let y = (hash01(i, 14) * (at.h + 32.0) + t * speed) % (at.h + 32.0) - 16.0;
            let shift = 8.0 * (t * 0.65 + 6.28 * depth).sin();
            let x = at.x + (hash01(i, 15) * (at.w + 8.0) + shift).rem_euclid(at.w + 8.0) - 4.0;
            let y = at.y + y;
            let c = alpha(rgb(if dark { 0x6b7a92 } else { 0xf8fcff }), strength * (0.38 + 0.60 * depth));
            let radius = 0.60 + 1.95 * depth * depth;
            if depth > 0.8 {
                glow(dc, x, y, radius * 2.2, alpha(c, 0.36))?;
            }
            dc.fill(Shape::Circle(x, y, radius), c)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
