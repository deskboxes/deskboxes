//! Glass, as Apple's systems have it since iOS 27: what is behind is blurred, bent at the
//! edge as by a thick lens, given a tone that keeps things on it readable, and lit from above and
//! below. A slider goes from clear to frosted as the one in iOS' Settings.
//!
//! The numbers (`Recipe`) are those Apple's own glass is drawn with, as other people read them out of
//! iOS 27: UiUi (ktiays) by size and slider, liquid_glass_widgets (Sebastian Degenaar) and
//! liquid_prism (rehmatsg) for the checks; all MIT license, THIRD_PARTY_NOTICES.md. The steps are in
//! `liquid.hlsl`. `tools/checks/liquid.py` compares pictures of it with photographs of iOS' glass.

use super::*;

/// How one piece of glass looks: everything that depends on its size, the theme and the slider
/// (lengths in DIPs).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Recipe {
    /// The edge bends what is behind it by so much, over so much of it.
    inner: (f32, f32),
    /// Light from beside it on the outermost edge: from how far, over how much of it, how strong.
    outer: (f32, f32, f32),
    /// Clear glass shows what is behind it sharp, with a small blur over that: how much of it (0 to 1) in the middle
    /// and at the edge; how much `blur` and `cloud` take the place of all that (1: regular glass).
    pub(crate) veil: [f32; 3],
    /// Blur in the middle, near the edge, on it, outside.
    blur: [f32; 4],
    /// A wide blur laid over it: how wide, how much as darken, lighten and normal.
    cloud: [f32; 4],
    /// Black becomes, white becomes, how much color stays, how bright white may be.
    face: [f32; 4],
    /// A gray over all of it, and how much.
    wash: (f32, f32),
    /// Light that comes in from all around: from how far, how strong; black becomes, white becomes, color kept.
    bleed: (f32, f32),
    bleed_tone: [f32; 3],
    /// The dark line around it, strongest at the sides: how much of it at the top and bottom,
    /// and how much what it takes its light from is blurred.
    line: (f32, f32),
    /// The light on its edge: how far it goes around from the top and bottom (degrees).
    shine: f32,
    /// What that light makes of a color: brightness kept, color kept, added.
    gleam: [f32; 3],
    /// The shadow inside its edge, and the one it throws: how strong; how soft that one is.
    ring: f32,
    shadow: (f32, f32),
    /// Its slope is so much an ellipse's.
    oval: f32,
    /// Its own color (0 to 1) as rows of a color matrix, and how much of it.
    tint: ([[f32; 4]; 3], f32),
    /// Corners that begin early and turn slowly, as Apple's; else arcs, as Windows'.
    pub early: bool,
}

/// How wide a Gaussian a "blur radius" of 1 is there (measured: 1.8 to 1.95).
const SIGMA: f32 = 1.85;
/// The small blur of clear glass (`Recipe::veil`).
const VEIL: f32 = 1.487;
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

fn on(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

/// What something is at `amount` of the slider that has `clear` at 0, `middle` at a half and `frosted` at 1.
fn slid(clear: f32, middle: f32, frosted: f32, amount: f32) -> f32 {
    on(middle, if amount < 0.5 { clear } else { frosted }, (2.0 * amount - 1.0).abs())
}

impl Recipe {
    /// One slider for every surface. The first tenth covers clear glass
    /// up to its midpoint. From there it mixes into regular glass, reaching
    /// the middle of that slider at 50%. Large surfaces keep the wallpaper
    /// visible between icons. The lighting is the same at every size.
    pub fn new(short: f32, light: bool, frost: f32) -> Recipe {
        let frost = frost.clamp(0.0, 1.0);
        if frost <= 0.1 {
            return Self::clear(short, frost * 5.0);
        }
        // Below the midpoint only the share of the frosted picture changes.
        // Changing its blur at the same time made the slider run backwards.
        let mut r = Self::regular(short, light, frost.max(0.5));
        let large = ((short - 64.0) / 96.0).clamp(0.0, 1.0);
        let k = large * (2.0 * (1.0 - frost)).min(1.0);
        let middle = [4.8, 1.7, 1.1, 2.8];
        r.blur = std::array::from_fn(|i| on(r.blur[i], middle[i], k));
        r.cloud[0] = on(r.cloud[0], 9.0, k);
        r.cloud[1] *= 1.0 - 0.84 * k;
        r.cloud[2] *= 1.0 - 0.84 * k;
        r.cloud[3] *= 1.0 - 0.72 * k;
        r.bleed.1 *= 1.0 - 0.56 * k;
        let face = if light { [0.41, 1.0, 0.96, 0.95] } else { [0.065, 0.59, 0.91, 0.88] };
        r.face = std::array::from_fn(|i| on(r.face[i], face[i], k));
        r.wash.1 *= 1.0 - 0.62 * k;
        if frost < 0.5 {
            r = Self::clear(short, 0.5).toward(&r, (frost - 0.1) / 0.4);
        }
        r
    }

    /// What lies between this one and `to`.
    fn toward(&self, to: &Recipe, k: f32) -> Recipe {
        let (a, b) = (self, to);
        let two = |a: (f32, f32), b: (f32, f32)| (on(a.0, b.0, k), on(a.1, b.1, k));
        fn all<const N: usize>(a: [f32; N], b: [f32; N], k: f32) -> [f32; N] {
            std::array::from_fn(|i| on(a[i], b[i], k))
        }
        Recipe {
            inner: two(a.inner, b.inner),
            outer: (b.outer.0, b.outer.1, on(a.outer.2, b.outer.2, k)),
            veil: [a.veil[0], a.veil[1], on(a.veil[2], b.veil[2], k)],
            blur: b.blur,
            cloud: b.cloud,
            face: all(a.face, b.face, k),
            wash: (b.wash.0, on(a.wash.1, b.wash.1, k)),
            bleed: (b.bleed.0, on(a.bleed.1, b.bleed.1, k)),
            bleed_tone: b.bleed_tone,
            line: two(a.line, b.line),
            shine: on(a.shine, b.shine, k),
            gleam: all(a.gleam, b.gleam, k),
            ring: on(a.ring, b.ring, k),
            shadow: (on(a.shadow.0, b.shadow.0, k), b.shadow.1),
            oval: on(a.oval, b.oval, k),
            tint: b.tint,
            early: a.early,
        }
    }

    /// Apple's regular glass, `short` DIPs on its shorter side.
    pub fn regular(short: f32, light: bool, amount: f32) -> Recipe {
        let m = short.max(1.0);
        // Small things (buttons) and large ones (cards, menus) differ; between them it goes from one to the other.
        let t = ((m - 64.0) / 96.0).clamp(0.0, 1.0);
        let a = amount.clamp(0.0, 1.0);
        let held = slid(0.675, 0.9, 0.9, a);
        let large = ((m - 64.0) / 40.0).clamp(0.0, 1.0);
        Recipe {
            inner: (-(m / 2.0).min(60.0), (m / 4.0).min(20.0)),
            outer: ((m / 4.0).max(16.0), (m / 5.0).max(16.0), 0.6),
            veil: [1.0, 0.5, 1.0],
            blur: [0.8 * t, 0.45 * t, 0.5, 1.0].map(|v| v * 5.0 * SIGMA),
            cloud: [8.0 * SIGMA, if light { 0.0 } else { held }, if light { held } else { 0.0 }, a],
            face: if light { [0.4, 1.03, 1.2, 0.94] } else { [0.125, 1.125, 1.3, on(0.6, slid(0.45, 0.35, 0.35, a), large)] },
            wash: if light { (1.0, slid(0.0, 0.2, 0.5, a)) } else { (slid(0.125, 0.0, 0.125, a), slid(0.0, 0.0, 0.5, a)) },
            bleed: (0.35 * m, if light { 0.5 } else { 0.8 } * t),
            bleed_tone: if light { [0.9, 1.0, 1.2] } else { [0.125, 0.5, 1.0] },
            line: (if light { 0.314 } else { 0.0 }, 1.33),
            shine: Recipe::shine(m),
            gleam: [0.912, 1.1765, 0.147],
            ring: 0.06,
            shadow: (0.3 * on(0.04, if light { 0.4 } else { 0.6 }, t), on(4.0, 24.0, t)),
            oval: if t > 0.0 { 0.5 } else { 0.0 },
            ..Default::default()
        }
    }

    /// Apple's clear glass, the same on light and dark: hardly any tone, the edge bends more.
    pub fn clear(short: f32, amount: f32) -> Recipe {
        let m = short.max(1.0);
        let a = amount.clamp(0.0, 1.0);
        // (Beyond the middle a wide blur fades in: with Apple's slider only, not with ours.)
        let (veil, wide) = ((2.0 * a).min(1.0), slid(0.0, 0.0, 1.0, a));
        Recipe {
            inner: (-(0.65 * m).min(60.0), (0.36 * m).min(20.0)),
            outer: (0.0, 0.0, 0.0),
            veil: [veil, veil * 0.5, wide],
            blur: [8.0 * SIGMA; 4],
            face: [0.125, 1.08, 1.06, 1.0],
            shine: Recipe::shine(m),
            line: (0.0, 0.33),
            gleam: [1.2666, 1.3334, 0.2],
            ..Default::default()
        }
    }

    /// The same glass in a color. What is behind lights that up, as it does stained glass.
    pub fn colored(mut self, own: Option<(u8, u8, u8)>) -> Recipe {
        let Some((r, g, b)) = own else { return self };
        let c = [r, g, b].map(|v| f32::from(v) / 255.0);
        let (most, least) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let light = most * 0.5 + least * 0.5 > 0.6;
        // As much of what is behind as the glass lets through: a clear one is stained, a frosted one painted.
        let frosted = self.cloud[3] * self.veil[2];
        let through = 1.0 - frosted;
        let gain = 0.16 + 0.34 * through;
        for (i, row) in self.tint.0.iter_mut().enumerate() {
            // (Its brightness, in this color; the middle gray leaves the color as it was chosen.)
            let mid = if light { 0.62 } else { 0.36 };
            *row = [LUMA[0], LUMA[1], LUMA[2], 0.0].map(|l| l * gain * (0.35 + c[i]));
            row[i] += 0.10 * through;
            row[3] = c[i] - (gain * (0.35 + c[i]) + 0.10 * through) * mid;
        }
        self.tint.1 = 0.5 + 0.5 * frosted;
        self
    }

    /// Blend the two color transforms, keeping the wallpaper and reflections
    /// visible. An untinted page contributes no color to the other page's tint.
    pub(crate) fn between_tabs(&self, old: &Recipe, left: f32) -> Recipe {
        if left <= 0.0 { return *self; }
        if left >= 1.0 { return *old; }
        let mut r = self.toward(old, left);
        // The slider mixes a sharp image into a fixed frosted image. Two
        // tabs can each have their own blur, veil and amount of frosting.
        let mix = |a, b| on(a, b, left);
        r.blur = std::array::from_fn(|i| mix(self.blur[i], old.blur[i]));
        r.veil = std::array::from_fn(|i| mix(self.veil[i], old.veil[i]));
        r.outer.0 = mix(self.outer.0, old.outer.0);
        r.outer.1 = mix(self.outer.1, old.outer.1);
        r.bleed.0 = mix(self.bleed.0, old.bleed.0);
        r.shadow.1 = mix(self.shadow.1, old.shadow.1);
        let weight = on(self.tint.1, old.tint.1, left);
        let k = left * old.tint.1 / weight.max(f32::EPSILON);
        r.tint = (std::array::from_fn(|i| std::array::from_fn(|j| on(self.tint.0[i][j], old.tint.0[i][j], k))), weight);
        // A pale tab and a dark one use different clouds and washes.
        r.cloud = std::array::from_fn(|i| on(self.cloud[i], old.cloud[i], left));
        r.wash.0 = on(self.wash.0, old.wash.0, left);
        // Dark glass scatters light into the shadows, pale glass into
        // highlights. Fade one out before the direction changes.
        if self.bleed_tone != old.bleed_tone {
            let from = if left > 0.5 { old } else { self };
            r.bleed_tone = from.bleed_tone;
            r.bleed.1 = from.bleed.1 * (2.0 * left - 1.0).abs();
        }
        r
    }

    /// Without the shadow it throws.
    pub fn flat(self) -> Recipe {
        Recipe { shadow: (0.0, self.shadow.1), ..self }
    }

    /// The color it has over `c`, wherever nothing is bent.
    pub fn tone(&self, c: Color) -> Color {
        let clamp = |v: [f32; 3]| v.map(|v| v.clamp(0.0, 1.0));
        let luma = |v: [f32; 3]| v[0] * LUMA[0] + v[1] * LUMA[1] + v[2] * LUMA[2];
        let toned = |v: [f32; 3], black: f32, white: f32, chroma: f32| {
            let l = luma(v);
            v.map(|x| black + (white - black) * l + (x - l) * chroma)
        };
        let c = [c.r, c.g, c.b];
        let ([black, white, chroma, most], l) = (self.face, luma(c));
        let k = (black + (white - black) * l * (1.0 - (1.0 - most) * l)) / (black + (white - black) * l).max(1e-4);
        let mut v = toned(c, black, white, chroma).map(|x| on(x * k, self.wash.0, self.wash.1));
        if self.bleed.1 > 0.0 {
            let b = toned(c, self.bleed_tone[0], self.bleed_tone[1], self.bleed_tone[2]);
            let l = luma(clamp(v)).clamp(0.0, 1.0);
            let w = (if self.bleed_tone[0] > 0.5 { l } else { 1.0 - l }).powi(4) * self.bleed.1;
            v = std::array::from_fn(|i| on(v[i], b[i], w));
        }
        v = clamp(v);
        if self.tint.1 > 0.0 {
            let t = clamp(self.tint.0.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2] + r[3]));
            v = std::array::from_fn(|i| on(v[i], t[i], self.tint.1));
        }
        Color { r: v[0], g: v[1], b: v[2], a: 1.0 }
    }

    /// What a compositor needs for it, in one layer: blur in DIPs and the rows of a color matrix. A matrix holds a line,
    /// and its tone is a curve: the line that lies on it around `behind`, as bright as what is behind this piece (1 to
    /// 6 of 255 off there; one line for everything was up to 26 off). Exact in more layers, but each has the compositor
    /// read what is behind once more, for each piece and with each frame of a live wallpaper: with three of them a
    /// fast PC lost a third of its frames.
    pub fn in_one(&self, behind: f32) -> (f32, [[f32; 4]; 3]) {
        let plain = Recipe { tint: Default::default(), ..*self };
        let at = |v: f32| plain.tone(Color { r: v, g: v, b: v, a: 1.0 }).g;
        const N: i32 = 48;
        // (Least squares over the grays, those near it first.)
        let near = |v: f32| (-((v - behind) / 0.16).powi(2) / 2.0).exp() + 0.004;
        let xs: Vec<(f32, f32, f32)> = (0..=N).map(|i| i as f32 / N as f32).map(|v| (v, at(v), near(v))).collect();
        let sum = |f: &dyn Fn(&(f32, f32, f32)) -> f32| xs.iter().map(|p| f(p) * p.2).sum::<f32>();
        let n = sum(&|_| 1.0);
        let (mx, my) = (sum(&|p| p.0) / n, sum(&|p| p.1) / n);
        let up = sum(&|p| (p.0 - mx) * (p.1 - my)) / sum(&|p| (p.0 - mx).powi(2));
        // (How much of a color's own is left.)
        let (d, mid) = (0.02, behind.clamp(0.12, 0.88));
        let c = plain.tone(Color { r: mid + d, g: mid - d * LUMA[0] / LUMA[1], b: mid, a: 1.0 });
        let stays = (c.r - c.b) / d;
        let rows = std::array::from_fn(|i| {
            let mut r = [LUMA[0], LUMA[1], LUMA[2], 0.0].map(|l| l * (up - stays));
            r[i] += stays;
            r[3] = my - up * mx;
            r
        });
        let (soft, much, regular) = self.veiled();
        let (near, wide, [_, _, normal]) = self.blurs();
        // Blend up to the same blur on both sides of the slider's midpoint.
        let full = on(near, wide, normal);
        let blur = if regular < 1.0 { on(soft * much.sqrt(), full, regular) } else { full };
        (blur, rows)
    }

    /// A white stroke over a WinUI backdrop. Match the gain of the shader's
    /// two lights halfway into the first DIP (shining and lit in liquid.hlsl).
    pub fn rim_alpha(&self, behind: f32) -> f32 {
        let gray = behind.clamp(0.0, 1.0);
        let l = self.tone(Color { r: gray, g: gray, b: gray, a: 1.0 }).g;
        let light = 0.625 + 0.9375 / (1.0 + 0.0625 * 11.3333);
        let gain = (self.gleam[2] + (self.gleam[0] - 1.0) * l) * light;
        (gain / (1.0 - l).max(0.01)).clamp(0.0, 1.0)
    }

    /// Its own color for the compositor: rows of a color matrix, and whether it has one.
    pub(crate) fn tinted(&self) -> Option<[[f32; 4]; 3]> {
        (self.tint.1 > 0.0).then(|| {
            std::array::from_fn(|i| {
                let mut r = self.tint.0[i].map(|v| v * self.tint.1);
                r[i] += 1.0 - self.tint.1;
                r
            })
        })
    }

    /// Fold the compositor's tone and optional tab tint into one RGB transform.
    pub(crate) fn live_rows(&self, behind: f32) -> (f32, [[f32; 4]; 3]) {
        let (blur, base) = self.in_one(behind);
        let Some(tint) = self.tinted() else { return (blur, base) };
        let rows = tint.map(|t| std::array::from_fn(|i| {
            t[0] * base[0][i] + t[1] * base[1][i] + t[2] * base[2][i] + if i == 3 { t[3] } else { 0.0 }
        }));
        (blur, rows)
    }

    /// Its blur in the middle and the wide one, how much of that as darken, lighten and normal.
    pub(crate) fn blurs(&self) -> (f32, f32, [f32; 3]) {
        (self.blur[0], self.cloud[0], [self.cloud[1], self.cloud[2], self.cloud[3]])
    }

    /// Of clear glass in the middle: the small blur, how much of it, and how much is regular glass' in place of that.
    /// (The compositor has one number for all of a piece: that of its larger part.)
    pub(crate) fn veiled(&self) -> (f32, f32, f32) {
        let r = on(self.veil[1], self.veil[0], 0.45);
        (VEIL, r * (1.16 - 0.24 * r), self.veil[2])
    }

    fn shine(m: f32) -> f32 {
        on(80.0, 90.0, ((m - 96.0) / 96.0).clamp(0.0, 1.0))
    }

    /// Whether its edge bends anything.
    pub(crate) fn bends(&self) -> bool {
        self.inner.0 != 0.0 && self.inner.1 > 0.0
    }

    /// How far around the glass its picture reaches (the shadow, the line).
    pub fn margin(&self) -> f32 {
        if self.shadow.0 > 0.0 { self.shadow.1 * 2.0 + 8.0 } else { 2.0 }
    }

    /// How far beside the glass things behind it count (for the size of the picture of that).
    pub fn reach(&self) -> f32 {
        (self.outer.0 + 2.0 * self.blur[3]).max(3.0 * self.cloud[0]).max(self.bleed.0)
    }
}

/// Map glass already colored by the captured frame to the current frame.
/// Both matrices above have the form k * RGB + gain * luminance + bias.
/// How much of a color comes through glass with these rows.
#[cfg(test)]
fn chroma(m: &[[f32; 4]; 3]) -> f32 {
    m[0][0] - m[0][1] * LUMA[0] / LUMA[1]
}

/// How far a picture of glass made of `old` can be made one of `now` (0 to 1). One can hardly see through a dark or
/// colorful tab: the little that is left of the wallpaper would be made much stronger, and its rounding with it.
pub(crate) fn sure(old: Material, now: Material) -> f32 {
    let (Some((_, old)), Some((_, now))) = (old.live(0.0), now.live(0.0)) else { return 1.0 };
    if old == now {
        return 1.0;
    }
    let Some(change) = retint(old, now) else { return 0.0 };
    // (How much of a step of one level comes out of it.)
    let gain = change.iter().map(|r| r[0].hypot(r[1]).hypot(r[2])).fold(0.0, f32::max);
    // (Twice as strong still looks right, five times as strong is noise.)
    let k = ((gain - 2.0) / 3.0).clamp(0.0, 1.0);
    1.0 - k * k * (3.0 - 2.0 * k)
}

/// From colors as they are through glass of `old` to what they are through one of `now`: the first taken off, exactly,
/// the other put on. (By their gray and one number for all color it was 26 of 255 off over a colorful light.)
/// None: nothing comes through the old one.
fn retint(old: [[f32; 4]; 3], now: [[f32; 4]; 3]) -> Option<[[f32; 4]; 3]> {
    let cross = |i: usize, j: usize| {
        let (a, b) = (old[(i + 1) % 3], old[(i + 2) % 3]);
        a[(j + 1) % 3] * b[(j + 2) % 3] - a[(j + 2) % 3] * b[(j + 1) % 3]
    };
    let det = (0..3).map(|j| old[0][j] * cross(0, j)).sum::<f32>();
    if det.abs() < 1e-7 {
        return None;
    }
    Some(std::array::from_fn(|i| {
        let mut row = [0.0; 4];
        for k in 0..3 {
            // (The inverse is that of the cofactors, turned round.)
            row[k] = (0..3).map(|j| now[i][j] * cross(k, j)).sum::<f32>() / det;
        }
        row[3] = now[i][3] - (0..3).map(|k| row[k] * old[k][3]).sum::<f32>();
        row
    }))
}

/// `liquid.hlsl`'s `Glass`.
/// So many shades over a piece of glass are taken off a picture of it.
pub(crate) const SHADES: usize = 8;
const LIVE: usize = 23 + 3 * SHADES;

#[repr(C)]
#[derive(Clone, Copy)]
struct Numbers([[f32; 4]; LIVE + 4]);

/// A picture of what is behind glass, ready to be bent and blurred by any amount.
pub struct Behind {
    sharp: ID3D11ShaderResourceView,
    soft: ID3D11ShaderResourceView,
    /// Its size in texels, how many of them a DIP is, where its first one is (DIPs).
    size: (u32, u32),
    fine: f32,
    origin: (f32, f32),
    levels: u32,
}

/// The shaders and what goes with them.
pub(crate) struct Liquid {
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    down: ID3D11PixelShader,
    glass: ID3D11PixelShader,
    rim: ID3D11PixelShader,
    clean: ID3D11PixelShader,
    edge: ID3D11PixelShader,
    numbers: ID3D11Buffer,
    step: ID3D11Buffer,
    lin: ID3D11SamplerState,
    flat: ID3D11RasterizerState,
}

impl Liquid {
    fn new(dev: &ID3D11Device) -> R<Liquid> {
        unsafe {
            let (mut vs, mut down, mut glass, mut rim, mut clean, mut edge, mut lin, mut flat) = (None, None, None, None, None, None, None, None);
            dev.CreateVertexShader(include_bytes!("liquid_vs.cso"), None, Some(&mut vs))?;
            dev.CreatePixelShader(include_bytes!("liquid_down.cso"), None, Some(&mut down))?;
            dev.CreatePixelShader(include_bytes!("liquid_glass.cso"), None, Some(&mut glass))?;
            dev.CreatePixelShader(include_bytes!("liquid_rim.cso"), None, Some(&mut rim))?;
            dev.CreatePixelShader(include_bytes!("liquid_clean.cso"), None, Some(&mut clean))?;
            dev.CreatePixelShader(include_bytes!("liquid_edge.cso"), None, Some(&mut edge))?;
            let buffer = |bytes: usize| -> R<ID3D11Buffer> {
                let d = D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
                let mut b = None;
                dev.CreateBuffer(&d, None, Some(&mut b))?;
                b.ok_or_else(|| E_FAIL.into())
            };
            let hold = D3D11_TEXTURE_ADDRESS_CLAMP;
            dev.CreateSamplerState(
                &D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, AddressU: hold, AddressV: hold, AddressW: hold, MaxLOD: f32::MAX, ..Default::default() },
                Some(&mut lin),
            )?;
            dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() }, Some(&mut flat))?;
            let got = |e: &str| windows::core::Error::new(E_FAIL, e);
            Ok(Liquid {
                ctx: dev.GetImmediateContext()?,
                vs: vs.ok_or_else(|| got("no vertex shader"))?,
                down: down.ok_or_else(|| got("no blur shader"))?,
                glass: glass.ok_or_else(|| got("no glass shader"))?,
                rim: rim.ok_or_else(|| got("no rim shader"))?,
                clean: clean.ok_or_else(|| got("no shader for what it shows"))?,
                edge: edge.ok_or_else(|| got("no edge shader"))?,
                numbers: buffer(std::mem::size_of::<Numbers>())?,
                step: buffer(16)?,
                lin: lin.ok_or_else(|| got("no sampler"))?,
                flat: flat.ok_or_else(|| got("no rasterizer"))?,
            })
        }
    }

    /// Draw one shader over all of `to` (`size` px).
    fn run(&self, shader: &ID3D11PixelShader, from: &[Option<ID3D11ShaderResourceView>], to: &ID3D11RenderTargetView, size: (u32, u32)) {
        self.run_at(shader, from, to, (0, 0), size);
    }

    /// The same over a part of it, from `at` on.
    fn run_at(&self, shader: &ID3D11PixelShader, from: &[Option<ID3D11ShaderResourceView>], to: &ID3D11RenderTargetView, at: (i32, i32), size: (u32, u32)) {
        unsafe {
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            c.RSSetState(&self.flat);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: at.0 as f32, TopLeftY: at.1 as f32, Width: size.0 as f32, Height: size.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.GSSetShader(None, None);
            c.PSSetShader(shader, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.numbers.clone()), Some(self.step.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.lin.clone())]));
            c.PSSetShaderResources(0, Some(from));
            c.Draw(3, 0);
            // (Nothing stays bound: what was drawn into is read next.)
            c.PSSetShaderResources(0, Some(&[None, None]));
            c.OMSetRenderTargets(Some(&[None]), None);
        }
    }

    fn put<T: Copy>(&self, b: &ID3D11Buffer, v: &T) {
        unsafe { self.ctx.UpdateSubresource(b, 0, None, v as *const T as *const _, 0, 0) };
    }
}

fn texture(dev: &ID3D11Device, (w, h): (u32, u32), levels: u32, format: DXGI_FORMAT) -> R<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: levels,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        ..Default::default()
    };
    let mut t = None;
    unsafe { dev.CreateTexture2D(&d, None, Some(&mut t))? };
    t.ok_or_else(|| E_FAIL.into())
}

fn view(dev: &ID3D11Device, t: &ID3D11Texture2D, desc: Option<&D3D11_SHADER_RESOURCE_VIEW_DESC>) -> R<ID3D11ShaderResourceView> {
    let mut v = None;
    unsafe { dev.CreateShaderResourceView(t, desc.map(|d| d as *const _), Some(&mut v))? };
    v.ok_or_else(|| E_FAIL.into())
}

fn target(dev: &ID3D11Device, t: &ID3D11Texture2D, level: u32, format: DXGI_FORMAT) -> R<ID3D11RenderTargetView> {
    let d = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: level } },
    };
    let mut v = None;
    unsafe { dev.CreateRenderTargetView(t, Some(&d), Some(&mut v))? };
    v.ok_or_else(|| E_FAIL.into())
}

impl Gpu {
    fn liquid(&self) -> R<std::rc::Rc<Liquid>> {
        if let Some(l) = &*self.liquid.borrow() {
            return Ok(l.clone());
        }
        let l = std::rc::Rc::new(Liquid::new(&self.dev)?);
        *self.liquid.borrow_mut() = Some(l.clone());
        Ok(l)
    }

    /// A picture of what is behind glass, drawn by `f` (in DIPs): `r` of it, `fine` texels to a DIP.
    pub fn behind(&self, r: RectF, fine: f32, f: impl FnOnce(&Dc) -> R<()>) -> R<Behind> {
        let (t, size) = self.behind_texture(r, fine, f)?;
        self.behind_of(&t, size, fine, (r.left, r.top))
    }

    fn behind_texture(&self, r: RectF, fine: f32, f: impl FnOnce(&Dc) -> R<()>) -> R<(ID3D11Texture2D, (u32, u32))> {
        let size = (((r.right - r.left) * fine).ceil().max(2.0) as u32, ((r.bottom - r.top) * fine).ceil().max(2.0) as u32);
        let t = texture(&self.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 { bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Self::props(true) };
            let b = self.rdc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&props))?;
            self.rdc.SetTarget(&b);
            self.rdc.BeginDraw();
            let mut was = Matrix3x2::identity();
            self.rdc.GetTransform(&mut was);
            self.rdc.SetTransform(&Matrix3x2 { M11: fine, M12: 0.0, M21: 0.0, M22: fine, M31: -r.left * fine, M32: -r.top * fine });
            let drawn = f(&Dc::now(&self.rdc));
            self.rdc.SetTransform(&was);
            let e = self.rdc.EndDraw(None, None);
            self.rdc.SetTarget(None);
            drawn?;
            e?;
        }
        Ok((t, size))
    }

    /// The same of a texture there is: `fine` texels to a DIP, its first at `origin` (DIPs).
    pub fn behind_of(&self, t: &ID3D11Texture2D, size: (u32, u32), fine: f32, origin: (f32, f32)) -> R<Behind> {
        let l = self.liquid()?;
        // (Half floats: a wide blur of something dark has more steps than a byte.)
        const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let half = |v: u32| (v / 2).max(1);
        let first = (half(size.0), half(size.1));
        let levels = 32 - first.0.max(first.1).leading_zeros();
        let soft = texture(&self.dev, first, levels, FORMAT)?;
        let sharp = view(&self.dev, t, None)?;
        let (mut from, mut have) = (sharp.clone(), size);
        for level in 0..levels {
            let want = (half(have.0), half(have.1));
            l.put(&l.step, &[1.0 / want.0 as f32, 1.0 / want.1 as f32, 1.0 / have.0 as f32, 1.0 / have.1 as f32]);
            l.run(&l.down, &[Some(from), None], &target(&self.dev, &soft, level, FORMAT)?, want);
            let d = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: FORMAT,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: level, MipLevels: 1 } },
            };
            from = view(&self.dev, &soft, Some(&d))?;
            have = want;
        }
        Ok(Behind { sharp, soft: view(&self.dev, &soft, None)?, size, fine, origin, levels })
    }

    /// Glass over `behind`: `r` (DIPs, corners rounded by `rad`) at `scale` pixels to a DIP. Returns its
    /// picture and where that goes (it has room for the shadow around it).
    pub fn liquid_glass(&self, behind: &Behind, r: RectF, rad: f32, look: &Recipe, scale: f32) -> R<(Bitmap, RectF)> {
        self.liquid_piece(Some(behind), r, rad, look, scale)
    }

    /// Only the light on it, the line around it and its shadows, for over glass the compositor makes.
    pub fn liquid_rim(&self, r: RectF, rad: f32, look: &Recipe, scale: f32) -> R<(Bitmap, RectF)> {
        self.liquid_piece(None, r, rad, look, scale)
    }

    fn liquid_piece(&self, behind: Option<&Behind>, r: RectF, rad: f32, look: &Recipe, scale: f32) -> R<(Bitmap, RectF)> {
        let m = look.margin();
        // (On whole pixels: it is drawn as it is.)
        let at = |v: f32| (v * scale).floor() / scale;
        let up = |v: f32| (v * scale).ceil() / scale;
        let to = RectF { left: at(r.left - m), top: at(r.top - m), right: up(r.right + m), bottom: up(r.bottom + m) };
        let size = (((to.right - to.left) * scale).round().max(1.0) as u32, ((to.bottom - to.top) * scale).round().max(1.0) as u32);
        let l = self.liquid()?;
        l.put(&l.numbers, &numbers(behind, r, rad, look, scale, (to.left, to.top)));
        let t = texture(&self.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let from = behind.map_or([None, None], |b| [Some(b.sharp.clone()), Some(b.soft.clone())]);
        l.run(if behind.is_some() { &l.glass } else { &l.rim }, &from, &target(&self.dev, &t, 0, DXGI_FORMAT_B8G8R8A8_UNORM)?, size);
        let b = unsafe { self.rdc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&Self::props(false)))? };
        Ok((b, to))
    }
}


/// What Deskboxes drew over its glass: where nothing is known of what that shows (red), and where glass is
/// (green). A quarter as large as the window.
#[derive(Clone)]
pub struct Covered {
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
}

const COVERED: f32 = 0.25;

impl Gpu {
    /// For a window of `w` x `h` DIPs.
    pub(crate) fn covered(&self, (w, h): (f32, f32), scale: f32, on_it: &[RectF], glass: &[Glass]) -> R<Covered> {
        let b = self.behind_texture(rect(0.0, 0.0, w, h), scale * COVERED, |dc| {
            for g in glass {
                fill_round(dc, g.r, g.rad, rgba(0, 255, 0, 1.0))?;
            }
            // (A little more than what is drawn: soft edges, shadows under letters.)
            for r in on_it {
                let r = RectF { left: r.left - 3.0, top: r.top - 3.0, right: r.right + 3.0, bottom: r.bottom + 3.0 };
                fill_rect(dc, r, rgba(255, 255, 0, 1.0))?;
            }
            Ok(())
        })?;
        Ok(Covered { view: view(&self.dev, &b.0, None)?, size: b.1 })
    }

    /// The edge of glass at `r` over a live wallpaper, into `to` from its pixel `off` on (`size` px, the first at
    /// `first` in DIPs). `desk`: a picture of the desktop's window, `size` and where the window is in it (px).
    /// `was`: what the glass was in that picture.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn liquid_edge(&self, desk: &Desk, covered: &Covered, g: &Glass, was: &Was, look: &Recipe, scale: f32, to: &ID3D11Texture2D, off: (i32, i32), size: (u32, u32), first: (f32, f32)) -> R<()> {
        let l = self.liquid()?;
        // The glass without what is on it, and some of what is around. (A clear one in full, one that blurs half as fine.)
        let fine = scale * if look.veil[2] < 1.0 { 1.0 } else { 0.5 };
        let at = (g.r.left - AROUND, g.r.top - AROUND);
        let px = |v: f32| ((v + 2.0 * AROUND) * fine).ceil().max(2.0) as u32;
        let have = (px(g.r.right - g.r.left), px(g.r.bottom - g.r.top));
        const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let t = texture(&self.dev, have, 1, FORMAT)?;
        let seen = Behind { sharp: desk.view.clone(), soft: covered.view.clone(), size: desk.size, fine: scale, origin: (-desk.at.0 as f32 / scale, -desk.at.1 as f32 / scale), levels: 1 };
        let mut n = numbers(Some(&seen), was.r, was.rad, &was.look, fine, at);
        let (cw, ch) = (scale * COVERED / covered.size.0 as f32, scale * COVERED / covered.size.1 as f32);
        let mid = ((was.r.left + was.r.right) * 0.5, (was.r.top + was.r.bottom) * 0.5);
        n.0[20] = [cw, ch, mid.0 * cw, mid.1 * ch];
        n.0[22] = [was.shades.len().min(SHADES) as f32, 1.0 / scale, 0.0, 0.0];
        for (i, s) in was.shades.iter().take(SHADES).enumerate() {
            n.0[23 + i * 3] = [(s.r.left + s.r.right) * 0.5 - mid.0, (s.r.top + s.r.bottom) * 0.5 - mid.1, (s.r.right - s.r.left) * 0.5, (s.r.bottom - s.r.top) * 0.5];
            n.0[24 + i * 3] = s.color;
            n.0[25 + i * 3] = [s.rad, 0.0, 0.0, 0.0];
        }
        // Bare wallpaper takes the full current transform. The old interior
        // needs only the change in color, after removing the old controls.
        let short = (g.r.right - g.r.left).min(g.r.bottom - g.r.top);
        let (blur, rows) = g.material.and_then(|m| m.live(short)).unwrap_or_else(|| look.live_rows(0.35));
        n.0[LIVE..LIVE + 3].copy_from_slice(&rows);
        n.0[19][0] = 0.0;
        if let Some(m) = was.captured {
            if let Some(change) = m.live(0.0).and_then(|(_, before)| retint(before, rows)) {
                n.0[16..19].copy_from_slice(&change);
                n.0[19][0] = 1.0;
            }
        }
        l.put(&l.numbers, &n);
        l.run(&l.clean, &[Some(desk.view.clone()), Some(covered.view.clone())], &target(&self.dev, &t, 0, FORMAT)?, have);
        let b = self.behind_of(&t, have, fine, at)?;
        let mut n = numbers(Some(&b), g.r, g.rad, look, scale, (first.0 - off.0 as f32 / scale, first.1 - off.1 as f32 / scale));
        let before = was.captured.and_then(|m| m.live(0.0)).map_or(blur, |b| b.0);
        n.0[22] = [blur, was.rad, (blur * blur - before * before).max(0.0).sqrt(), 0.0];
        n.0[LIVE + 3] = [mid.0 - (g.r.left + g.r.right) * 0.5, mid.1 - (g.r.top + g.r.bottom) * 0.5, (was.r.right - was.r.left) * 0.5, (was.r.bottom - was.r.top) * 0.5];
        l.put(&l.numbers, &n);
        l.run_at(&l.edge, &[Some(b.sharp.clone()), Some(b.soft.clone())], &target(&self.dev, to, 0, DXGI_FORMAT_B8G8R8A8_UNORM)?, off, size);
        Ok(())
    }
}

/// A color over glass that can be seen through: where, how round, premultiplied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shade {
    pub r: RectF,
    pub rad: f32,
    pub color: [f32; 4],
}

/// What a piece of glass was in a picture of the desktop.
#[derive(Clone)]
pub(crate) struct Was {
    /// The part that was certainly inside the pane, in desktop coordinates.
    pub r: RectF,
    pub rad: f32,
    pub look: Recipe,
    /// What was drawn over it that can be seen through.
    pub shades: Vec<Shade>,
    /// Earlier box material baked into the desktop picture, if it changed.
    pub captured: Option<Material>,
}

/// A picture of Explorer's desktop window as it is on screen (`Watch`).
pub struct Desk {
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
    /// Where our window is in it (px).
    pub at: (i32, i32),
    /// (Its pixels stay what they are while this is held.)
    pub(crate) frame: Option<windows::Graphics::Capture::Direct3D11CaptureFrame>,
    /// When it was so.
    #[doc(hidden)]
    pub taken: Option<std::time::Instant>,
    /// What changed since the picture before (px). None: not known.
    #[doc(hidden)]
    pub changed: Option<Vec<RECT>>,
}

/// So much of what is around a piece of glass its edge can show (DIPs).
const AROUND: f32 = 24.0;

/// How many pixels a side one of `Desk::colors` stands for.
pub const COLORS: u32 = 16;

impl Desk {
    #[doc(hidden)]
    pub fn of_pixels(gpu: &Gpu, bgra: &[u8], (w, h): (u32, u32)) -> R<Desk> {
        let t = texture(&gpu.dev, (w, h), 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        unsafe { gpu.dev.GetImmediateContext()?.UpdateSubresource(&t, 0, None, bgra.as_ptr() as *const _, w * 4, 0) };
        Desk::of(gpu, &t)
    }

    pub(crate) fn of(gpu: &Gpu, t: &ID3D11Texture2D) -> R<Desk> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { t.GetDesc(&mut d) };
        Ok(Desk { view: view(&gpu.dev, t, None)?, size: (d.Width, d.Height), at: (0, 0), frame: None, taken: None, changed: None })
    }

    /// Whether what a piece of glass at `r` (px of our window) can show changed.
    pub(crate) fn changed_at(&self, r: &RECT, scale: f32) -> bool {
        let around = (AROUND * scale).ceil() as i32;
        let (x, y) = self.at;
        self.changed.as_ref().is_none_or(|all| all.iter().any(|c| c.left < r.right + x + around && c.right > r.left + x - around && c.top < r.bottom + y + around && c.bottom > r.top + y - around))
    }

    /// A copy of it. (The picture itself may not be kept long: Windows makes no new ones meanwhile.)
    pub(crate) fn copy(&self, gpu: &Gpu) -> R<Desk> {
        let to = texture(&gpu.dev, self.size, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        unsafe { gpu.dev.GetImmediateContext()?.CopySubresourceRegion(&to, 0, 0, 0, 0, &self.view.GetResource()?, 0, None) };
        let mut desk = Desk::of(gpu, &to)?;
        (desk.at, desk.taken) = (self.at, self.taken);
        Ok(desk)
    }

    /// It in small: width, height, BGRA, each pixel the middle of `COLORS` x `COLORS`. (Waits for the graphics card.)
    pub fn colors(&self, gpu: &Gpu) -> R<(u32, u32, Vec<u8>)> {
        const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
        let l = gpu.liquid()?;
        let (mut from, mut size, mut last) = (self.view.clone(), self.size, None);
        for _ in 0..COLORS.ilog2() {
            let half = (size.0.div_ceil(2), size.1.div_ceil(2));
            let t = texture(&gpu.dev, half, 1, FORMAT)?;
            l.put(&l.step, &[1.0 / half.0 as f32, 1.0 / half.1 as f32, 1.0 / size.0 as f32, 1.0 / size.1 as f32]);
            l.run(&l.down, &[Some(from)], &target(&gpu.dev, &t, 0, FORMAT)?, half);
            from = view(&gpu.dev, &t, None)?;
            (size, last) = (half, Some(t));
        }
        let mut d = D3D11_TEXTURE2D_DESC::default();
        let t = last.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
        unsafe {
            t.GetDesc(&mut d);
            (d.Usage, d.BindFlags, d.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            let mut read = None;
            gpu.dev.CreateTexture2D(&d, None, Some(&mut read))?;
            let read = read.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            l.ctx.CopyResource(&read, &t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            l.ctx.Map(&read, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut px = Vec::with_capacity((size.0 * size.1 * 4) as usize);
            for y in 0..size.1 {
                px.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), size.0 as usize * 4));
            }
            l.ctx.Unmap(&read, 0);
            Ok((size.0, size.1, px))
        }
    }
}

/// What the shader is told. `origin`: where its first pixel is (DIPs).
fn numbers(behind: Option<&Behind>, r: RectF, rad: f32, look: &Recipe, scale: f32, origin: (f32, f32)) -> Numbers {
    let (w, h) = ((r.right - r.left).max(0.01), (r.bottom - r.top).max(0.01));
    let mid = (r.left + w * 0.5, r.top + h * 0.5);
    let px = 1.0 / scale;
    let (fine, size, first, levels) = behind.map_or((1.0, (1, 1), (0.0, 0.0), 1), |b| (b.fine, b.size, b.origin, b.levels));
    let (iw, ih) = (fine / size.0 as f32, fine / size.1 as f32);
    let cos = |deg: f32| deg.to_radians().cos();
    let s = look;
    let first_ones = [
        [px, px, origin.0 - mid.0, origin.1 - mid.1],
        [w * 0.5, h * 0.5, rad.min(w * 0.5).min(h * 0.5).max(0.01), s.oval],
        [iw, ih, (mid.0 - first.0) * iw, (mid.1 - first.1) * ih],
        [fine, levels as f32, px, if s.early { 1.0 } else { 0.0 }],
        [s.inner.0, s.inner.1, s.outer.0, s.outer.1],
        s.blur,
        s.cloud,
        s.face,
        [s.wash.0, s.wash.0, s.wash.0, s.wash.1],
        [s.bleed.0, s.bleed.0.min(160.0), s.bleed.1, if s.bleed_tone[0] > 0.5 { 1.0 } else { 0.0 }],
        [s.bleed_tone[0], s.bleed_tone[1], s.bleed_tone[2], s.outer.2],
        // (Finer on screens with many pixels, as there.)
        [s.line.0, if px < 0.5 { -0.3 } else { -0.25 }, if px < 0.5 { 1.5 * px } else { px }, s.line.1],
        [cos(s.shine), cos(s.shine * 0.65), 1.0, 1.0],
        [s.gleam[0], s.gleam[1], s.gleam[2], 0.0],
        [4.0, 5.0, 8.0, s.ring],
        [s.shadow.1, 8.0, s.shadow.0, 1.0],
        s.tint.0[0],
        s.tint.0[1],
        s.tint.0[2],
        [s.tint.1, 0.0, 0.0, 0.0],
        [0.0; 4],
        [s.veil[0], s.veil[1], s.veil[2], VEIL],
        [0.0; 4],
    ];
    let mut n = Numbers([[0.0; 4]; LIVE + 4]);
    n.0[..first_ones.len()].copy_from_slice(&first_ones);
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is behind, light glass, dark glass.
    type Seen = ((u8, u8, u8), (u8, u8, u8), (u8, u8, u8));
    /// Large pieces of iOS 27's own glass over plain colors (simulator, captures of flutter_liquid_glass),
    /// at two places of Apple's slider.
    const SEEN: &[(f32, &[Seen])] = &[
        (0.5, &[
            ((239, 68, 68), (255, 155, 155), (244, 68, 68)), ((234, 179, 8), (255, 226, 56), (173, 128, 0)), ((34, 197, 94), (96, 255, 155), (17, 161, 70)),
            ((59, 130, 246), (137, 207, 255), (51, 121, 234)), ((168, 85, 247), (248, 167, 255), (164, 81, 243)), ((0, 0, 0), (136, 136, 136), (32, 32, 32)),
            ((115, 115, 115), (196, 196, 196), (111, 111, 111)), ((221, 221, 221), (243, 243, 243), (128, 128, 128)), ((255, 255, 255), (254, 254, 254), (121, 122, 121)),
        ]),
        (1.0, &[
            ((239, 68, 68), (255, 191, 191), (153, 48, 48)), ((234, 179, 8), (255, 238, 105), (111, 84, 0)), ((34, 197, 94), (140, 255, 185), (16, 103, 48)),
            ((59, 130, 246), (175, 227, 255), (38, 79, 146)), ((0, 0, 0), (184, 184, 184), (32, 32, 32)), ((255, 255, 255), (255, 254, 254), (85, 85, 85)),
        ]),
    ];

    #[test]
    fn it_has_the_colors_of_apples_glass() {
        // (Those were 150 points high.)
        for (amount, colors) in SEEN {
            for (behind, light, dark) in *colors {
                for (on_light, want) in [(true, light), (false, dark)] {
                    let c = Recipe::regular(150.0, on_light, *amount).tone(rgba(behind.0, behind.1, behind.2, 1.0));
                    for (have, want) in [(c.r, want.0), (c.g, want.1), (c.b, want.2)] {
                        let want: u8 = want;
                        assert!((have * 255.0 - f32::from(want)).abs() <= 2.6, "{behind:?} light {on_light} at {amount}: {:?}, not {want}", (c.r * 255.0, c.g * 255.0, c.b * 255.0));
                    }
                }
            }
        }
        // Clear glass: the same on light and dark, wherever Apple's slider is.
        for (behind, want) in [((239, 68, 68), (255, 93, 93)), ((34, 197, 94), (52, 224, 115)), ((0, 0, 0), (32, 32, 32)), ((153, 153, 153), (178, 178, 178))] {
            let c = Recipe::new(150.0, true, 0.0).tone(rgba(behind.0, behind.1, behind.2, 1.0));
            assert!([(c.r, want.0), (c.g, want.1), (c.b, want.2)].iter().all(|(h, w): &(f32, u8)| (h * 255.0 - f32::from(*w)).abs() <= 1.0), "{behind:?}: {c:?}");
        }
    }

    #[test]
    fn the_slider_has_no_steps() {
        for (light, own) in [(true, None), (false, None), (false, Some((160, 30, 40)))] {
            for behind in [rgba(0, 0, 0, 1.0), rgba(255, 255, 255, 1.0), rgba(200, 120, 20, 1.0)] {
                let at = |i: i32| Recipe::new(200.0, light, i as f32 / 100.0).colored(own).tone(behind);
                for i in 0..100 {
                    let (a, b) = (at(i), at(i + 1));
                    let step = (a.r - b.r).abs().max((a.g - b.g).abs()).max((a.b - b.b).abs()) * 255.0;
                    assert!(step < 4.0, "light {light} {own:?} over {behind:?}: {step} at {i} %");
                }
            }
        }
    }

    #[test]
    fn frosted_shows_less() {
        for light in [true, false] {
            let apart = |a: f32| {
                let r = Recipe::new(200.0, light, a);
                let (x, y) = (r.tone(rgba(220, 160, 40, 1.0)), r.tone(rgba(20, 30, 90, 1.0)));
                (x.r - y.r).abs() + (x.g - y.g).abs() + (x.b - y.b).abs()
            };
            assert!(apart(0.0) > apart(0.5) && apart(0.5) > apart(1.0) * 1.3, "{} {} {}", apart(0.0), apart(0.5), apart(1.0));
        }
    }

    fn drawn(gpu: &Gpu, behind: &Behind, r: RectF, look: &Recipe) -> (Vec<u8>, usize, RectF) {
        let (b, to) = gpu.liquid_glass(behind, r, 20.0, look, 1.0).unwrap();
        let (w, _, px) = gpu.pixels_of(&b).unwrap();
        (px, w as usize, to)
    }

    #[test]
    fn it_is_drawn_as_worked_out() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let c = rgba(90, 140, 60, 1.0);
        let behind = gpu.behind(rect(0.0, 0.0, 500.0, 400.0), 1.0, |dc| { unsafe { dc.d2d().Clear(Some(&c)) }; Ok(()) }).unwrap();
        for look in [Recipe::new(200.0, false, 0.0), Recipe::new(200.0, false, 0.5), Recipe::new(200.0, true, 1.0), Recipe::new(200.0, false, 0.3).colored(Some((150, 20, 30)))] {
            let r = rect(100.0, 100.0, 300.0, 200.0);
            let (px, w, to) = drawn(&gpu, &behind, r, &look);
            let at = |x: f32, y: f32| { let i = ((y - to.top) as usize * w + (x - to.left) as usize) * 4; [px[i + 2], px[i + 1], px[i], px[i + 3]] };
            let (mid, want) = (at(250.0, 200.0), look.tone(c));
            assert!([(mid[0], want.r), (mid[1], want.g), (mid[2], want.b)].iter().all(|(h, w)| (f32::from(*h) - w * 255.0).abs() <= 1.6) && mid[3] == 255, "{mid:?}, not {want:?}");
            // Nothing far outside, and light along the upper edge.
            assert_eq!(at(to.left, to.top)[3], 0);
            assert!(at(250.0, 100.0)[1] > mid[1] + 8, "{:?} at the edge, {mid:?} in the middle", at(250.0, 100.0));
        }
    }

    #[test]
    fn frosting_increases_continuously() {
        for short in [48.0, 112.0, 160.0] {
            let mut last = 0.0;
            for step in 0..=100 {
                let r = Recipe::new(short, false, step as f32 / 100.0);
                let blur = r.in_one(0.35).0;
                assert!((last..=last + 0.5).contains(&blur), "{short} at {step}%: {last} to {blur}");
                last = blur;
            }
        }
    }

    #[test]
    fn a_rolling_box_keeps_the_same_glass_as_an_open_surface_of_its_size() {
        for light in [true, false] {
            for clear in [0, 25, 50, 75, 100] {
                let glass = Material { clear, ..Material::new(Kind::Liquid, light, None) };
                let card = glass.liquid(160.0);
                assert_eq!(glass.for_box(240.0).liquid(36.0), card);
                assert_eq!(glass.for_box(240.0).liquid(240.0), card);
            }
        }
    }

    #[test]
    fn switching_glass_tabs_keeps_the_picture_and_the_open_size() {
        let start = Material::new(Kind::Liquid, false, Some((94, 46, 156))).for_box(240.0);
        let dark = rgba(20, 32, 54, 1.0);
        let bright = rgba(180, 216, 226, 1.0);
        for tint in [None, Some((35, 107, 46)), Some((215, 232, 248))] {
            let end = Material::new(Kind::Liquid, false, tint).for_box(240.0);
            let at = |left: u8| end.fading_from(start, f32::from(left) / 255.0).liquid(36.0).unwrap();
            let blur = start.liquid(240.0).unwrap().in_one(0.35).0;
            let mut last = end.liquid(240.0).unwrap().tone(bright);
            let delta = |a: Color, b: Color| (a.r - b.r).abs().max((a.g - b.g).abs()).max((a.b - b.b).abs());
            for left in 0..=255 {
                let r = at(left);
                let c = r.tone(bright);
                assert!(delta(c, r.tone(dark)) > 0.12, "wallpaper lost at {left}");
                assert!(delta(c, last) < 0.012, "jump at {left}: {last:?} to {c:?}");
                assert!((r.in_one(0.35).0 - blur).abs() < 0.001);
                last = c;
            }
            assert!(delta(last, start.liquid(240.0).unwrap().tone(bright)) < 0.001);
        }
    }

    #[test]
    fn switching_frosting_never_repaints_the_old_tab_with_the_new_blur() {
        let frosted = Material::new(Kind::Liquid, false, None).for_box(244.0).cleared(Some(0.0));
        for tint in [None, Some((35, 107, 46))] {
            let other = Material::new(Kind::Liquid, false, tint).for_box(244.0);
            let behind = rgba(104, 81, 26, 1.0);
            for (start, end) in [(other, frosted), (frosted, other)] {
                let frame = |left| end.fading_from(start, left).liquid(244.0).unwrap();
                assert_eq!(frame(1.0), start.liquid(244.0).unwrap());
                assert_eq!(frame(0.0), end.liquid(244.0).unwrap());
                let mut last = frame(1.0);
                for i in 1..=255 {
                    let t = i as f32 / 255.0;
                    let r = frame(1.0 - t);
                    let back = start.fading_from(end, t).liquid(244.0).unwrap();
                    let delta = |a: Color, b: Color| (a.r - b.r).abs().max((a.g - b.g).abs()).max((a.b - b.b).abs());
                    assert!(delta(r.tone(behind), last.tone(behind)) < 0.01);
                    assert!(delta(r.tone(behind), back.tone(behind)) < 0.0001);
                    assert!((r.in_one(0.35).0 - last.in_one(0.35).0).abs() < 0.1);
                    assert!((r.blur[0] - last.blur[0]).abs() < 0.1);
                    last = r;
                }
            }
        }
    }

    #[test]
    fn glass_is_lit_from_above_and_below_on_both_paths() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let gray = rgba(80, 80, 80, 1.0);
        let r = rect(80.0, 80.0, 320.0, 180.0);
        let bg = gpu.behind(rect(0.0, 0.0, 480.0, 340.0), 1.0, |dc| { unsafe { dc.d2d().Clear(Some(&gray)) }; Ok(()) }).unwrap();
        let look = Recipe::new(160.0, false, 0.5);
        let live = gpu.liquid_rim(r, 22.0, &look, 1.0).unwrap();
        let still = gpu.liquid_glass(&bg, r, 22.0, &look, 1.0).unwrap();
        for (bmp, to) in [live, still] {
            let (w, _, px) = gpu.pixels_of(&bmp).unwrap();
            let at = |x: i32, y: i32| px[((y - to.top as i32) * w as i32 + x - to.left as i32) as usize * 4] as i32;
            for y in [80, 259] {
                assert!((at(128, y) - at(352, y)).abs() <= 2);
                let gain = at(128, y) - at(128, 150);
                assert!((14..=52).contains(&gain), "rim brightness changed by {gain} at {y}");
            }
            assert!((at(128, 92) - at(128, 150)).abs() < 3);
        }
    }

    #[test]
    fn its_edge_bends_what_is_behind() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        // A white band 24 to 30 below the glass' upper edge: it is seen there, and once more close to the edge.
        let behind = gpu.behind(rect(0.0, 0.0, 500.0, 400.0), 1.0, |dc| { unsafe { dc.d2d().Clear(Some(&rgba(0, 0, 0, 1.0))) }; fill_rect(dc, rect(0.0, 124.0, 500.0, 6.0), rgba(255, 255, 255, 1.0)) }).unwrap();
        let (px, w, to) = drawn(&gpu, &behind, rect(100.0, 100.0, 300.0, 200.0), &Recipe::new(200.0, false, 0.0));
        let row = |y: i32| px[((y as f32 - to.top) as usize * w + (250.0 - to.left) as usize) * 4];
        assert!(row(104) > 150 && row(112) < 60 && row(127) > 200 && row(140) < 60, "{:?}", (100..140).map(row).collect::<Vec<_>>());
    }

    #[test]
    fn live_edges_bend_visible_stripes_but_not_covered_text_or_the_previous_edge() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let size = (320, 160);
        let all = rect(0.0, 0.0, 400.0, 240.0);
        let r = rect(40.0, 40.0, 320.0, 160.0);
        let g = Glass { r, clip: all, rad: 22.0, blur: 16.0, mask: None, material: None, opacity: 1.0 };
        let to = texture(&gpu.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
        // Two bright stripes on a dark desktop. Only the left one belongs to the wallpaper.
        // On the right a label hides it. The previous edge is bright across both halves.
        let mut pixels = vec![0u8; 400 * 240 * 4];
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            let y = i / 400;
            let bright = (40..56).contains(&y) || (64..76).contains(&y);
            p.copy_from_slice(if bright { &[255; 4] } else { &[0, 0, 0, 255] });
        }
        let desk = Desk::of_pixels(&gpu, &pixels, (400, 240)).unwrap();
        let covered = gpu.covered((400.0, 240.0), 1.0, &[rect(200.0, 56.0, 150.0, 44.0)], &[g.clone()]).unwrap();
        for frost in [0.0, 0.5, 1.0] {
            let look = Recipe::new(160.0, false, frost);
            let was = Was { r, rad: g.rad, look, shades: vec![], captured: None };
            gpu.liquid_edge(&desk, &covered, &g, &was, &look, 1.0, &to, (0, 0), size, (r.left, r.top)).unwrap();
            let b = unsafe { gpu.rdc.CreateBitmapFromDxgiSurface(&to.cast::<IDXGISurface>().unwrap(), Some(&Gpu::props(false))).unwrap() };
            let (_, _, px) = gpu.pixels_of(&b).unwrap();
            let at = |x: usize, y: usize, channel: usize| px[(y * 320 + x) * 4 + channel];
            assert!(at(80, 3, 0) > 160, "the visible stripe should bend at {frost}");
            assert!(at(240, 3, 3) < 8, "show the compositor through the gap at {frost}");
            assert!(at(80, 10, 0) < 12, "do not repeat the previous edge at {frost}");
        }
        // A short word over the edge is a gap that what is beside it fills. (It broke the edge into dashes.)
        let word = gpu.covered((400.0, 240.0), 1.0, &[rect(120.0, 40.0, 22.0, 60.0)], &[g.clone()]).unwrap();
        let look = Recipe::new(160.0, false, 0.5);
        let was = Was { r, rad: g.rad, look, shades: vec![], captured: None };
        gpu.liquid_edge(&desk, &word, &g, &was, &look, 1.0, &to, (0, 0), size, (r.left, r.top)).unwrap();
        let b = unsafe { gpu.rdc.CreateBitmapFromDxgiSurface(&to.cast::<IDXGISurface>().unwrap(), Some(&Gpu::props(false))).unwrap() };
        let px = gpu.pixels_of(&b).unwrap().2;
        let (open, under) = (&px[(3 * 320 + 40) * 4..][..4], &px[(3 * 320 + 91) * 4..][..4]);
        assert!(under[3] as f32 > 0.6 * open[3] as f32 && under[0] as f32 > 0.25 * open[0] as f32, "{open:?} beside, {under:?} under the word");
        // All of the glass covered (a selection being dragged over it): the plain glass shows, not the white around it.
        let pixels = vec![255u8; 400 * 240 * 4];
        let white = Desk::of_pixels(&gpu, &pixels, (400, 240)).unwrap();
        let all_of_it = gpu.covered((400.0, 240.0), 1.0, &[r], &[g.clone()]).unwrap();
        gpu.liquid_edge(&white, &all_of_it, &g, &was, &look, 1.0, &to, (0, 0), size, (r.left, r.top)).unwrap();
        let b = unsafe { gpu.rdc.CreateBitmapFromDxgiSurface(&to.cast::<IDXGISurface>().unwrap(), Some(&Gpu::props(false))).unwrap() };
        let px = gpu.pixels_of(&b).unwrap().2;
        // (But in the last pixel or two, which is beside it.)
        let most = (3..157).flat_map(|y| (3..317).map(move |x| (y * 320 + x) * 4 + 3)).filter(|i| { let (x, y) = (i / 4 % 320, i / 4 / 320); (24..296).contains(&x) || (24..136).contains(&y) }).map(|i| px[i]).max().unwrap();
        assert!(most < 26, "{most} of what is around shows");
    }

    #[test]
    fn a_picture_of_one_tab_becomes_one_of_the_other() {
        let tab = |tint, clear| Material::new(Kind::Liquid, false, tint).for_box(244.0).cleared(clear);
        let through = |m: [[f32; 4]; 3], c: [f32; 3]| m.map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + r[3]);
        let lights = [[1.0, 0.55, 0.05], [0.9, 0.8, 0.2], [0.2, 0.3, 0.1], [0.05, 0.05, 0.05], [0.1, 0.2, 0.9], [0.8, 0.1, 0.3]];
        let tabs = [tab(None, Some(0.0)), tab(None, Some(0.7)), tab(Some((35, 107, 46)), None), tab(Some((94, 46, 156)), None), tab(Some((163, 42, 110)), Some(0.6))];
        for a in tabs {
            for b in tabs {
                let ((_, old), (_, now)) = (a.live(0.0).unwrap(), b.live(0.0).unwrap());
                let change = retint(old, now).unwrap();
                for w in lights {
                    let (got, want) = (through(change, through(old, w)), through(now, w));
                    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.002), "{a:?} to {b:?} over {w:?}: {got:?}, not {want:?}");
                }
            }
        }
    }

    #[test]
    fn little_seen_through_a_dark_tab_is_not_made_strong() {
        let tab = |tint, clear| Material::new(Kind::Liquid, false, tint).for_box(244.0).cleared(Some(clear));
        let (green, plain) = (tab(Some((35, 107, 46)), 0.0), tab(None, 0.7));
        assert_eq!((sure(green, plain), sure(plain, green), sure(plain, plain)), (0.0, 1.0, 1.0));
        // (As it was: whatever little is seen through it, nothing is made stronger.)
        assert_eq!(sure(green, green), 1.0);
        // On the way its edge gives way to the glass under it, and no step of that can be seen: how much of the
        // wallpaper comes through by then, of 255 levels.
        for start in [green, tab(Some((35, 107, 46)), 0.2), tab(Some((163, 42, 110)), 0.4)] {
            let mut last = 1.0;
            for i in 0..=100 {
                let now = plain.fading_from(start, 1.0 - i as f32 / 100.0);
                let k = sure(start, now);
                let seen = (last - k) * chroma(&now.live(0.0).unwrap().1) * 255.0;
                assert!(k <= last && seen < 6.0, "{i}: {last} to {k}, {seen} levels");
                last = k;
            }
        }
    }

    #[test]
    fn only_glass_near_what_changed_is_bent_anew() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let mut desk = Desk::of_pixels(&gpu, &vec![0; 400 * 300 * 4], (400, 300)).unwrap();
        desk.at = (10, 0);
        let px = |l, t, r, b| RECT { left: l, top: t, right: r, bottom: b };
        let glass = px(100, 100, 200, 200);
        assert!(desk.changed_at(&glass, 1.0), "not known what changed");
        desk.changed = Some(vec![px(300, 0, 400, 50)]);
        assert!(!desk.changed_at(&glass, 1.0));
        // (Its edge shows some of what is around it.)
        desk.changed = Some(vec![px(300, 0, 400, 50), px(220, 150, 260, 160)]);
        assert!(desk.changed_at(&glass, 1.0));
        // A copy of it that is kept is as large and in the same place.
        let kept = desk.copy(&gpu).unwrap();
        assert_eq!((kept.size, kept.at, kept.taken), (desk.size, desk.at, desk.taken));
    }

    #[test]
    fn a_delayed_desktop_frame_does_not_leave_the_old_tab_color_on_the_rim() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let size = (312, 244);
        let all = rect(0.0, 0.0, 400.0, 332.0);
        let r = rect(44.0, 44.0, 312.0, 244.0);
        let g = Glass { r, clip: all, rad: 22.0, blur: 16.0, mask: None, material: None, opacity: 1.0 };
        let to = texture(&gpu.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
        let covered = gpu.covered((400.0, 332.0), 1.0, &[], &[g.clone()]).unwrap();
        let tab = |tint| Material::new(Kind::Liquid, false, tint).for_box(244.0);
        let green = tab(Some((35, 107, 46)));
        let plain = tab(None).cleared(Some(0.0));
        // A uniform wallpaper isolates the tint. A refracted pixel must
        // match the center, even if the capture predates the entire fade.
        let color = |m: Material| {
            let (_, rows) = m.live(244.0).unwrap();
            rows.map(|[r, g, b, d]| (112.0 * r + 71.0 * g + 37.0 * b + 255.0 * d).round() as u8)
        };
        for (start, end) in [(green, plain), (plain, green), (tab(Some((153, 30, 42))), tab(Some((33, 54, 144))))] {
            let [red, green, blue] = color(start);
            let pixels = [blue, green, red, 255].repeat(400 * 332);
            let desk = Desk::of_pixels(&gpu, &pixels, (400, 332)).unwrap();
            for left in [1.0, 0.75, 0.5, 0.25, 0.0] {
                let now = end.fading_from(start, left);
                let pane = Glass { material: Some(now), ..g.clone() };
                let look = now.liquid(244.0).unwrap();
                let was = Was { r, rad: g.rad, look, shades: vec![], captured: Some(start) };
                gpu.liquid_edge(&desk, &covered, &pane, &was, &look, 1.0, &to, (0, 0), size, (r.left, r.top)).unwrap();
                let b = unsafe { gpu.rdc.CreateBitmapFromDxgiSurface(&to.cast::<IDXGISurface>().unwrap(), Some(&Gpu::props(false))).unwrap() };
                let pixels = gpu.pixels_of(&b).unwrap().2;
                let [red, green, blue] = color(now);
                for (x, y) in [(156, 4), (156, 239), (4, 122), (307, 122)] {
                    let i = (y * 312 + x) * 4;
                    let rim = &pixels[i..i + 4];
                    let expected = [blue, green, red, 255];
                    assert!(rim.iter().zip(expected).all(|(v, e)| v.abs_diff(e) <= 2), "at {left}: {rim:?} vs {expected:?}");
                }
            }
        }
    }

    #[test]
    fn curved_translucent_controls_leave_no_dark_marks_in_live_edges() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let size = (320, 160);
        let all = rect(0.0, 0.0, 400.0, 240.0);
        let r = rect(40.0, 40.0, 320.0, 160.0);
        let g = Glass { r, clip: all, rad: 22.0, blur: 16.0, mask: None, material: None, opacity: 1.0 };
        let to = texture(&gpu.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
        let covered = gpu.covered((400.0, 240.0), 1.0, &[], &[g.clone()]).unwrap();
        let look = Recipe::new(160.0, false, 0.5);
        let capture = |overlay: bool| {
            let track = rect(220.0, 52.0, 40.0, 20.0);
            let pixels = gpu.render_pixels(400, 240, 1.0, (0.0, 0.0), |dc| {
                fill_rect(dc, all, rgba(42, 42, 42, 1.0))?;
                if overlay {
                    fill_round(dc, track, 10.0, rgba(255, 255, 255, 0.45))?;
                }
                Ok(())
            }).unwrap();
            let desk = Desk::of_pixels(&gpu, &pixels, (400, 240)).unwrap();
            let shades = if overlay { vec![Shade { r: track, rad: 10.0, color: [0.45; 4] }] } else { vec![] };
            let was = Was { r, rad: g.rad, look, shades, captured: None };
            gpu.liquid_edge(&desk, &covered, &g, &was, &look, 1.0, &to, (0, 0), size, (r.left, r.top)).unwrap();
            let b = unsafe { gpu.rdc.CreateBitmapFromDxgiSurface(&to.cast::<IDXGISurface>().unwrap(), Some(&Gpu::props(false))).unwrap() };
            gpu.pixels_of(&b).unwrap().2
        };
        let (plain, with) = (capture(false), capture(true));
        let worst = plain.chunks_exact(4).zip(with.chunks_exact(4)).enumerate().map(|(i, (a, b))| {
            let over = |p: &[u8]| i32::from(p[0]) + (255 - i32::from(p[3])) * 42 / 255;
            ((over(a) - over(b)).abs(), i % 320, i / 320)
        }).max().unwrap();
        assert!(worst.0 <= 3, "the curved end was refracted: {worst:?}");
    }

    #[test]
    fn growing_search_keeps_the_same_light_at_the_edge() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let size = (560, 48);
        let all = rect(0.0, 0.0, 640.0, 144.0);
        let to = texture(&gpu.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
        for frost in [0.0, 0.5, 1.0] {
            let m = Material::new(Kind::Liquid, false, None).cleared(Some(1.0 - frost));
            let pane = |w: f32, h: f32| Glass { r: rect(320.0 - w / 2.0, 96.0 - h, w, h), clip: all, rad: h / 2.0, blur: m.blur(), mask: None, material: Some(m), opacity: 1.0 };
            let g = pane(560.0, 48.0);
            let look = m.liquid(48.0).unwrap();
            let (blur, rows) = look.in_one(m.behind());
            // A narrow light behind the right end. In the first capture that
            // end is bare wallpaper. In the next, Windows has blurred it.
            let capture = |old: Glass| {
                let mut pixels = vec![0u8; 640 * 144 * 4];
                for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
                    let x = (i % 640) as f32 + 0.5;
                    let y = (i / 640) as f32 + 0.5;
                    let inside = x > old.r.left && x < old.r.right && y > old.r.top && y < old.r.bottom;
                    let var = 100.0 + if inside { blur * blur } else { 0.0 };
                    let d = (x - 524.0).powi(2) + (y - 85.0).powi(2);
                    let light = 0.04 + 0.86 * 100.0 / var * (-0.5 * d / var).exp();
                    let v = if inside { rows[0][..3].iter().sum::<f32>() * light + rows[0][3] } else { light };
                    p.copy_from_slice(&[(v * 255.0).round() as u8; 4]);
                    p[3] = 255;
                }
                let desk = Desk::of_pixels(&gpu, &pixels, (640, 144)).unwrap();
                let was = Was { r: old.r, rad: old.rad, look: m.liquid(old.rad * 2.0).unwrap(), shades: vec![], captured: None };
                let covered = gpu.covered((640.0, 144.0), 1.0, &[], &[old]).unwrap();
                gpu.liquid_edge(&desk, &covered, &g, &was, &look, 1.0, &to, (0, 0), size, (g.r.left, g.r.top)).unwrap();
                let b = unsafe { gpu.rdc.CreateBitmapFromDxgiSurface(&to.cast::<IDXGISurface>().unwrap(), Some(&Gpu::props(false))).unwrap() };
                let (_, _, px) = gpu.pixels_of(&b).unwrap();
                // Composite the premultiplied edge over the same blurred light.
                (0..12).map(|i| {
                    let y = 95 - i;
                    let offset = ((y - 48) * 560 + 484) * 4;
                    let var = 100.0 + blur * blur;
                    let light = 0.04 + 86.0 / var * (-0.5 * (y as f32 + 0.5 - 85.0).powi(2) / var).exp();
                    let base = rows[0][..3].iter().sum::<f32>() * light + rows[0][3];
                    f32::from(px[offset]) + base * f32::from(255 - px[offset + 3])
                }).collect::<Vec<_>>()
            };
            let growing = capture(pane(220.0, 32.0));
            let open = capture(g.clone());
            let jump = growing.iter().zip(&open).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(jump < 18.0, "frost {frost}: jump of {jump} from {growing:?} to {open:?}");
        }
    }

    #[test]
    fn one_layer_has_its_tone_where_it_lies() {
        for light in [false, true] {
            for a in [0.0, 0.05, 0.3, 0.5, 0.75, 1.0] {
                let l = Recipe::new(164.0, light, a);
                for behind in [0.08, 0.2, 0.35, 0.5, 0.7, 0.9] {
                    let (_, rows) = l.in_one(behind);
                    let mut off = vec![];
                    for i in -3..=3 {
                        let v = (behind + i as f32 * 0.045).clamp(0.0, 1.0);
                        for c in [[v, v, v], [v * 1.15, v * 0.95, v * 0.8], [v * 0.8, v, v * 1.2]].map(|c| c.map(|x| x.min(1.0))) {
                            let want = l.tone(Color { r: c[0], g: c[1], b: c[2], a: 1.0 });
                            let got = rows.map(|k| (k[0] * c[0] + k[1] * c[1] + k[2] * c[2] + k[3]).clamp(0.0, 1.0));
                            off.push([want.r - got[0], want.g - got[1], want.b - got[2]].iter().map(|d| d.abs() * 85.0).sum::<f32>());
                        }
                    }
                    let mean = off.iter().sum::<f32>() / off.len() as f32;
                    assert!(mean < 7.0, "light {light}, slider {a}, behind {behind}: {mean:.1} of 255 off");
                }
            }
        }
    }
}
