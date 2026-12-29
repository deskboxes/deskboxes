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
    veil: [f32; 3],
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
    /// Glass `short` DIPs on its shorter side, `amount` along the slider. Apple has two kinds of glass, and a
    /// slider that changes each for itself (a large piece of its regular glass is never really clear). Here one
    /// goes through both: over its first 10 % it is Apple's clear glass, from its slider's start to its middle, and
    /// from a half on its regular glass, from the middle to the end. Between them one fades into the other, as looks do
    /// along Apple's slider: what is sharp stays sharp and gets fainter.
    pub fn new(short: f32, light: bool, amount: f32) -> Recipe {
        match amount {
            a if a >= 0.5 => Recipe::regular(short, light, a),
            a if a <= 0.1 => Recipe::clear(short, a.max(0.0) * 5.0),
            a => Recipe::clear(short, 0.5).toward(&Recipe::regular(short, light, 0.5), (a - 0.1) / 0.4),
        }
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
        self.tint.1 = 0.62 + 0.38 * frosted.min(0.7) / 0.7;
        self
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

    /// `tone` as the compositor can work it out: rows of a color matrix, times 1 - a l² - b l (`l` how
    /// bright it was). Nearest to it over all grays and, as well as that goes, over colors.
    pub(crate) fn for_compositor(&self) -> ([[f32; 4]; 3], f32, f32) {
        let n = 32;
        let at = |i: i32| i as f32 / n as f32;
        let plain = Recipe { tint: Default::default(), ..*self };
        let gray = |v: f32| plain.tone(Color { r: v, g: v, b: v, a: 1.0 }).g;
        let made = |p: &[f32; 4], l: f32| ((p[0] + p[1] * l) * (1.0 - p[2] * l * l - p[3] * l)).min(1.0);
        let want: Vec<f32> = (0..=n).map(|i| gray(at(i))).collect();
        let off = |p: &[f32; 4]| want.iter().enumerate().map(|(i, w)| (w - made(p, at(i as i32))).abs()).fold(0.0, f32::max);
        // (From the numbers it is made of, one after the other a little up or down as long as that brings it closer.)
        let mut p = [self.face[0], self.face[1] - self.face[0], 0.3 * (1.0 - self.face[3]), 0.3 * (1.0 - self.face[3])];
        let (mut best, mut step) = (off(&p), 0.1);
        while step > 2e-4 {
            let was = best;
            for (a, b) in [(0, 0), (1, 1), (2, 2), (3, 3), (0, 1), (1, 2), (1, 3), (2, 3)] {
                for (x, y) in [(1.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0)] {
                    let mut q = p;
                    q[a] += x * step;
                    if a != b {
                        q[b] += y * step;
                    }
                    let o = off(&q);
                    if o < best {
                        (p, best) = (q, o);
                    }
                }
            }
            if best > was - step * 0.01 {
                step *= 0.6;
            }
        }
        // How much of a color stays: that of a faint one, at every brightness.
        let (mut up, mut down) = (0.0, 0.0);
        for i in 2..=n - 2 {
            let l = at(i);
            let e = 0.02;
            let c = plain.tone(Color { r: l + e, g: l - e * LUMA[0] / LUMA[1], b: l, a: 1.0 });
            let (stays, q) = ((c.r - c.b) / e, 1.0 - p[2] * l * l - p[3] * l);
            // (Where it is as bright as can be, all colors end.)
            if c.r < 0.999 {
                up += stays * q;
                down += q * q;
            }
        }
        let chroma = up / down.max(1e-6);
        let rows = std::array::from_fn(|i| {
            let mut r = [LUMA[0], LUMA[1], LUMA[2], 0.0].map(|l| l * (p[1] - chroma));
            r[i] += chroma;
            r[3] = p[0];
            r
        });
        (rows, p[2], p[3])
    }

    /// What another program's compositor needs for it (the menus): blur in DIPs and the rows of a color matrix. (One
    /// brush holds no more: the line nearest to its brightness, not the curve. A curve for each color turned blue
    /// into purple.)
    pub fn for_menus(&self) -> (f32, [[f32; 4]; 3]) {
        let plain = Recipe { tint: Default::default(), ..*self };
        let at = |v: f32| plain.tone(Color { r: v, g: v, b: v, a: 1.0 }).g;
        let n = 32;
        let x = |i: i32| i as f32 / n as f32;
        // (Least squares over the grays.)
        let my = (0..=n).map(|i| at(x(i))).sum::<f32>() / (n + 1) as f32;
        let up = (0..=n).map(|i| (x(i) - 0.5) * (at(x(i)) - my)).sum::<f32>() / (0..=n).map(|i| (x(i) - 0.5).powi(2)).sum::<f32>();
        let d = 0.02;
        let c = plain.tone(Color { r: 0.45 + d, g: 0.45 - d * LUMA[0] / LUMA[1], b: 0.45, a: 1.0 });
        let stays = (c.r - c.b) / d;
        let rows = std::array::from_fn(|i| {
            let mut r = [LUMA[0], LUMA[1], LUMA[2], 0.0].map(|l| l * (up - stays));
            r[i] += stays;
            r[3] = my - up * 0.5;
            r
        });
        let (soft, much, regular) = self.veiled();
        let (near, wide, [_, _, normal]) = self.blurs();
        // (Its own color lies on it as a plain one does: what is behind lights it up less there.)
        (if regular < 1.0 { on(soft * much.sqrt(), near, regular) } else { on(near, wide, normal) }, rows)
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

/// `liquid.hlsl`'s `Glass`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Numbers([[f32; 4]; 22]);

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
    lens: ID3D11PixelShader,
    numbers: ID3D11Buffer,
    step: ID3D11Buffer,
    lin: ID3D11SamplerState,
    flat: ID3D11RasterizerState,
}

impl Liquid {
    fn new(dev: &ID3D11Device) -> R<Liquid> {
        unsafe {
            let (mut vs, mut down, mut glass, mut rim, mut clean, mut edge, mut lens, mut lin, mut flat) = (None, None, None, None, None, None, None, None, None);
            dev.CreateVertexShader(include_bytes!("liquid_vs.cso"), None, Some(&mut vs))?;
            dev.CreatePixelShader(include_bytes!("liquid_down.cso"), None, Some(&mut down))?;
            dev.CreatePixelShader(include_bytes!("liquid_glass.cso"), None, Some(&mut glass))?;
            dev.CreatePixelShader(include_bytes!("liquid_rim.cso"), None, Some(&mut rim))?;
            dev.CreatePixelShader(include_bytes!("liquid_clean.cso"), None, Some(&mut clean))?;
            dev.CreatePixelShader(include_bytes!("liquid_edge.cso"), None, Some(&mut edge))?;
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
                rim: rim.ok_or_else(|| got("no rim shader"))?,
                clean: clean.ok_or_else(|| got("no shader for what it shows"))?,
                edge: edge.ok_or_else(|| got("no edge shader"))?,
                lens: lens.ok_or_else(|| got("no lens shader"))?,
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

impl Gpu {
    /// A lens at `r` with corners `rad`, over what `f` draws (flat, in DIPs, as it lies there): `lift` how far it is
    /// lifted off, from nothing to be seen of it (0) to all of it (1).
    pub fn liquid_lens(&self, r: RectF, rad: f32, lift: f32, scale: f32, f: impl FnOnce(&Dc) -> R<()>) -> R<(Bitmap, RectF)> {
        const AROUND: f32 = 4.0;
        let on_px = |v: f32| (v * scale).floor() / scale;
        let to = RectF { left: on_px(r.left - 1.0), top: on_px(r.top - 1.0), right: on_px(r.right + 2.0), bottom: on_px(r.bottom + 2.0) };
        let from = RectF { left: on_px(to.left - AROUND), top: on_px(to.top - AROUND), right: on_px(to.right + AROUND), bottom: on_px(to.bottom + AROUND) };
        // (Finer than the screen: letters made larger or bent stay sharp.)
        let fine = if scale < 2.0 { 2.0 * scale } else { scale };
        let (flat, size) = self.behind_texture(from, fine, f)?;
        let seen = view(&self.dev, &flat, None)?;
        let b = Behind { sharp: seen.clone(), soft: seen, size, fine, origin: (from.left, from.top), levels: 1 };
        let high = (r.bottom - r.top).min(r.right - r.left);
        // (As far as an iPhone's tab bar bends the labels under its own.)
        let look = Recipe { inner: (-0.30 * high * lift, 0.24 * high), ..Default::default() };
        let mut n = numbers(Some(&b), r, rad, &look, scale, (to.left, to.top));
        n.0[20] = [1.0 + 0.06 * lift, lift, 0.05, 0.0];
        let l = self.liquid()?;
        l.put(&l.numbers, &n);
        let out = (((to.right - to.left) * scale).round().max(1.0) as u32, ((to.bottom - to.top) * scale).round().max(1.0) as u32);
        let t = texture(&self.dev, out, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        l.run(&l.lens, &[Some(b.sharp.clone()), None], &target(&self.dev, &t, 0, DXGI_FORMAT_B8G8R8A8_UNORM)?, out);
        Ok((unsafe { self.rdc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&Self::props(false)))? }, to))
    }
}

/// What Deskboxes drew over its glass: where nothing is known of what that shows (red), and where glass is
/// (green). A quarter as large as the window.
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
    /// `was`: how far from here the glass was in that picture.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn liquid_edge(&self, desk: &Desk, covered: &Covered, g: &Glass, was: (f32, f32), look: &Recipe, scale: f32, to: &ID3D11Texture2D, off: (i32, i32), size: (u32, u32), first: (f32, f32)) -> R<()> {
        let l = self.liquid()?;
        // The glass without what is on it, and some of what is around. (A clear one in full, one that blurs half as fine.)
        let fine = scale * if look.veil[2] < 1.0 { 1.0 } else { 0.5 };
        const AROUND: f32 = 24.0;
        let at = (g.r.left - AROUND, g.r.top - AROUND);
        let px = |v: f32| ((v + 2.0 * AROUND) * fine).ceil().max(2.0) as u32;
        let have = (px(g.r.right - g.r.left), px(g.r.bottom - g.r.top));
        const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let t = texture(&self.dev, have, 1, FORMAT)?;
        let seen = Behind { sharp: desk.view.clone(), soft: covered.view.clone(), size: desk.size, fine: scale, origin: (-desk.at.0 as f32 / scale - was.0, -desk.at.1 as f32 / scale - was.1), levels: 1 };
        let mut n = numbers(Some(&seen), g.r, g.rad, look, fine, at);
        let (cw, ch) = (scale * COVERED / covered.size.0 as f32, scale * COVERED / covered.size.1 as f32);
        n.0[20] = [cw, ch, ((g.r.left + g.r.right) * 0.5 + was.0) * cw, ((g.r.top + g.r.bottom) * 0.5 + was.1) * ch];
        l.put(&l.numbers, &n);
        l.run(&l.clean, &[Some(desk.view.clone()), Some(covered.view.clone())], &target(&self.dev, &t, 0, FORMAT)?, have);
        let b = self.behind_of(&t, have, fine, at)?;
        l.put(&l.numbers, &numbers(Some(&b), g.r, g.rad, look, scale, (first.0 - off.0 as f32 / scale, first.1 - off.1 as f32 / scale)));
        l.run_at(&l.edge, &[Some(b.sharp.clone()), Some(b.soft.clone())], &target(&self.dev, to, 0, DXGI_FORMAT_B8G8R8A8_UNORM)?, off, size);
        Ok(())
    }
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
    pub(crate) taken: Option<std::time::Instant>,
}

/// How many pixels a side one of `Desk::colors` stands for.
pub const COLORS: u32 = 16;

impl Desk {
    pub(crate) fn of_pixels(gpu: &Gpu, bgra: &[u8], (w, h): (u32, u32)) -> R<Desk> {
        let t = texture(&gpu.dev, (w, h), 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        unsafe { gpu.dev.GetImmediateContext()?.UpdateSubresource(&t, 0, None, bgra.as_ptr() as *const _, w * 4, 0) };
        Desk::of(gpu, &t)
    }

    pub(crate) fn of(gpu: &Gpu, t: &ID3D11Texture2D) -> R<Desk> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { t.GetDesc(&mut d) };
        Ok(Desk { view: view(&gpu.dev, t, None)?, size: (d.Width, d.Height), at: (0, 0), frame: None, taken: None })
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
    Numbers([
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
    fn the_compositor_gives_the_same_colors() {
        let mut worst = 0.0f32;
        for light in [true, false] {
            for amount in [0.0, 0.2, 0.4, 0.5, 0.7, 1.0] {
                let r = Recipe::new(200.0, light, amount);
                let (rows, a, b) = r.for_compositor();
                for c in [(0, 0, 0), (60, 60, 60), (128, 128, 128), (200, 200, 200), (255, 255, 255), (120, 60, 30), (40, 90, 60), (90, 120, 170), (190, 150, 90)] {
                    let c = rgba(c.0, c.1, c.2, 1.0);
                    let l = LUMA[0] * c.r + LUMA[1] * c.g + LUMA[2] * c.b;
                    let have: [f32; 3] = std::array::from_fn(|i| ((rows[i][0] * c.r + rows[i][1] * c.g + rows[i][2] * c.b + rows[i][3]) * (1.0 - a * l * l - b * l)).clamp(0.0, 1.0));
                    let want = r.tone(c);
                    let off = (have[0] - want.r).abs().max((have[1] - want.g).abs()).max((have[2] - want.b).abs()) * 255.0;
                    worst = worst.max(off);
                    println!("light {light} at {amount} over {:.0} {:.0} {:.0}: {off:.1}", c.r * 255.0, c.g * 255.0, c.b * 255.0);
                }
            }
        }
        assert!(worst < 6.0, "{worst}");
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
    fn its_edge_bends_what_is_behind() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
        let gpu = Gpu::new().unwrap();
        // A white band 24 to 30 below the glass' upper edge: it is seen there, and once more close to the edge.
        let behind = gpu.behind(rect(0.0, 0.0, 500.0, 400.0), 1.0, |dc| { unsafe { dc.d2d().Clear(Some(&rgba(0, 0, 0, 1.0))) }; fill_rect(dc, rect(0.0, 124.0, 500.0, 6.0), rgba(255, 255, 255, 1.0)) }).unwrap();
        let (px, w, to) = drawn(&gpu, &behind, rect(100.0, 100.0, 300.0, 200.0), &Recipe::new(200.0, false, 0.0));
        let row = |y: i32| px[((y as f32 - to.top) as usize * w + (250.0 - to.left) as usize) * 4];
        assert!(row(104) > 150 && row(112) < 60 && row(127) > 200 && row(140) < 60, "{:?}", (100..140).map(row).collect::<Vec<_>>());
    }
}
