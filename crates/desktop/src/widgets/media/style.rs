use super::super::gfx::{alpha, lum, mix, rf, round_clipped};
use super::super::{is_glass, on, tone_of, Look, Tone};
use crate::app::App;
use deskboxes_core::{snapshot::IconImage, Rect, Widget};
use deskboxes_render::{self as r, rgba, Bitmap, Color, Dc, Paint, Shape};
use std::cell::RefCell;
use std::collections::BTreeMap;

pub(in crate::widgets) const BLUR: u8 = 25;
pub(in crate::widgets) const STRENGTH: u8 = 80;
pub(in crate::widgets) const BUTTON_SCALE: u8 = 100;

fn amount(w: &Widget, key: &str, default: u8, min: u8, max: u8, step: u8) -> u8 {
    let value = w.opt(key).parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(f32::from(default));
    let step = f32::from(step);
    ((value.clamp(f32::from(min), f32::from(max)) / step).round() * step) as u8
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backdrop {
    Glass,
    Colors,
    Cover,
}

fn backdrop(w: &Widget) -> Backdrop {
    match w.opt("artbackdrop") {
        "glass" => Backdrop::Glass,
        "colors" => Backdrop::Colors,
        // (The clear look of the style Glass has no color, until one is asked for.)
        "" if is_glass(w) && tone_of(w) == Tone::Clear => Backdrop::Glass,
        _ => Backdrop::Cover,
    }
}

pub(in crate::widgets) fn art_backdrop(w: &Widget) -> bool {
    backdrop(w) != Backdrop::Glass
}

struct Palette {
    base: Color,
    accent: Color,
}

#[derive(Clone, Copy, Default)]
struct Sample {
    rgb: [f32; 3],
    weight: f32,
}

impl Sample {
    fn add(&mut self, rgb: [f32; 3], weight: f32) {
        for (sum, channel) in self.rgb.iter_mut().zip(rgb) {
            *sum += channel * weight;
        }
        self.weight += weight;
    }

    fn color(self) -> Color {
        let [r, g, b] = self.rgb.map(|n| n / self.weight);
        Color { r, g, b, a: 1.0 }
    }
}

fn palette(image: &IconImage) -> Option<Palette> {
    if image.w == 0 {
        return None;
    }
    let mut groups = [Sample::default(); 64];
    let mut average = Sample::default();
    let stride = (image.w.max(image.h) / 64).max(1) as usize;
    for row in image.bgra.chunks_exact(image.w as usize * 4).step_by(stride) {
        for p in row.chunks_exact(4).step_by(stride) {
            if p[3] < 32 {
                continue;
            }
            let a = f32::from(p[3]);
            let rgb = [p[2], p[1], p[0]].map(|v| f32::from(v) / a);
            let [r, g, b] = rgb.map(|c| ((c * 4.0) as usize).min(3));
            let max = rgb[0].max(rgb[1]).max(rgb[2]);
            let min = rgb[0].min(rgb[1]).min(rgb[2]);
            let coverage = a / 255.0;
            // Prefer a prevalent color, giving colorful pixels more say than borders and text.
            groups[r * 16 + g * 4 + b].add(rgb, coverage * (0.12 + 2.0 * (max - min)));
            average.add(rgb, coverage);
        }
    }
    let best = groups.into_iter().max_by(|a, b| a.weight.total_cmp(&b.weight))?;
    (best.weight > 0.0).then(|| Palette { base: average.color(), accent: best.color() })
}

pub(super) struct Artwork {
    pub cover: Bitmap,
    palette: Option<Palette>,
    blurred: RefCell<BTreeMap<u8, Bitmap>>,
}

impl Artwork {
    pub(super) fn new(gpu: &r::Gpu, image: &IconImage) -> r::R<Self> {
        Ok(Self { cover: gpu.bitmap(image)?, palette: palette(image), blurred: RefCell::default() })
    }

    fn blurred(&self, gpu: &r::Gpu, blur: u8) -> r::R<Bitmap> {
        if blur == 0 {
            return Ok(self.cover.clone());
        }
        if let Some(bitmap) = self.blurred.borrow().get(&blur) {
            return Ok(bitmap.clone());
        }
        let size = unsafe { self.cover.GetSize() };
        let bitmap = gpu.blurred_bitmap(&self.cover, f32::from(blur) * size.width.min(size.height) / 164.0)?;
        self.blurred.borrow_mut().insert(blur, bitmap.clone());
        Ok(bitmap)
    }
}

pub(super) fn position_art(bitmap: &Bitmap, rect: Rect, fit: bool) -> Rect {
    let size = unsafe { bitmap.GetSize() };
    let (x, y) = (rect.w / size.width, rect.h / size.height);
    let scale = if fit { x.min(y) } else { x.max(y) };
    let (w, h) = (size.width * scale, size.height * scale);
    Rect::new(rect.x + (rect.w - w) / 2.0, rect.y + (rect.h - h) / 2.0, w, h)
}

pub(in crate::widgets) fn num_blur(w: &Widget) -> u8 {
    amount(w, "artblur", BLUR, 0, 60, 5)
}

pub(in crate::widgets) fn strength(w: &Widget) -> u8 {
    amount(w, "artstrength", STRENGTH, 0, 100, 5)
}

pub(in crate::widgets) fn button_scale(w: &Widget) -> u8 {
    amount(w, "buttonscale", BUTTON_SCALE, 80, 120, 5)
}

pub(super) fn on_fill(c: Color) -> Color {
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let luminance = 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    if luminance > 0.179 { rgba(0, 0, 0, 1.0) } else { rgba(255, 255, 255, 1.0) }
}

impl App {
    pub(in crate::widgets) fn media_accent(&self, w: &Widget, look: &mut Look) {
        if !on(w, "artaccent", true) || look.mono {
            return;
        }
        let accent = |art: Option<&Artwork>| art.and_then(|a| a.palette.as_ref()).map(|p| p.accent);
        let now = accent(self.wid.media.art.as_ref());
        let before = accent(self.wid.media.previous_art.as_ref());
        let t = self.media_transition(w, super::ART_CHANGE);
        if now.is_none() && (t >= 1.0 || before.is_none()) {
            return;
        }
        let c = mix(before.unwrap_or(look.accent), now.unwrap_or(look.accent), t);
        // Keep the progress and buttons distinct from the chosen light or dark surface.
        let end = if look.light { rgba(0, 0, 0, 1.0) } else { rgba(255, 255, 255, 1.0) };
        let target = if look.light { 0.38 } else { 0.69 };
        let current = lum(c);
        look.accent = if (look.light && current > target) || (!look.light && current < target) {
            mix(c, end, (target - current) / (lum(end) - current))
        } else {
            c
        };
        look.on_accent = on_fill(look.accent);
    }

    pub(in crate::widgets) fn paint_media_surface(&self, dc: &Dc, w: &Widget, at: Rect, rad: f32, look: &Look) -> r::R<()> {
        let mode = backdrop(w);
        let strength = f32::from(strength(w)) / 100.0;
        if mode == Backdrop::Glass || strength == 0.0 || (self.wid.media.art.is_none() && self.wid.media.previous_art.is_none()) {
            return self.glass(dc, at, rad, look);
        }
        self.glass_backdrop(dc, at, rad, look)?;
        {
            let t = self.media_transition(w, super::ART_CHANGE);
            let draw = |art| self.paint_media_backdrop(dc, at, look, art, strength, mode, num_blur(w));
            self.coming_in(dc, at, look.opacity, 0.0, 0.0, || round_clipped(dc, &self.gpu.factory, at, rad, || {
                if t < 1.0 {
                    draw(self.wid.media.previous_art.as_ref())?;
                }
                self.coming_in(dc, at, t, 0.0, 0.0, || draw(self.wid.media.art.as_ref()))
            }))?;
        }
        self.glass_outline(dc, at, rad, look)
    }

    fn paint_media_backdrop(&self, dc: &Dc, at: Rect, look: &Look, art: Option<&Artwork>, strength: f32, mode: Backdrop, blur: u8) -> r::R<()> {
        let Some((art, p)) = art.and_then(|a| a.palette.as_ref().map(|palette| (a, palette))) else {
            return r::fill_rect(dc, rf(at), look.tint);
        };
        let paper = if look.light { rgba(250, 248, 253, 1.0) } else { rgba(14, 14, 21, 1.0) };
        let tone = if look.light && look.glass { 0.87 } else if look.light { 0.68 } else { 0.46 };
        // (The light look of Glass is on white, not on the shade the wallpaper gives other glass.)
        let ground = if look.light && look.glass { paper } else { look.tint };
        let top = mix(ground, mix(p.accent, paper, tone), strength);
        let bottom = mix(ground, mix(p.base, paper, 0.88), strength);
        let colors = Paint::linear(at.x, at.y, at.right(), at.bottom(), &[(0.0, top), (1.0, bottom)]);
        dc.fill(Shape::Rect(rf(at)), colors)?;
        if mode == Backdrop::Cover {
            let bitmap = art.blurred(&self.gpu, blur)?;
            r::draw_bitmap(dc, &bitmap, rf(position_art(&bitmap, at, false)), if look.light && look.glass { 0.13 } else { 0.85 } * strength);
            let veil = Paint::linear(at.x, at.y, at.x, at.bottom(),
                &[(0.0, alpha(top, 0.39)), (0.55, alpha(bottom, 0.72)), (1.0, alpha(bottom, 0.91))]);
            dc.fill(Shape::Rect(rf(at)), veil)?;
        }
        Ok(())
    }
}
