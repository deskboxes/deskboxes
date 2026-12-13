//! Falling rain in three focal planes, with beads and rivulets on the glass in
//! front. The rain textures are cached on the graphics device.

use super::gfx::{self, hash01};
use crate::app::App;
use deskboxes_core::{snapshot::IconImage, Rect, Widget};
use deskboxes_render::{self as r, Bitmap, Dc};
use windows_numerics::Matrix3x2;

const DROP_W: u32 = 48;
const DROP_H: u32 = 56;
const TRAIL_W: u32 = 80;
const TRAIL_H: u32 = 480;
const TRAIL_DIP: f32 = 32.0;
const RAIN_PIXELS: u32 = 512;
const RAIN_DIP: f32 = 384.0;

struct RainPlane {
    count: f32,
    speed: f32,
    length: f32,
    blur: f32,
    opacity: f32,
}

const PLANES: [RainPlane; 3] = [
    RainPlane {
        count: 480.0,
        speed: 157.0,
        length: 10.0,
        blur: 0.77,
        opacity: 0.64,
    },
    RainPlane {
        count: 220.0,
        speed: 253.0,
        length: 19.0,
        blur: 0.83,
        opacity: 0.84,
    },
    RainPlane {
        count: 54.0,
        speed: 410.0,
        length: 29.0,
        blur: 1.95,
        opacity: 0.60,
    },
];

fn rain_intensity(code: u32) -> usize {
    match code {
        51..=57 => 0,
        61 | 66 | 80 => 1,
        65 | 67 | 82 | 96..=99 => 3,
        _ => 2,
    }
}

/// A seamless tile of tiny falling drops. The leading edge is brighter, with
/// a tapered wake and a different degree of defocus in each plane.
/// `dark`: slate streaks, for light glass (pale ones would not show on it).
fn airborne_texture(plane: usize, intensity: usize, dark: bool) -> IconImage {
    let style = &PLANES[plane];
    let density = [1.1, 0.84, 1.12, 1.62][intensity];
    let length_scale = [0.63, 0.88, 1.0, 1.13][intensity];
    let n = RAIN_PIXELS as i32;
    let mut alpha = vec![0.0f32; (n * n) as usize];
    for i in 0..(style.count * density) as u32 {
        let seed = i + plane as u32 * 761;
        let x = hash01(seed, 91) * n as f32;
        let y = hash01(seed, 92) * n as f32;
        let length = style.length * length_scale * (0.32 + hash01(seed, 93).powf(1.7) * 1.36);
        let width = style.blur * (0.62 + 0.76 * hash01(seed, 94));
        let slant = (hash01(seed, 95) - 0.50) * (0.073 + 0.031 * plane as f32);
        let curl = (hash01(seed, 96) - 0.50) * 1.1;
        let brightness = style.opacity * (0.47 + 0.53 * hash01(seed, 97));
        for row in y.floor() as i32..(y + length).ceil() as i32 {
            let p = ((row as f32 + 0.5 - y) / length).clamp(0.0, 1.0);
            let center = x + slant * length * p + curl * p * (1.0 - p);
            let breadth = width * (0.68 + 0.32 * p);
            let exposure = brightness * p.powf(0.61) * eased((1.0 - p) * 5.3);
            let spread = 2.6 * breadth;
            for col in (center - spread).floor() as i32..(center + spread).ceil() as i32 {
                let distance = (col as f32 + 0.5 - center) / breadth;
                let light = exposure * (-distance * distance).exp();
                let pixel = &mut alpha[(row.rem_euclid(n) * n + col.rem_euclid(n)) as usize];
                *pixel += (1.0 - *pixel) * light;
            }
        }
    }
    let [b, g, r] = if dark { [128.0, 102.0, 84.0] } else { [255.0, 245.0, 230.0] };
    let bgra = alpha
        .into_iter()
        .flat_map(|a| {
            [
                (b * a).round() as u8,
                (g * a).round() as u8,
                (r * a).round() as u8,
                (255.0 * a).round() as u8,
            ]
        })
        .collect();
    IconImage {
        w: RAIN_PIXELS,
        h: RAIN_PIXELS,
        bgra,
    }
}

fn eased(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

fn varied(seed: u32, y: f32, scale: f32, salt: u32) -> f32 {
    let p = y * scale;
    let i = seed * 31 + p.floor() as u32;
    let a = hash01(i, salt);
    a + (hash01(i + 1, salt) - a) * eased(p.fract())
}

fn center(seed: u32, y: f32) -> f32 {
    0.5 + (varied(seed, y, 4.7, 81) - 0.5) * 0.56 + (varied(seed, y, 13.0, 82) - 0.5) * 0.19
}

/// One narrow sheet of water, with a mostly clear center, a dark refracted edge
/// and an intermittent silver edge. It is revealed downward by a moving bead.
fn rivulet(seed: u32) -> IconImage {
    let mut bgra = Vec::with_capacity((TRAIL_W * TRAIL_H * 4) as usize);
    for row in 0..TRAIL_H {
        let y = (row as f32 + 0.5) / TRAIL_H as f32;
        let cx = center(seed, y) * TRAIL_W as f32;
        let thickness = varied(seed, y, 21.0, 83);
        let width = (0.50 + 4.3 * thickness.powi(2)) * eased(y * 28.0);
        let glint = varied(seed, y, 10.0, 84);
        for col in 0..TRAIL_W {
            let x = col as f32 + 0.5 - cx;
            let dark = (-((x + width * 0.52) / (0.94 + width * 0.48)).powi(2)).exp() * (0.25 + 0.35 * thickness);
            let bright = (-((x - width * 0.58) / (0.87 + width * 0.28)).powi(2)).exp() * (0.22 + 0.66 * glint.powi(2));
            bgra.extend_from_slice(&wet_pixel(dark, bright, eased(y * 40.0)));
        }
    }
    IconImage {
        w: TRAIL_W,
        h: TRAIL_H,
        bgra,
    }
}

fn wet_pixel(dark: f32, light: f32, edge: f32) -> [u8; 4] {
    let shadow = dark * (1.0 - light);
    let channel = |low: f32, high: f32| (edge * (high * light + low * shadow)).round() as u8;
    [
        channel(52.0, 247.0),
        channel(37.0, 233.0),
        channel(28.0, 214.0),
        (255.0 * edge * (light + shadow)).round() as u8,
    ]
}

fn bead(variant: usize) -> IconImage {
    let mut bgra = Vec::with_capacity((DROP_W * DROP_H * 4) as usize);
    for row in 0..DROP_H {
        for col in 0..DROP_W {
            let y = (row as f32 + 0.5) / DROP_H as f32 * 2.0 - 1.0;
            let x = (col as f32 + 0.5) / DROP_W as f32 * 2.0 - 1.0;
            let (lean, taper, tall) = [(0.12, 0.16, 0.75), (-0.17, 0.10, 0.81), (0.08, 0.34, 0.91)][variant];
            let u = (x - lean * y - 0.07 * y * y) / (0.8 * (1.0 + taper * y));
            let v = y / tall;
            let angle = v.atan2(u);
            let d = u.hypot(v) + 0.037 * (3.0 * angle + variant as f32).sin() + 0.025 * (5.0 * angle).cos();
            let edge = ((1.01 - d) * 28.0).clamp(0.0, 1.0);
            let rim = (-((d - 0.90) * 10.0).powi(2)).exp();
            let reflected_cloud = (-((v + 0.16 + 0.28 * u) * 4.2).powi(2)).exp();
            let shade = (0.025 + 0.31 * rim + 0.14 * reflected_cloud).min(1.0);
            let specular = (-((u - 0.29) * 3.8).powi(2) - ((v + 0.48) * 6.5).powi(2)).exp();
            let horizon = rim * (v * 1.3).clamp(0.0, 1.0);
            let light = (0.87 * specular + 0.51 * horizon).min(1.0);
            bgra.extend_from_slice(&wet_pixel(shade, light, edge));
        }
    }
    IconImage { w: DROP_W, h: DROP_H, bgra }
}

impl App {
    pub(super) fn falling_rain(&self, dc: &Dc, at: Rect, code: u32, t: f32, strength: f32, dark: bool) -> r::R<()> {
        let intensity = rain_intensity(code);
        let mut layers = self.wid.weather_rain_layers.borrow_mut();
        let y = at.y + at.h * 0.5;
        let slope = -0.115 + 0.045 * super::scene::wind(t);
        let frozen = matches!(code, 56 | 57 | 66 | 67 | 96 | 99);
        let drag = if frozen { 0.67 } else { 1.0 };
        for (i, plane) in PLANES.iter().enumerate() {
            let slot = &mut layers[usize::from(dark)][intensity][i];
            if slot.is_none() {
                *slot = Some(self.gpu.bitmap(&airborne_texture(i, intensity, dark))?);
            }
            let layer = slot.as_ref().unwrap();
            let depth = i as f32;
            let phase = t * (0.73 + depth * 0.27) + depth * 1.23;
            let gust = phase.sin() + 0.42 * (phase * 0.61 + 0.8).sin();
            let lean = slope * drag + gust * 0.012;
            let speed = plane.speed * [0.63, 0.92, 1.0, 1.14][intensity] * if frozen { 1.23 } else { 1.0 };
            // Shearing the vertically scrolling tile already moves each drop
            // along the streak. Only add a little independent lateral drift.
            let sway = 11.0 * phase.cos() + depth * 97.0;
            // Short, fast tracks in the near plane distinguish hail from rain.
            let pitch = RAIN_DIP * match (code, i) {
                (99, 2) => 0.33,
                (96, 2) => 0.48,
                (56 | 57 | 66 | 67, 2) => 0.74,
                _ => 1.0,
            };
            let left = at.x + (sway + 55.0).rem_euclid(RAIN_DIP) - RAIN_DIP - 55.0;
            let top = at.y + (t * speed + depth * 107.0).rem_euclid(pitch) - pitch;
            let opacity = (strength * (0.93 + 0.07 * gust)).clamp(0.0, 1.0);
            let matrix = Matrix3x2 {
                M11: 1.0,
                M12: 0.0,
                M21: lean,
                M22: 1.0,
                M31: -y * lean,
                M32: 0.0,
            };
            dc.moved(&matrix, || {
                let mut top = top;
                while top < at.bottom() {
                    let mut left = left;
                    while left < at.right() + 55.0 {
                        r::draw_bitmap(dc, layer, r::rect(left, top, RAIN_DIP, pitch), opacity);
                        left += RAIN_DIP;
                    }
                    top += pitch;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    fn rain_drops(&self) -> r::R<[Bitmap; 3]> {
        let mut drops = self.wid.weather_drops.borrow_mut();
        for (i, slot) in drops.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(self.gpu.bitmap(&bead(i))?);
            }
        }
        Ok(drops.each_ref().map(|b| b.as_ref().unwrap().clone()))
    }

    fn wet_pane(&self, w: &Widget, intensity: usize, drops: &[Bitmap; 3]) -> r::R<Bitmap> {
        let size = usize::from(super::size_of(w) != "s");
        let mut panes = self.wid.weather_wet_panes.borrow_mut();
        let slot = &mut panes[size][intensity];
        if let Some(b) = slot {
            return Ok(b.clone());
        }
        let w = if size == 0 { 164.0f32 } else { 344.0 };
        let h = 164.0;
        let count = ([46.0, 99.0, 132.0][intensity] * w * h / (344.0 * 164.0)).round() as u32;
        // Most beads cling to the pane. They gather into larger drops at a few patches.
        let layer = self.gpu.offscreen(w as u32, h as u32, |dc| {
            for i in 0..count {
                let depth = hash01(i, 62);
                let size = 1.5 + depth.powi(3) * 8.1;
                let x = hash01(i, 63).powf(0.82) * w;
                let y = hash01(i, 64).powf(1.09) * h;
                draw_bead(dc, &drops[i as usize % 3], x, y, size, size * (0.87 + 0.30 * depth), 0.49 + 0.51 * depth);
            }
            Ok(())
        })?;
        *slot = Some(layer.clone());
        Ok(layer)
    }

    pub(super) fn wet_glass(&self, dc: &Dc, w: &Widget, at: Rect, code: u32, t: f32, strength: f32) -> r::R<()> {
        let drops = self.rain_drops()?;
        let intensity = rain_intensity(code).saturating_sub(1);
        let pane = self.wet_pane(w, intensity, &drops)?;
        r::draw_bitmap(dc, &pane, gfx::rf(at), strength);

        let running = if code <= 57 || intensity == 0 {
            1
        } else if intensity == 1 {
            2
        } else {
            3
        };
        let mut trails = self.wid.weather_rivulets.borrow_mut();
        for i in 0..running {
            let period = 4.7 + 4.1 * hash01(i, 73);
            let cycle = t / period + hash01(i, 74);
            let phase = cycle.fract();
            let pass = cycle as u32;
            let seed = (i + pass * 3) % trails.len() as u32;
            let slot = &mut trails[seed as usize];
            if slot.is_none() {
                *slot = Some(self.gpu.bitmap(&rivulet(seed))?);
            }
            let image = slot.as_ref().unwrap();
            let start = at.y + at.h * (0.03 + 0.27 * hash01(i + pass * 7, 75));
            let x = at.x + at.w * (0.49 + 0.46 * hash01(i + pass * 11, 76));
            let distance = at.bottom() + 16.0 - start;
            let drop_size = 4.7 + 4.5 * hash01(i, 77);
            let offset = |y| x + (center(seed, y) - 0.5) * TRAIL_DIP;
            // A drop swells where it pinned, releases, then briefly slows as it
            // wets another patch. Its residual film stays after it leaves the pane.
            let flow = ((phase - 0.15) / (0.37 + 0.31 * hash01(i + pass, 78))).clamp(0.0, 1.0);
            let hitch = 0.34 + 0.23 * hash01(i + pass, 79);
            let progress = (flow.powf(1.47) - 0.060 * eased((flow - hitch) / 0.11)) / 0.940;
            let y = (start + progress * distance).min(at.bottom() + 16.0);
            let drying = 1.0 - eased((phase - 0.72) / 0.28);
            let trail = |from: f32, to: f32, opacity| {
                if to > from {
                    let dst = r::rect(x - TRAIL_DIP * 0.5, start + from * distance, TRAIL_DIP, (to - from) * distance);
                    let src = r::rect(0.0, from * TRAIL_H as f32, TRAIL_W as f32, (to - from) * TRAIL_H as f32);
                    dc.bitmap(image, dst, Some(src), opacity);
                }
            };
            let wet = progress.clamp(0.0, 1.0);
            let older = (wet - (15.0 + drop_size * 2.8) / distance).max(0.0);
            trail(0.0, older, strength * drying * 0.68);
            trail(older, wet, strength * drying);
            // The film pinches into little beads along the older part of the track.
            for j in 0..7 {
                let p = (j as f32 + 0.30 + hash01(i * 9 + j, 85) * 0.65) / 7.0;
                let left_behind = eased((wet - p) * 8.0);
                if left_behind > 0.0 {
                    let size = 1.85 + 2.9 * hash01(i * 9 + j, 86);
                    draw_bead(
                        dc,
                        &drops[j as usize % 2],
                        offset(p),
                        start + p * distance,
                        size,
                        size * 1.13,
                        strength * left_behind * drying,
                    );
                }
            }
            if flow < 1.0 {
                let size = drop_size * (0.65 + 0.35 * eased(phase / 0.15));
                let stretch = 1.04 + 0.80 * eased(flow * 3.2);
                draw_bead(dc, &drops[2], offset(wet), y, size, size * stretch, strength * eased(phase * 32.0));
            }
        }
        Ok(())
    }
}

fn draw_bead(dc: &Dc, b: &Bitmap, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
    r::draw_bitmap(dc, b, r::rect(x - w * 0.5, y - h * 0.5, w, h), opacity);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_and_freezing_rain_use_the_correct_texture_density() {
        for [light, heavy] in [[61, 65], [66, 67], [80, 82], [95, 97]] {
            assert!(rain_intensity(light) < rain_intensity(heavy));
        }
        for code in [51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 80, 81, 82, 95, 96, 97, 99] {
            assert!(rain_intensity(code) < 4);
        }
    }
}
