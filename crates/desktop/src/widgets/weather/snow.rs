//! Snow at three depths. Distant flakes share two scrolling textures.
use super::gfx::{alpha, hash01};
use super::scene::{glow, pixel, rgb, shower, wind, Shade};
use super::{App, Color, Dc, Rect};
use deskboxes_core::snapshot::IconImage;
use deskboxes_render::{self as r, Bitmap};
use std::f32::consts::TAU;

#[derive(Default)]
pub(in crate::widgets) struct SnowCache {
    powder: [Option<Bitmap>; 2],
    flakes: [Option<Bitmap>; 2],
}

fn strength(code: u32) -> f32 {
    match code {
        71 => 0.52,
        77 => 0.65,
        85 => 0.80,
        75 | 86 => 1.48,
        _ => 1.0,
    }
}

fn ice(dark: bool) -> Color {
    rgb(if dark { 0x35445c } else { 0xf5fbff })
}

// Distant snowfall wraps on both axes. One texture can be used at
// different scales and speeds to break up the repeating pattern.
const TILE: i32 = 384;
fn powder(dark: bool) -> IconImage {
    let mut image = IconImage { w: TILE as u32, h: TILE as u32, bgra: vec![0; (TILE * TILE * 4) as usize] };
    for i in 0..384 {
        let x = (hash01(i, 41) * TILE as f32) as i32;
        let y = (hash01(i, 42) * TILE as f32) as i32;
        let spread = 0.55 + hash01(i, 43) * 0.98;
        for j in -2..=2 {
            for k in -2..=2 {
                let at = ((y + j).rem_euclid(TILE) * TILE + (x + k).rem_euclid(TILE)) as usize * 4;
                let a = (-((j * j + k * k) as f32) / (spread * spread)).exp();
                image.bgra[at..at + 4].copy_from_slice(&pixel(ice(dark), a));
            }
        }
    }
    image
}

// Sprite strip: an irregular ice crystal, a soft cluster, and a flake
// passing too near the eye to focus on.
const CELL: u32 = 32;
fn flakes(dark: bool) -> IconImage {
    let mut bgra = Vec::with_capacity((CELL * CELL * 12) as usize);
    for j in 0..CELL {
        for i in 0..3 * CELL {
            let norm = |n: u32| (n as f32 + 0.5) * 2.0 / CELL as f32 - 1.0;
            let (x, y) = (norm(i % CELL), norm(j));
            let d = x.hypot(y);
            let theta = y.atan2(x);
            let arm = (theta * 6.0).cos();
            let a = match i / CELL {
                0 => (0.42 + 0.31 * arm + 0.11 * (theta * 3.0).sin() - d) * 6.0 + 0.8,
                1 => (-d * d * 4.5).exp() * (1.34 + 0.25 * arm),
                _ => (1.0 - d * d).max(0.0).powi(2) * (0.72 + 0.55 * d),
            };
            bgra.extend(pixel(ice(dark), a));
        }
    }
    IconImage { w: 3 * CELL, h: CELL, bgra }
}

fn drift(dc: &Dc, texture: &Bitmap, at: Rect, pitch: f32, dx: f32, dy: f32, opacity: f32) {
    let mut y = at.y + dy.rem_euclid(pitch) - pitch;
    while y < at.bottom() {
        let mut x = at.x + dx.rem_euclid(pitch) - pitch;
        while x < at.right() {
            r::draw_bitmap(dc, texture, r::rect(x, y, pitch, pitch), opacity);
            x += pitch;
        }
        y += pitch;
    }
}

impl App {
    pub(super) fn snowfall(&self, dc: &Dc, at: Rect, code: u32, day: bool, shade: Shade, t: f32) -> r::R<()> {
        let cache = &mut *self.wid.weather_snow.borrow_mut();
        let dark = shade == Shade::Slate;
        let density = strength(code);
        let passing = shower(code, t);
        let small = at.w < 200.0;
        let x = at.x + at.w * 0.81;
        let y = at.y + 46.0;
        if shade == Shade::Sky {
            // Light diffuses through the snow. The disk disappears in a whiteout.
            let light = rgb(if day { 0xfff1de } else { 0xb6d5ff });
            glow(dc, x, y, 143.0, alpha(light, 0.13 + 0.13 * density * passing))?;
            glow(dc, x, y, 53.0, alpha(light, 0.49 - 0.25 * density * passing))?;
            glow(dc, x, y, 18.0, alpha(light, (0.70 - 0.54 * density * passing).max(0.0)))?;
        }
        let wind = 7.0 * wind(t) - t * (2.0 + 4.0 * density);
        let i = usize::from(dark);
        let slot_powder = &mut cache.powder[i];
        if slot_powder.is_none() {
            *slot_powder = Some(self.gpu.bitmap(&powder(dark))?);
        }
        let dust = slot_powder.as_ref().unwrap();
        drift(dc, dust, at, 276.0, wind * 0.55, t * 11.0, passing * density * 0.34);
        drift(dc, dust, at, 381.0, wind + 53.0, t * 23.0 + 87.0, passing * density * 0.54);

        let slot = &mut cache.flakes[i];
        if slot.is_none() {
            *slot = Some(self.gpu.bitmap(&flakes(dark))?);
        }
        let atlas = slot.as_ref().unwrap();
        let count = (68.0 * density * at.w / 344.0).round() as u32;
        for i in 0..count {
            let depth = hash01(i, 12);
            let phase = hash01(i, 13) * TAU;
            let speed = 17.0 + 32.0 * depth + 12.0 * hash01(i, 14);
            let flutter = t * (1.1 + 1.7 * hash01(i, 17)) + phase;
            let sway = if code == 77 { flutter.sin() } else { 6.0 * flutter.sin() + 4.0 * (phase + t * 0.74).cos() };
            let dx = (wind + sway) * (0.7 + depth);
            let dy = (speed + if code == 77 { 25.0 } else { 0.0 }) * t + 2.2 * (flutter * 1.25).cos();
            let wrap = |len: f32, delta: f32, salt| (hash01(i, salt) * (len + 20.0) + delta).rem_euclid(len + 20.0) - 10.0;
            let x = at.x + wrap(at.w, dx, 15);
            let y = at.y + wrap(at.h, dy, 16);
            let soft = depth > 0.93 && code != 77;
            let tile = if soft { 2 } else { i % 2 };
            let size = if soft {
                9.0 + 6.0 * hash01(i, 18)
            } else if code == 77 {
                3.4
            } else {
                3.6 + 5.2 * depth * depth
            };
            let width = size * (0.78 + 0.21 * (flutter * 1.4).sin());
            let height = size * (0.82 + 0.17 * flutter.cos());
            let src = r::rect((tile * CELL) as f32, 0.0, CELL as f32, CELL as f32);
            let dst = r::rect(x - width * 0.5, y - height * 0.5, width, height);
            // Foreground flakes fade as they pass into the readings.
            let sky = ((x - at.x - at.w * 0.45) / 54.0).clamp(0.0, 1.0);
            let above = ((at.y + if small { 115.0 } else { 103.0 } - y) / 39.0).clamp(0.0, 1.0);
            let focus = 0.62 + above * (0.14 + 0.24 * sky);
            let alpha = passing * focus * if soft { 0.61 } else { 0.87 + 0.12 * flutter.sin() };
            dc.bitmap(atlas, dst, Some(src), alpha);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snow_sprites_are_premultiplied() {
        for shade in [Shade::Pale, Shade::Slate] {
            let dark = shade == Shade::Slate;
            for image in [flakes(dark), powder(dark)] {
                assert_eq!(image.bgra.len(), (image.w * image.h * 4) as usize);
                assert!(image.bgra.chunks_exact(4).any(|p| p[3] > 128));
                assert!(image.bgra.chunks_exact(4).all(|p| p[..3].iter().all(|c| *c <= p[3])));
            }
        }
        assert!(strength(71) < strength(73) && strength(73) < strength(75));
    }
}
