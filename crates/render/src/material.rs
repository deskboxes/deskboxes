//! What glass is made of. Windows' materials, Mica and Acrylic, by the recipe and with the numbers of WinUI (Microsoft,
//! MIT license: `MicaController`, `SystemBackdropBrushFactory`, `AcrylicBrush`). What is behind is
//! blurred, given the brightness of the tint, then its color; Acrylic has a little noise on top.
//! Where the compositor can be had it makes them (`glass.rs`); else a copy of the wallpaper goes through the same steps here (`Gpu::material_copy`).
//! Glass is Apple's (`liquid.rs`).

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Mica,
    Acrylic,
    Liquid,
}

/// The glass at the start of a tab switch and how much of it is still visible.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TabGlass {
    light: bool,
    tint: Option<(u8, u8, u8)>,
    clear: u8,
    left: u8,
    /// As `Material::near` (0: as that).
    pub near: u8,
}

/// One of them, on dark or light, in a color.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Material {
    pub kind: Kind,
    pub light: bool,
    pub tint: (u8, u8, u8),
    /// The tint was chosen, it is not Windows'.
    pub own: bool,
    /// How much of what is behind shows, in percent (0: only the tint; of Glass the slider
    /// the other way round, 0 its most frosted).
    pub clear: u8,
    /// It throws a shadow (Glass, whose own that is).
    pub shadow: bool,
    /// A box keeps the glass of its open size as it rolls up. Zero for other surfaces.
    pub box_size: u8,
    pub tab_from: Option<TabGlass>,
    /// How bright what is behind it is, where the compositor makes it: one of `BEHIND`, from 1 (0: not known).
    pub near: u8,
}

/// How bright a wallpaper can be behind a piece of Glass, as far as it makes a difference (`Recipe::in_one`).
const BEHIND: [f32; 6] = [0.08, 0.2, 0.35, 0.5, 0.7, 0.9];

/// From this size on Glass has the tone of a large piece.
const LARGE: f32 = 160.0;

/// A blur (DIPs) and the rows of a color matrix.
pub(crate) type Live = (f32, [[f32; 4]; 3]);

/// The sizes the compositor's Glass is made for: a piece that grows takes few steps.
pub(crate) fn live_size(short: f32) -> u32 {
    ((short.clamp(0.0, LARGE) / 16.0).round() * 16.0) as u32
}

/// How much of a material's noise shows.
pub(crate) const NOISE: f32 = 0.02;

impl Material {
    /// `own`: a color in place of Windows'. (Dark and light have other strengths: whichever its
    /// color is.)
    pub fn new(kind: Kind, light: bool, own: Option<(u8, u8, u8)>) -> Material {
        let light = own.map_or(light, |(r, g, b)| bright(rgba(r, g, b, 1.0)) > 0.55);
        let tint = own.unwrap_or(match (kind, light) {
            (Kind::Mica, false) => (0x20, 0x20, 0x20),
            (Kind::Mica, true) => (0xF3, 0xF3, 0xF3),
            (Kind::Acrylic, false) => (0x2C, 0x2C, 0x2C),
            (Kind::Acrylic, true) => (0xFC, 0xFC, 0xFC),
            (Kind::Liquid, false) => (0x1C, 0x1C, 0x1E),
            (Kind::Liquid, true) => (0xF2, 0xF2, 0xF7),
        });
        Material { kind, light, tint, own: own.is_some(), clear: Material::usual(kind), shadow: true, box_size: 0, tab_from: None, near: 0 }
    }

    /// How clear one is until that is chosen, in percent.
    pub fn usual(kind: Kind) -> u8 {
        match kind {
            Kind::Mica | Kind::Liquid => 50,
            Kind::Acrylic => 65,
        }
    }

    /// Crossfade from the glass as it actually appeared on the previous tab.
    pub fn fading_from(mut self, previous: Material, left: f32) -> Self {
        self.tab_from = Some(TabGlass {
            light: previous.light,
            tint: previous.own.then_some(previous.tint),
            clear: previous.clear,
            near: previous.near,
            left: (left * 255.0).round() as u8,
        });
        self
    }

    /// Glass `short` DIPs on its shorter side, if it is Glass.
    pub fn liquid(&self, short: f32) -> Option<Recipe> {
        let flat = |r: Recipe| if self.shadow { r } else { r.flat() };
        (self.kind == Kind::Liquid).then(|| {
            let frost = |clear: u8| 1.0 - f32::from(clear.min(100)) / 100.0;
            let short = if self.box_size == 0 { short } else { f32::from(self.box_size) };
            let glass = Recipe::new(short, self.light, frost(self.clear)).colored(self.own.then_some(self.tint));
            flat(match self.tab_from {
                Some(from) => {
                    let old = Recipe::new(short, from.light, frost(from.clear)).colored(from.tint);
                    glass.between_tabs(&old, f32::from(from.left) / 255.0)
                }
                None => glass,
            })
        })
    }

    /// The blur and the colors (rows of a color matrix) the compositor gives Glass `short` DIPs on its shorter side.
    /// Between two tabs both are on the line from one's to the other's, so that one effect does for the whole fade:
    /// with one for each step Windows built three dozen, 13 ms each, and the color came in long after the tab.
    pub(crate) fn live(&self, short: f32) -> Option<Live> {
        let [now, old] = self.live_ends(short)?;
        let k = self.left();
        Some((now.0 + (old.0 - now.0) * k, std::array::from_fn(|i| std::array::from_fn(|j| now.1[i][j] + (old.1[i][j] - now.1[i][j]) * k))))
    }

    /// `live` of this tab and of the one before.
    pub(crate) fn live_ends(&self, short: f32) -> Option<[Live; 2]> {
        let short = live_size(short) as f32;
        let now = Material { tab_from: None, ..*self };
        let old = self.tab_from.map_or(now, |f| Material { light: f.light, tint: f.tint.unwrap_or(self.tint), own: f.tint.is_some(), clear: f.clear, near: if f.near > 0 { f.near } else { self.near }, ..now });
        Some([now.liquid(short)?.live_rows(self.behind()), old.liquid(short)?.live_rows(old.behind())])
    }

    /// How much of the tab before is left (0 to 1).
    pub(crate) fn left(&self) -> f32 {
        self.tab_from.map_or(0.0, |f| f32::from(f.left) / 255.0)
    }

    /// The same at the end of its fade: what an effect is made for.
    pub(crate) fn any_time(self) -> Material {
        Material { tab_from: self.tab_from.map(|f| TabGlass { left: 0, ..f }), ..self }
    }

    /// Glass for a box, measured when open.
    pub fn for_box(self, short: f32) -> Material {
        Material { box_size: if self.kind == Kind::Liquid { ((short / 8.0).round() * 8.0).clamp(8.0, LARGE) as u8 } else { 0 }, ..self }
    }

    /// The same where what is behind it is as bright as `lum`. `was`: its `near` before, which it keeps until
    /// another is clearly nearer (a wallpaper that moved about the middle between two had the glass flicker).
    pub fn over_bright(self, lum: f32, was: u8) -> Material {
        let far = |i: usize| (BEHIND[i] - lum).abs();
        let best = (0..BEHIND.len()).min_by(|a, b| far(*a).total_cmp(&far(*b))).unwrap_or(2);
        let i = usize::from(was).checked_sub(1).filter(|w| *w < BEHIND.len() && far(*w) < far(best) + 0.05).unwrap_or(best);
        Material { near: if self.kind == Kind::Liquid { i as u8 + 1 } else { 0 }, ..self }
    }

    pub(crate) fn behind(&self) -> f32 {
        BEHIND[usize::from(self.near).checked_sub(1).unwrap_or(2)]
    }

    /// As clear as chosen (0 to 1), if it was.
    pub fn cleared(self, clear: Option<f32>) -> Material {
        Material { clear: clear.map_or(self.clear, |c| (c.clamp(0.0, 1.0) * 100.0).round() as u8), ..self }
    }

    /// The gray of Windows' tint, how much of the tint's color it takes on and how much of its
    /// brightness: what they are at some clearnesses, and between those on the line from one to the next.
    /// (An Acrylic at 50 is the taskbar's: `AcrylicBackgroundFillColorBase`, compared with a real one.)
    fn parts(&self) -> (f32, f32, f32) {
        let t = |v: u8| f32::from(v);
        let all: &[(f32, f32, f32, f32)] = &match (self.kind == Kind::Mica, self.light, self.own) {
            // (Windows' own Mica takes on all of the brightness, and 0.8 and 0.5 of the color. Over
            // a box's worth of wallpaper nothing was left to see of it.)
            (true, false, false) => [(0.0, t(0x20), 1.0, 1.0), (50.0, t(0x20), 0.4, 0.8), (50.0, t(0x20), 0.4, 0.8), (100.0, t(0x20), 0.1, 0.4)],
            (true, true, false) => [(0.0, t(0xF3), 1.0, 1.0), (50.0, t(0xF3), 0.25, 0.8), (50.0, t(0xF3), 0.25, 0.8), (100.0, t(0xF3), 0.0, 0.35)],
            (false, false, false) => [(0.0, t(0x20), 1.0, 1.0), (50.0, t(0x20), 0.5, 0.96), (65.0, t(0x2C), 0.15, 0.96), (100.0, t(0x2C), 0.0, 0.5)],
            (false, true, false) => [(0.0, t(0xF3), 1.0, 1.0), (50.0, t(0xF3), 0.0, 0.9), (65.0, t(0xF8), 0.0, 0.825), (100.0, t(0xF8), 0.0, 0.4)],
            // (Windows' Acrylic has next to no color: one chosen has to show, not a gray with a hint of it.)
            (true, false, true) => [(0.0, 0.0, 1.0, 1.0), (50.0, 0.0, 0.65, 0.75), (50.0, 0.0, 0.65, 0.75), (100.0, 0.0, 0.25, 0.35)],
            (true, true, true) => [(0.0, 0.0, 1.0, 1.0), (50.0, 0.0, 0.6, 0.8), (50.0, 0.0, 0.6, 0.8), (100.0, 0.0, 0.2, 0.4)],
            (false, false, true) => [(0.0, 0.0, 1.0, 1.0), (50.0, 0.0, 0.85, 0.83), (65.0, 0.0, 0.8, 0.78), (100.0, 0.0, 0.3, 0.35)],
            (false, true, true) => [(0.0, 0.0, 1.0, 1.0), (50.0, 0.0, 0.85, 0.89), (65.0, 0.0, 0.8, 0.85), (100.0, 0.0, 0.3, 0.4)],
        };
        let at = f32::from(self.clear.min(100));
        let i = all.iter().skip(1).position(|p| at <= p.0).unwrap_or(all.len() - 2);
        let (a, b) = (all[i], all[i + 1]);
        let k = if b.0 > a.0 { (at - a.0) / (b.0 - a.0) } else { 1.0 };
        let on = |x: f32, y: f32| x + (y - x) * k;
        (on(a.1, b.1), on(a.2, b.2), on(a.3, b.3))
    }

    /// How far what is behind is blurred (DIPs). Windows blurs Mica's by about 120, for windows that
    /// fill the screen: a box is so small that it was one flat color.
    pub fn blur(&self) -> f32 {
        match self.kind {
            Kind::Mica => 50.0,
            Kind::Acrylic => 30.0,
            Kind::Liquid => 16.0,
        }
    }

    /// How much of the tint's color and of its brightness it takes on.
    pub(crate) fn strengths(&self) -> (f32, f32) {
        let (_, color, brightness) = self.parts();
        (color, brightness)
    }

    pub(crate) fn color(&self) -> Color {
        if self.own || self.kind == Kind::Liquid {
            return rgba(self.tint.0, self.tint.1, self.tint.2, 1.0);
        }
        let gray = self.parts().0 / 255.0;
        Color { r: gray, g: gray, b: gray, a: 1.0 }
    }

    /// The plain color in its place, as Windows shows with its transparency effects off.
    pub fn plain(&self) -> Color {
        if !self.own && self.kind == Kind::Acrylic && self.light { rgba(0xF9, 0xF9, 0xF9, 1.0) } else { self.color() }
    }

    /// The color it has over `behind` (blurred already).
    pub fn over(&self, behind: Color) -> Color {
        if let Some(l) = self.liquid(LARGE) {
            return l.tone(behind);
        }
        let (color, brightness) = self.strengths();
        let tint = self.color();
        let lit = blend(behind, with_brightness(behind, bright(tint)), brightness);
        let c = blend(lit, with_brightness(tint, bright(lit)), color);
        if self.kind == Kind::Mica { c } else { blend(c, rgba(128, 128, 128, 1.0), NOISE) }
    }
}

/// A color's brightness as the blends of PDF (and of Direct2D) have it.
fn bright(c: Color) -> f32 {
    0.3 * c.r + 0.59 * c.g + 0.11 * c.b
}

fn blend(a: Color, b: Color, t: f32) -> Color {
    Color { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: 1.0 }
}

/// `c` as bright as `to`, its hue kept.
fn with_brightness(c: Color, to: f32) -> Color {
    let d = to - bright(c);
    let c = Color { r: c.r + d, g: c.g + d, b: c.b + d, a: 1.0 };
    let (l, lo, hi) = (bright(c), c.r.min(c.g).min(c.b), c.r.max(c.g).max(c.b));
    let gray = rgba(0, 0, 0, 1.0);
    let gray = Color { r: l, g: l, b: l, ..gray };
    let c = if lo < 0.0 { blend(gray, c, l / (l - lo).max(1e-6)) } else { c };
    if hi > 1.0 { blend(gray, c, (1.0 - l) / (hi - l).max(1e-6)) } else { c }
}

/// The two blends in the compositor, by Direct2D's numbers for them: `D2D1_BLEND_MODE_LUMINOSITY` and
/// `_COLOR`. Each does what the other's name says there (WinUI's source notes it), not in Direct2D.
pub(crate) const COMP_BLEND_COLOR: u32 = 23;
pub(crate) const COMP_BLEND_BRIGHTNESS: u32 = 22;

/// A square of gray noise, the same every time (`side` px, BGRA).
pub(crate) fn noise(side: usize) -> Vec<u8> {
    let mut x = 0x2545_F491u32;
    (0..side * side)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let v = (x >> 24) as u8;
            [v, v, v, 255]
        })
        .collect()
}

impl Gpu {
    /// `base` (what is behind, as small as it may be) blurred by `sigma` of its pixels and made `m`.
    /// (Worked out here: a picture of a few thousand pixels, and one way to do it less to keep right.)
    pub fn material_copy(&self, base: &Bitmap, m: &Material, sigma: f32) -> R<Bitmap> {
        let size = unsafe { base.GetPixelSize() };
        let blurred = self.blurred_bitmap(base, sigma)?;
        let mut bgra = self.render_pixels(size.width, size.height, 1.0, (0.0, 0.0), |dc| {
            dc.bitmap(&blurred, rect(0.0, 0.0, size.width as f32, size.height as f32), None, 1.0);
            Ok(())
        })?;
        // (Neighbors are often alike.)
        let mut last = ([0u8; 3], [0u8; 3]);
        for (i, px) in bgra.chunks_exact_mut(4).enumerate() {
            let from = [px[0], px[1], px[2]];
            if i == 0 || from != last.0 {
                let c = m.over(rgba(px[2], px[1], px[0], 1.0));
                last = (from, [c.b, c.g, c.r].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8));
            }
            px[..3].copy_from_slice(&last.1);
            px[3] = 255;
        }
        self.bitmap(&IconImage { w: size.width, h: size.height, bgra })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Color, b: (u8, u8, u8), by: f32) -> bool {
        [(a.r, b.0), (a.g, b.1), (a.b, b.2)].iter().all(|(x, y)| (x * 255.0 - f32::from(*y)).abs() <= by)
    }

    #[test]
    fn glass_keeps_its_tone_until_the_wallpaper_is_clearly_brighter() {
        let m = Material::new(Kind::Liquid, false, None);
        let near = |lum: f32, was: u8| m.over_bright(lum, was).near;
        assert_eq!((near(0.08, 0), near(0.35, 0), near(1.0, 0)), (1, 3, 6));
        // Between the second and the third: each stays what it was.
        assert_eq!((near(0.28, 2), near(0.27, 3)), (2, 3));
        assert_eq!((near(0.34, 2), near(0.21, 3)), (3, 2));
        assert_eq!(near(0.35, 200), 3);
    }

    #[test]
    fn mica_shows_what_is_behind_it() {
        // Two places of one wallpaper are two colors, also in a color of one's own.
        for own in [None, Some((0xA3, 0x2A, 0x6E)), Some((0xF7, 0xE1, 0xC5))] {
            for light in [true, false] {
                let m = Material::new(Kind::Mica, light, own);
                let (a, b) = (m.over(rgba(90, 60, 20, 1.0)), m.over(rgba(20, 30, 90, 1.0)));
                let apart = (a.r - b.r).abs().max((a.g - b.g).abs()).max((a.b - b.b).abs()) * 255.0;
                assert!(apart > 12.0, "{m:?}: {apart}");
            }
        }
    }

    #[test]
    fn clearer_shows_more() {
        for (mica, light, own) in [(Kind::Mica, false), (Kind::Mica, true), (Kind::Acrylic, false), (Kind::Acrylic, true)].into_iter().flat_map(|(m, l)| [(m, l, None), (m, l, Some((0x7A, 0x1E, 0x1E)))]) {
            let apart = |c: u8| {
                let m = Material::new(mica, light, own).cleared(Some(f32::from(c) / 100.0));
                let (a, b) = (m.over(rgba(200, 150, 40, 1.0)), m.over(rgba(20, 30, 90, 1.0)));
                (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs()
            };
            let all: Vec<f32> = (0..=20).map(|i| apart(i * 5)).collect();
            assert!(all[0] < 0.02, "{mica:?} {light} {own:?}: {all:?}");
            assert!(all.windows(2).all(|w| w[1] >= w[0] - 0.004), "{mica:?} {light} {own:?}: {all:?}");
            assert!(all[20] > all[10] * 1.3, "{mica:?} {light} {own:?}: {all:?}");
        }
    }

    #[test]
    fn half_clear_acrylic_is_the_taskbars() {
        let m = Material::new(Kind::Acrylic, false, None).cleared(Some(0.5));
        assert_eq!((m.color(), m.strengths()), (rgba(0x20, 0x20, 0x20, 1.0), (0.5, 0.96)));
    }

    #[test]
    fn mica_stays_light_or_dark() {
        for wall in [rgba(255, 255, 255, 1.0), rgba(0, 0, 0, 1.0), rgba(0, 0, 255, 1.0)] {
            assert!(bright(Material::new(Kind::Mica, true, None).over(wall)) > 0.7);
            assert!(bright(Material::new(Kind::Mica, false, None).over(wall)) < 0.35);
        }
    }

    #[test]
    fn acrylic_stays_light_or_dark() {
        for wall in [rgba(255, 255, 255, 1.0), rgba(0, 0, 0, 1.0), rgba(0, 0, 255, 1.0)] {
            assert!(bright(Material::new(Kind::Acrylic, true, None).over(wall)) > 0.78);
            assert!(bright(Material::new(Kind::Acrylic, false, None).over(wall)) < 0.25);
        }
    }

    #[test]
    fn a_color_of_ones_own_says_whether_it_is_light() {
        assert!(Material::new(Kind::Mica, false, Some((0xF7, 0xF1, 0xE5))).light);
        assert!(!Material::new(Kind::Mica, true, Some((0x15, 0x16, 0x1B))).light);
    }

    #[test]
    fn the_copy_goes_through_the_same_steps() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let gpu = Gpu::new().unwrap();
        let behind = rgba(120, 60, 200, 1.0);
        let base = gpu.offscreen(16, 16, |dc| unsafe { dc.d2d().Clear(Some(&behind)); Ok(()) }).unwrap();
        for m in [Material::new(Kind::Mica, false, None), Material::new(Kind::Mica, true, None), Material::new(Kind::Acrylic, false, None), Material::new(Kind::Acrylic, true, None), Material::new(Kind::Mica, false, Some((40, 20, 70)))] {
            let copy = gpu.material_copy(&base, &m, 2.0).unwrap();
            let px = gpu.render_pixels(16, 16, 1.0, (0.0, 0.0), |dc| { dc.bitmap(&copy, rect(0.0, 0.0, 16.0, 16.0), None, 1.0); Ok(()) }).unwrap();
            let at = &px[(8 * 16 + 8) * 4..][..4];
            assert!(near(m.over(behind), (at[2], at[1], at[0]), 1.1) && at[3] == 255, "{m:?}: {at:?}, not {:?}", m.over(behind));
        }
    }
}
