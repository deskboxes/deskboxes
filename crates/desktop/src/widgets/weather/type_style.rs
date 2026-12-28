use super::{gfx, App, Color, Dc, Look, Widget};
use deskboxes_core::snapshot::IconImage;
use deskboxes_render::{self as r, rgba, Bitmap};
use gfx::{mix, Face, Line};
use std::collections::HashMap;

const MASK_SCALE: f32 = 3.0;

struct GlassWord {
    bitmap: Bitmap,
    bounds: (f32, f32, f32, f32),
}

type GlassKey = (String, u8, u32, i32, u32, [u32; 4]);

#[derive(Default)]
pub(in crate::widgets) struct GlassLetters(HashMap<GlassKey, GlassWord>);

pub(super) fn liquid(w: &Widget) -> bool {
    w.opt("textstyle") != "solid"
}

pub(super) struct WeatherText<'a> {
    app: &'a App,
    pub dc: &'a Dc,
    glass: bool,
    contrast_edge: f32,
}

impl<'a> WeatherText<'a> {
    pub fn new(app: &'a App, dc: &'a Dc, w: &Widget, look: &Look) -> Self {
        let glass = liquid(w);
        let contrast_edge = if !app.weather_has_scene(w) && look.bg != super::Bg::None {
            (1.0 - look.opacity / 0.56).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            app,
            dc,
            glass,
            contrast_edge,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, s: &str, face: Face, size: f32, weight: i32, x: f32, y: f32, align: f32, max_w: f32, c: Color) -> r::R<f32> {
        if !self.glass && self.contrast_edge == 0.0 {
            return self.app.text(self.dc, s, face, size, weight, x, y, align, max_w, c);
        }
        if s.is_empty() || c.a <= 0.0 {
            return Ok(0.0);
        }
        let Some(line) = self.app.line(s, face, size, weight, max_w) else {
            return Ok(0.0);
        };
        let x = x - line.w * align;
        let top = r::on_pixel(y, self.app.scale) - line.base;
        let light = gfx::lum(c) >= 0.48;
        if self.contrast_edge > 0.0 {
            let v = if light { 0 } else { 255 };
            let edge = rgba(v, v, v, c.a * self.contrast_edge * 0.74);
            for (dx, dy) in [(-0.74, 0.0), (0.74, 0.0), (0.0, -0.74), (0.0, 0.9)] {
                r::draw_text(self.dc, &line.l, x + dx, top + dy, edge)?;
            }
        }
        // Keep small type at the exact ink color used by the contrast solver.
        if self.glass && size >= 24.0 {
            self.glass_word(s, face, size, weight, max_w, &line, x, top, c)?;
        } else {
            r::draw_text(self.dc, &line.l, x, top, c)?;
        }
        Ok(line.w)
    }

    #[allow(clippy::too_many_arguments)]
    fn glass_word(&self, s: &str, face: Face, size: f32, weight: i32, max_w: f32, line: &Line, x: f32, y: f32, c: Color) -> r::R<()> {
        let key = (
            s.to_string(),
            face as u8,
            size.to_bits(),
            weight,
            max_w.round().to_bits(),
            [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()],
        );
        let mut words = self.app.wid.weather_letters.borrow_mut();
        if !words.0.contains_key(&key) {
            // Weather only uses a few of these at once. Limit retained strings as temperatures change.
            if words.0.len() >= 96 {
                words.0.clear();
            }
            let left = line.ink.0.floor().min(0.0) - 2.0;
            let top = line.ink.1.floor().min(0.0) - 2.0;
            let w = (((line.ink.2.ceil().max(line.w) + 2.0 - left) * MASK_SCALE).ceil() as u32).clamp(1, 2048);
            let h = (((line.ink.3.ceil().max(line.base) + 2.0 - top) * MASK_SCALE).ceil() as u32).clamp(1, 2048);
            let mask = self.app.gpu.render_text_mask(&line.l, w, h, MASK_SCALE, (left, top))?;
            let pixels = glass_pixels(mask, w, h, c);
            let bitmap = self.app.gpu.bitmap(&pixels)?;
            let bounds = (left, top, w as f32 / MASK_SCALE, h as f32 / MASK_SCALE);
            words.0.insert(key.clone(), GlassWord { bitmap, bounds });
        }
        let word = &words.0[&key];
        let (left, top, w, h) = word.bounds;
        r::draw_bitmap(self.dc, &word.bitmap, r::rect(x + left, y + top, w, h), 1.0);
        Ok(())
    }
}

/// Shade by the distance and direction to the nearest glyph boundary. Light
/// follows each curve and counter, while the translucent core shows the scene.
fn glass_pixels(mut mask: Vec<u8>, w: u32, h: u32, ink: Color) -> IconImage {
    let mut coverage: Vec<_> = mask.chunks_exact(4).map(|p| p[3]).collect();
    // Expand each edge by three quarters of a mask pixel (1/4 DIP), keeping the regular glyph metrics.
    let stride = w as usize;
    for y in 1..h.saturating_sub(1) as usize {
        for x in 1..stride.saturating_sub(1) {
            let i = y * stride + x;
            let neighbor = [i - 1, i + 1, i - stride, i + stride].map(|j| mask[4 * j + 3]).into_iter().max().unwrap_or(0);
            let extra = u16::from(neighbor.saturating_sub(coverage[i]));
            coverage[i] += ((3 * extra + 2) / 4) as u8;
        }
    }
    let (width, height) = (w as i32, h as i32);
    let sample = |x, y| {
        if x < 0 || y < 0 || x >= width || y >= height {
            0
        } else {
            coverage[(y * width + x) as usize]
        }
    };
    let light = gfx::lum(ink) >= 0.48;
    let white = rgba(255, 255, 255, ink.a);
    let black = rgba(0, 0, 0, ink.a);
    let interior = ink;
    let lower_edge = mix(ink, black, if light { 0.10 } else { 0.04 });
    for (i, p) in mask.chunks_exact_mut(4).enumerate() {
        let a = coverage[i] as f32 / 255.0;
        let (x, y) = (i as i32 % width, i as i32 / width);
        if a == 0.0 {
            // Cast a tight shadow outside the silhouette, leaving the glass center clear.
            let shadow = (0.12 * sample(x - 1, y - 2) as f32 + 0.09 * sample(x, y - 1) as f32) * ink.a;
            p[..3].fill(0);
            p[3] = shadow.round() as u8;
            continue;
        }
        let mut nearest = 20;
        let mut normal = (0.0, 0.0);
        for dy in -4..=4 {
            for dx in -4..=4 {
                let d = dx * dx + dy * dy;
                if d == 0 || d > nearest || sample(x + dx, y + dy) >= 128 {
                    continue;
                }
                if d != nearest {
                    nearest = d;
                    normal = (0.0, 0.0);
                }
                normal.0 += dx as f32;
                normal.1 += dy as f32;
            }
        }
        let distance = ((nearest as f32).sqrt() - 0.45).max(0.0);
        let rim = (1.0 - distance / 3.6).clamp(0.0, 1.0);
        let normal_len = normal.0.hypot(normal.1).max(1.0);
        let facing = (-0.50 * normal.0 - 0.87 * normal.1) / normal_len;
        let gloss = facing.max(0.0).powf(1.2);
        let bounce = (-facing).max(0.0);
        let reflected = mix(lower_edge, white, gloss * if light { 0.94 } else { 0.16 });
        let c = mix(interior, reflected, rim.sqrt());
        let core = if light { 0.89 } else { 0.92 };
        let transmission = core + rim.sqrt() * (0.10 + 0.10 * gloss + 0.05 * bounce);
        let a = a * ink.a * transmission.min(1.0);
        for (dst, src) in p.iter_mut().zip([c.b * a, c.g * a, c.r * a, a]) {
            *dst = (src * 255.0).round() as u8;
        }
    }
    IconImage { w, h, bgra: mask }
}
