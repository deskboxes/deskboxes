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
    /// How far red and blue come apart at the edge of a lens (DIPs).
    split: f32,
    /// Corners that begin early and turn slowly, as Apple's; else arcs, as Windows'.
    pub early: bool,
}

/// A lens that lies on something and bends it (`Dc::lens`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LensLook {
    /// How far it is lifted, from 0 (it is not there) to 1.
    pub lift: f32,
    /// The thumb of a slider or a switch; else what marks the open one of some tabs.
    pub thumb: bool,
    pub light: bool,
}

/// How far beside a lens its picture reaches (its shadow).
pub(crate) const LENS_ROOM: f32 = 12.0;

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
            split: b.split,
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

    /// Such a lens, `short` DIPs on its shorter side.
    pub(crate) fn lens(short: f32, look: &LensLook) -> Recipe {
        let (m, k) = (short.max(1.0), look.lift.clamp(0.0, 1.0));
        let was = [1.0, 1.0, 0.0];
        let light: [f32; 3] = [1.2666, 1.3334, 0.2];
        Recipe {
            // (Tabs: 17.5 over 11.2 there, where it is 44 high.)
            inner: if look.thumb { (-0.3 * m * k, 0.18 * m) } else { (-0.4 * m * k, 0.255 * m) },
            face: [if look.thumb { 0.1 * k } else { 0.0 }, 1.0, 1.0, 1.0],
            shine: Recipe::shine(m),
            gleam: std::array::from_fn(|i| on(was[i], light[i], k)),
            ring: k * if !look.thumb { 0.1 } else if look.light { 0.15 } else { 0.4 },
            shadow: (0.14 * k, 5.0),
            split: if look.thumb { 0.0 } else { m / 42.0 * k },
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

    /// How far around the glass its picture reaches (the shadow, the line).
    pub fn margin(&self) -> f32 {
        if self.shadow.0 > 0.0 { self.shadow.1 * 2.0 + 8.0 } else { 2.0 }
    }

    /// How far beside the glass things behind it count (for the size of the picture of that).
    pub fn reach(&self) -> f32 {
        (self.outer.0 + 2.0 * self.blur[3]).max(3.0 * self.cloud[0]).max(self.bleed.0)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Numbers([[f32; 4]; 21]);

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
    copied: ID3D11PixelShader,
    lens: ID3D11PixelShader,
    dev: ID3D11Device,
    numbers: ID3D11Buffer,
    step: ID3D11Buffer,
    lin: ID3D11SamplerState,
    flat: ID3D11RasterizerState,
}

impl Liquid {
    fn new(dev: &ID3D11Device) -> R<Liquid> {
        unsafe {
            let (mut vs, mut down, mut glass, mut copied, mut lens, mut lin, mut flat) = (None, None, None, None, None, None, None);
            dev.CreateVertexShader(include_bytes!("liquid_vs.cso"), None, Some(&mut vs))?;
            dev.CreatePixelShader(include_bytes!("liquid_down.cso"), None, Some(&mut down))?;
            dev.CreatePixelShader(include_bytes!("liquid_glass.cso"), None, Some(&mut glass))?;
            dev.CreatePixelShader(include_bytes!("liquid_copied.cso"), None, Some(&mut copied))?;
            dev.CreatePixelShader(include_bytes!("liquid_lens.cso"), None, Some(&mut lens))?;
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
                copied: copied.ok_or_else(|| got("no shader for copies"))?,
                lens: lens.ok_or_else(|| got("no lens shader"))?,
                dev: dev.clone(),
                numbers: buffer(std::mem::size_of::<Numbers>())?,
                step: buffer(16)?,
                lin: lin.ok_or_else(|| got("no sampler"))?,
                flat: flat.ok_or_else(|| got("no rasterizer"))?,
            })
        }
    }

    /// Draw one shader over all of `to` (`size` px).
    fn run(&self, shader: &ID3D11PixelShader, from: &[Option<ID3D11ShaderResourceView>], to: &ID3D11RenderTargetView, size: (u32, u32)) {
        unsafe {
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            c.RSSetState(&self.flat);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: size.0 as f32, Height: size.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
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

    /// `Gpu::behind_of`.
    fn behind_of(&self, t: &ID3D11Texture2D, size: (u32, u32), fine: f32, origin: (f32, f32)) -> R<Behind> {
        let first = (half(size.0), half(size.1));
        let levels = 32 - first.0.max(first.1).leading_zeros();
        let soft = texture(&self.dev, first, levels, SOFT)?;
        let b = Behind { sharp: view(&self.dev, t, None)?, soft: view(&self.dev, &soft, None)?, size, fine, origin, levels };
        self.soften(&b)?;
        Ok(b)
    }

    /// Blur what is behind anew, level by level.
    fn soften(&self, b: &Behind) -> R<()> {
        let soft: ID3D11Texture2D = unsafe { b.soft.GetResource()?.cast()? };
        let (mut from, mut have) = (b.sharp.clone(), b.size);
        for level in 0..b.levels {
            let want = (half(have.0), half(have.1));
            self.put(&self.step, &[1.0 / want.0 as f32, 1.0 / want.1 as f32, 1.0 / have.0 as f32, 1.0 / have.1 as f32]);
            self.run(&self.down, &[Some(from), None], &target(&self.dev, &soft, level, SOFT)?, want);
            let d = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: SOFT,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: level, MipLevels: 1 } },
            };
            from = view(&self.dev, &soft, Some(&d))?;
            have = want;
        }
        Ok(())
    }

    /// Bend what `dc` has drawn so far by a lens at `r` (DIPs, corners rounded by `rad`), of it only what is in `part`.
    /// `xf`: from DIPs to the pixels of what is drawn on. (Not inside a layer: what is in that is not there yet.)
    pub(crate) fn bend_drawn(&self, dc: &ID2D1DeviceContext, xf: &Matrix3x2, part: &RectF, r: RectF, rad: f32, look: &LensLook) -> R<()> {
        let scale = xf.M11;
        let to = |v: f32, by: f32| v * scale + by;
        let all = list::meet(&RectF { left: r.left - LENS_ROOM, top: r.top - LENS_ROOM, right: r.right + LENS_ROOM, bottom: r.bottom + LENS_ROOM }, part);
        unsafe {
            dc.Flush(None, None)?;
            let on: IDXGISurface2 = dc.GetTarget()?.cast::<ID2D1Bitmap1>()?.GetSurface()?.cast()?;
            let mut sub = 0;
            let from: ID3D11Texture2D = on.GetResource(&mut sub)?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            from.GetDesc(&mut d);
            let (x, y) = (to(all.left, xf.M31).ceil().max(0.0) as u32, to(all.top, xf.M32).ceil().max(0.0) as u32);
            let (right, bottom) = ((to(all.right, xf.M31).floor().max(0.0) as u32).min(d.Width), (to(all.bottom, xf.M32).floor().max(0.0) as u32).min(d.Height));
            if right <= x + 2 || bottom <= y + 2 {
                return Ok(());
            }
            let size = (right - x, bottom - y);
            let under = texture(&self.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
            self.ctx.CopySubresourceRegion(&under, 0, 0, 0, 0, &from, sub, Some(&D3D11_BOX { left: x, top: y, front: 0, right, bottom, back: 1 }));
            let first = ((x as f32 - xf.M31) / scale, (y as f32 - xf.M32) / scale);
            let b = self.behind_of(&under, size, scale, first)?;
            let bent = texture(&self.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
            self.put(&self.numbers, &numbers(&b, r, rad, &Recipe::lens((r.right - r.left).min(r.bottom - r.top), look), scale, first));
            self.run(&self.lens, &[Some(b.sharp.clone()), Some(b.soft.clone())], &target(&self.dev, &bent, 0, DXGI_FORMAT_B8G8R8A8_UNORM)?, size);
            let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let bent = dc.CreateBitmapFromDxgiSurface(&bent.cast::<IDXGISurface>()?, Some(&props))?;
            let at = RectF { left: x as f32, top: y as f32, right: right as f32, bottom: bottom as f32 };
            let brush = dc.CreateBitmapBrush(&bent, None, Some(&D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: at.left, M32: at.top } }))?;
            let mut was = Matrix3x2::default();
            dc.GetTransform(&mut was);
            let aa = dc.GetAntialiasMode();
            dc.SetTransform(&Matrix3x2::identity());
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            dc.FillRectangle(&at, &brush);
            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            dc.SetAntialiasMode(aa);
            dc.SetTransform(&was);
        }
        Ok(())
    }

    fn put<T: Copy>(&self, b: &ID3D11Buffer, v: &T) {
        unsafe { self.ctx.UpdateSubresource(b, 0, None, v as *const T as *const _, 0, 0) };
    }
}

/// (Half floats: a wide blur of something dark has more steps than a byte.)
const SOFT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

/// How many pixels a side one of `Gpu::colors` stands for.
pub const COLORS: u32 = 16;

fn half_float(v: u16) -> f32 {
    let (e, m) = (i32::from(v >> 10 & 31), f32::from(v & 1023) / 1024.0);
    let a = if e == 0 { m * 2f32.powi(-14) } else { (1.0 + m) * 2f32.powi(e - 15) };
    if v >> 15 == 1 { -a } else { a }
}

fn half(v: u32) -> u32 {
    (v / 2).max(1)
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
    pub(crate) fn liquid(&self) -> R<std::rc::Rc<Liquid>> {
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
        self.liquid()?.behind_of(t, size, fine, origin)
    }

    /// A picture `size` pixels large for what a live wallpaper shows (`moved` puts it in).
    pub fn moving(&self, size: (u32, u32)) -> R<Bitmap> {
        self.picture_of(&texture(&self.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?)
    }

    /// Such a picture, ready to be bent: `scale` of its pixels to a DIP.
    pub fn behind_picture(&self, b: &Bitmap, scale: f32) -> R<Behind> {
        let (t, size) = unsafe { (b.GetSurface()?.cast::<ID3D11Texture2D>()?, b.GetPixelSize()) };
        self.behind_of(&t, (size.width, size.height), scale, (0.0, 0.0))
    }

    /// The live wallpaper goes on: what `desk` shows of it from pixel `at` on, in the place of what was there.
    pub fn moved(&self, b: &Behind, desk: &Desk, at: (i32, i32)) -> R<()> {
        let from = D3D11_BOX { left: at.0.max(0) as u32, top: at.1.max(0) as u32, front: 0, right: (at.0.max(0) as u32 + b.size.0).min(desk.size.0), bottom: (at.1.max(0) as u32 + b.size.1).min(desk.size.1), back: 1 };
        if from.right > from.left && from.bottom > from.top {
            unsafe { self.dev.GetImmediateContext()?.CopySubresourceRegion(&b.sharp.GetResource()?, 0, 0, 0, 0, &desk.view.GetResource()?, 0, Some(&from)) };
        }
        self.liquid()?.soften(b)
    }

    /// A blurred copy of what is behind, `1/down` as large, for `copy_again` to draw into.
    pub fn copy_for(&self, b: &Behind, down: u32) -> R<Bitmap> {
        self.picture_of(&texture(&self.dev, (b.size.0.div_ceil(down), b.size.1.div_ceil(down)), 1, DXGI_FORMAT_B8G8R8A8_UNORM)?)
    }

    /// Draw it: blurred by `sigma` DIPs, as `m` if it is a material (as `material_copy` does).
    pub fn copy_again(&self, to: &Bitmap, b: &Behind, down: u32, sigma: f32, m: Option<&Material>) -> R<()> {
        let l = self.liquid()?;
        let (t, size) = unsafe { (to.GetSurface()?.cast::<ID3D11Texture2D>()?, to.GetPixelSize()) };
        let mut n = Numbers([[0.0; 4]; 21]);
        let step = down as f32 / b.fine;
        let (iw, ih) = (b.fine / b.size.0 as f32, b.fine / b.size.1 as f32);
        n.0[0] = [step, step, 0.0, 0.0];
        n.0[2] = [iw, ih, -b.origin.0 * iw, -b.origin.1 * ih];
        n.0[3] = [b.fine, b.levels as f32, 1.0 / b.fine, 0.0];
        n.0[5] = [sigma; 4];
        if let Some(m) = m {
            let ((color, brightness), c) = (m.strengths(), m.color());
            n.0[7] = [c.r, c.g, c.b, color];
            n.0[8] = [brightness, 1.0, if m.kind == Kind::Mica { 0.0 } else { material::NOISE }, 0.0];
        }
        l.put(&l.numbers, &n);
        l.run(&l.copied, &[Some(b.sharp.clone()), Some(b.soft.clone())], &target(&self.dev, &t, 0, DXGI_FORMAT_B8G8R8A8_UNORM)?, (size.width, size.height));
        Ok(())
    }

    /// The colors of it: width, height, BGRA, each the middle of `COLORS` x `COLORS` pixels. (Waits for the graphics card.)
    pub fn colors(&self, b: &Behind) -> R<(u32, u32, Vec<u8>)> {
        // (Level 0 is half as large.)
        let level = (COLORS.ilog2() - 1).min(b.levels - 1);
        let (w, h) = ((b.size.0 >> (level + 1)).max(1), (b.size.1 >> (level + 1)).max(1));
        let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: SOFT, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
        unsafe {
            let ctx = self.dev.GetImmediateContext()?;
            let mut read = None;
            self.dev.CreateTexture2D(&d, None, Some(&mut read))?;
            let read = read.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            ctx.CopySubresourceRegion(&read, 0, 0, 0, 0, &b.soft.GetResource()?, level, None);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&read, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                let row = std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize) as *const [u16; 4], w as usize);
                px.extend(row.iter().flat_map(|c| [(half_float(c[2]) * 255.0).round() as u8, (half_float(c[1]) * 255.0).round() as u8, (half_float(c[0]) * 255.0).round() as u8, 255]));
            }
            ctx.Unmap(&read, 0);
            Ok((w, h, px))
        }
    }

    /// A texture as a picture for Direct2D, which shows whatever becomes of it.
    fn picture_of(&self, t: &ID3D11Texture2D) -> R<Bitmap> {
        unsafe { self.rdc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&Self::props(false))) }
    }

    /// Glass over `behind`: `r` (DIPs, corners rounded by `rad`) at `scale` pixels to a DIP. Returns its
    /// picture and where that goes (it has room for the shadow around it).
    pub fn liquid_glass(&self, behind: &Behind, r: RectF, rad: f32, look: &Recipe, scale: f32) -> R<(Bitmap, RectF)> {
        let m = look.margin();
        // (On whole pixels: it is drawn as it is.)
        let at = |v: f32| (v * scale).floor() / scale;
        let up = |v: f32| (v * scale).ceil() / scale;
        let to = RectF { left: at(r.left - m), top: at(r.top - m), right: up(r.right + m), bottom: up(r.bottom + m) };
        let size = (((to.right - to.left) * scale).round().max(1.0) as u32, ((to.bottom - to.top) * scale).round().max(1.0) as u32);
        let b = self.picture_of(&texture(&self.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?)?;
        self.liquid_again(&b, &to, behind, r, rad, look, scale)?;
        Ok((b, to))
    }

    /// The same into the picture it has (`to`: where that goes), as what is behind it moved.
    pub fn liquid_again(&self, b: &Bitmap, to: &RectF, behind: &Behind, r: RectF, rad: f32, look: &Recipe, scale: f32) -> R<()> {
        let l = self.liquid()?;
        let (t, size) = unsafe { (b.GetSurface()?.cast::<ID3D11Texture2D>()?, b.GetPixelSize()) };
        l.put(&l.numbers, &numbers(behind, r, rad, look, scale, (to.left, to.top)));
        l.run(&l.glass, &[Some(behind.sharp.clone()), Some(behind.soft.clone())], &target(&self.dev, &t, 0, DXGI_FORMAT_B8G8R8A8_UNORM)?, (size.width, size.height));
        Ok(())
    }
}

/// A picture of Explorer's desktop window as it is on screen (`Watch`).
pub struct Desk {
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
    /// (Its pixels stay what they are while this is held.)
    pub(crate) frame: Option<windows::Graphics::Capture::Direct3D11CaptureFrame>,
    /// When it was so.
    pub taken: Option<std::time::Instant>,
    /// What changed since the picture before (px). None: not known.
    pub changed: Option<Vec<RECT>>,
}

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
        Ok(Desk { view: view(&gpu.dev, t, None)?, size: (d.Width, d.Height), frame: None, taken: None, changed: None })
    }
}

/// What the shader is told. `origin`: where its first pixel is (DIPs).
fn numbers(b: &Behind, r: RectF, rad: f32, look: &Recipe, scale: f32, origin: (f32, f32)) -> Numbers {
    let (w, h) = ((r.right - r.left).max(0.01), (r.bottom - r.top).max(0.01));
    let mid = (r.left + w * 0.5, r.top + h * 0.5);
    let px = 1.0 / scale;
    let (iw, ih) = (b.fine / b.size.0 as f32, b.fine / b.size.1 as f32);
    let cos = |deg: f32| deg.to_radians().cos();
    let s = look;
    Numbers([
        [px, px, origin.0 - mid.0, origin.1 - mid.1],
        [w * 0.5, h * 0.5, rad.min(w * 0.5).min(h * 0.5).max(0.01), s.oval],
        [iw, ih, (mid.0 - b.origin.0) * iw, (mid.1 - b.origin.1) * ih],
        [b.fine, b.levels as f32, px, if s.early { 1.0 } else { 0.0 }],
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
        // (Over something dark the line is up to three times as dark: where it is finer than half a DIP. A whole one wide it
        // was a black frame.)
        [s.gleam[0], s.gleam[1], s.gleam[2], if px < 0.5 { 2.0 } else { 0.0 }],
        [4.0, 5.0, 8.0, s.ring],
        [s.shadow.1, 8.0, s.shadow.0, 1.0],
        s.tint.0[0],
        s.tint.0[1],
        s.tint.0[2],
        [s.tint.1, s.split, 0.0, 0.0],
        [s.veil[0], s.veil[1], s.veil[2], VEIL],
    ])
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
    fn glass_is_lit_from_above_and_below() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let gray = rgba(80, 80, 80, 1.0);
        let r = rect(80.0, 80.0, 320.0, 180.0);
        let bg = gpu.behind(rect(0.0, 0.0, 480.0, 340.0), 1.0, |dc| { unsafe { dc.d2d().Clear(Some(&gray)) }; Ok(()) }).unwrap();
        let look = Recipe::new(160.0, false, 0.5);
        for (bmp, to) in [gpu.liquid_glass(&bg, r, 22.0, &look, 1.0).unwrap()] {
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
    fn its_outline_is_no_black_frame() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        for (behind, light, frost) in [(rgba(42, 36, 29, 1.0), false, 0.0), (rgba(42, 36, 29, 1.0), true, 1.0), (rgba(90, 80, 60, 1.0), true, 0.5), (rgba(230, 230, 230, 1.0), false, 1.0)] {
            let bg = gpu.behind(rect(0.0, 0.0, 300.0, 200.0), 1.0, |dc| { unsafe { dc.d2d().Clear(Some(&behind)) }; Ok(()) }).unwrap();
            let (b, to) = gpu.liquid_glass(&bg, rect(50.0, 80.0, 200.0, 32.0), 16.0, &Recipe::new(32.0, light, frost), 1.0).unwrap();
            let (w, _, px) = gpu.pixels_of(&b).unwrap();
            // What is on screen beside its left end, and in it.
            let seen: Vec<f32> = (0..20).map(|x| { let i = ((96 - to.top as i32) * w as i32 + x) as usize * 4; px[i + 1] as f32 + behind.g * (255.0 - px[i + 3] as f32) }).collect();
            assert!((0..w as usize).all(|x| (0..px.len() / 4 / w as usize).all(|y| { let (x, y) = (x as f32 + to.left, y as f32 + to.top); (49.0..251.0).contains(&x) && (79.0..113.0).contains(&y) || px[((y - to.top) as usize * w as usize + (x - to.left) as usize) * 4 + 3] < 200 })), "something solid beside it");
            assert!(seen.iter().all(|s| *s > 0.55 * seen[0].min(seen[19])), "{behind:?} light {light}: {seen:?}");
        }
    }

    #[test]
    fn a_wallpaper_that_moves_is_refreshed_in_the_same_pictures() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let (w, h) = (640u32, 400u32);
        // (Two screens beside each other in one picture of the desktop: this is the right one.)
        let shot = |k: usize| -> Vec<u8> { (0..w as usize * 2 * h as usize).flat_map(|i| { let (x, y) = (i % (w as usize * 2), i / (w as usize * 2)); if x < w as usize { [255, 0, 255, 255] } else { [((x * k) % 251) as u8, ((y * k) % 241) as u8, ((x + y * k) % 239) as u8, 255] } }).collect() };
        let all = gpu.moving((w, h)).unwrap();
        let behind = gpu.behind_picture(&all, 1.0).unwrap();
        let (r, look) = (rect(100.0, 90.0, 300.0, 200.0), Recipe::new(200.0, false, 0.3));
        let (b, to) = gpu.liquid_glass(&behind, r, 22.0, &look, 1.0).unwrap();
        for k in [1, 3] {
            let desk = Desk::of_pixels(&gpu, &shot(k), (w * 2, h)).unwrap();
            gpu.moved(&behind, &desk, (w as i32, 0)).unwrap();
            gpu.liquid_again(&b, &to, &behind, r, 22.0, &look, 1.0).unwrap();
            let right: Vec<u8> = shot(k).chunks_exact(w as usize * 8).flat_map(|row| row[w as usize * 4..].to_vec()).collect();
            let still = gpu.bitmap(&deskboxes_core::snapshot::IconImage { w, h, bgra: right.clone() }).unwrap();
            let fresh = gpu.behind(rect(0.0, 0.0, w as f32, h as f32), 1.0, |dc| { dc.bitmap(&still, rect(0.0, 0.0, w as f32, h as f32), None, 1.0); Ok(()) }).unwrap();
            let want = gpu.pixels_of(&gpu.liquid_glass(&fresh, r, 22.0, &look, 1.0).unwrap().0).unwrap().2;
            let have = gpu.pixels_of(&b).unwrap().2;
            assert!(have.iter().zip(&want).all(|(a, b)| a.abs_diff(*b) <= 1), "picture {k}");
            assert_eq!(gpu.pixels_of(&all).unwrap().2, right);
            // Its colors are the middle of what is there.
            let (cw, _, colors) = gpu.colors(&behind).unwrap();
            let mean = |c: usize| (0..256).map(|i| f32::from(right[((96 + i / 16) * w as usize + 160 + i % 16) * 4 + c])).sum::<f32>() / 256.0;
            assert!((0..3).all(|c| (f32::from(colors[(6 * cw as usize + 10) * 4 + c]) - mean(c)).abs() < 14.0), "picture {k}: {:?}", &colors[(6 * cw as usize + 10) * 4..][..3]);
        }
    }

    #[test]
    fn a_copy_of_a_live_wallpaper_is_as_one_of_a_still_one() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        let (w, h, down) = (800u32, 480u32, 4u32);
        let px: Vec<u8> = (0..(w * h) as usize).flat_map(|i| { let (x, y) = (i % w as usize, i / w as usize); [(x * 255 / 800) as u8, if (x / 80 + y / 80) % 2 == 0 { 220 } else { 30 }, (y * 255 / 480) as u8, 255] }).collect();
        let img = gpu.bitmap(&deskboxes_core::snapshot::IconImage { w, h, bgra: px.clone() }).unwrap();
        let base = gpu.wallpaper_base(Some((&img, (w, h))), rgba(0, 0, 0, 1.0), 2, w, h, down).unwrap();
        let all = gpu.moving((w, h)).unwrap();
        let behind = gpu.behind_picture(&all, 1.0).unwrap();
        gpu.moved(&behind, &Desk::of_pixels(&gpu, &px, (w, h)).unwrap(), (0, 0)).unwrap();
        let to = gpu.copy_for(&behind, down).unwrap();
        for m in [None, Some(Material::new(Kind::Mica, false, None)), Some(Material::new(Kind::Acrylic, true, None)), Some(Material::new(Kind::Acrylic, false, Some((160, 40, 110))))] {
            let sigma = m.map_or(18.0, |m| m.blur());
            let want = match m {
                Some(m) => gpu.material_copy(&base, &m, sigma / down as f32).unwrap(),
                None => gpu.blurred_bitmap(&base, sigma / down as f32).unwrap(),
            };
            gpu.copy_again(&to, &behind, down, sigma, m.as_ref()).unwrap();
            let (a, b) = (gpu.pixels_of(&want).unwrap(), gpu.pixels_of(&to).unwrap());
            assert_eq!((a.0, a.1), (b.0, b.1));
            let most = a.2.iter().zip(&b.2).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(most <= 5, "{m:?}: {most} of 255 apart");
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
