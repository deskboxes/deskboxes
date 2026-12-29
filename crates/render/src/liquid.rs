//! Liquid Glass, as Apple's systems have it since iOS 27: what is behind is blurred, bent at the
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
    /// The dark line around it, strongest at the sides: how much of it at the top and bottom.
    line: f32,
    /// The light on its edge: how far it goes around from the top and bottom (degrees).
    shine: f32,
    /// What that light makes of a color: brightness kept, color kept, added.
    gleam: [f32; 3],
    /// The shadow inside its edge, and the one it throws: how strong; how soft that one is.
    ring: f32,
    shadow: (f32, f32),
    /// Its slope is so much an ellipse's.
    oval: f32,
    /// Corners that begin early and turn slowly, as Apple's; else arcs, as Windows'.
    pub early: bool,
}

fn on(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

/// What something is at `amount` of the slider that has `clear` at 0, `middle` at a half and `frosted` at 1.
fn slid(clear: f32, middle: f32, frosted: f32, amount: f32) -> f32 {
    on(middle, if amount < 0.5 { clear } else { frosted }, (2.0 * amount - 1.0).abs())
}

impl Recipe {
    /// Glass `short` DIPs on its shorter side, `amount` along the slider: Apple's clear glass at 0,
    /// its regular glass as it comes at a half, and as frosted as it goes there at 1. (Apple's slider
    /// changes each of the two for itself: a large piece of its regular glass is never really clear.)
    pub fn new(short: f32, light: bool, amount: f32) -> Recipe {
        if amount >= 0.5 { Recipe::regular(short, light, amount) } else { Recipe::clear(short, 0.0).toward(&Recipe::regular(short, light, 0.5), amount.max(0.0) * 2.0) }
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
            blur: all(a.blur, b.blur, k),
            cloud: [b.cloud[0], on(a.cloud[1], b.cloud[1], k), on(a.cloud[2], b.cloud[2], k), on(a.cloud[3], b.cloud[3], k)],
            face: all(a.face, b.face, k),
            wash: (b.wash.0, on(a.wash.1, b.wash.1, k)),
            bleed: (b.bleed.0, on(a.bleed.1, b.bleed.1, k)),
            bleed_tone: b.bleed_tone,
            line: on(a.line, b.line, k),
            shine: on(a.shine, b.shine, k),
            gleam: all(a.gleam, b.gleam, k),
            ring: on(a.ring, b.ring, k),
            shadow: (on(a.shadow.0, b.shadow.0, k), b.shadow.1),
            oval: on(a.oval, b.oval, k),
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
            blur: [8.4 * t, 4.2 * t, 5.2, 10.5],
            cloud: [16.0, if light { 0.0 } else { held }, if light { held } else { 0.0 }, a],
            face: if light { [0.4, 1.03, 1.2, 0.94] } else { [0.125, 1.125, 1.3, on(0.6, slid(0.45, 0.35, 0.35, a), large)] },
            wash: if light { (1.0, slid(0.0, 0.2, 0.5, a)) } else { (0.125, slid(0.0, 0.0, 0.5, a)) },
            bleed: (0.35 * m, if light { 0.5 } else { 0.8 } * t),
            bleed_tone: if light { [0.9, 1.0, 1.2] } else { [0.125, 0.5, 1.0] },
            line: if light { 0.314 } else { 0.0 },
            shine: Recipe::shine(m),
            gleam: [0.912, 1.1765, 0.147],
            ring: 0.06,
            shadow: (0.3 * on(0.04, if light { 0.4 } else { 0.6 }, t), on(4.0, 24.0, t)),
            oval: if t > 0.0 { 0.5 } else { 0.0 },
            early: false,
        }
    }

    /// Apple's clear glass, the same on light and dark: hardly any tone, the edge bends more.
    pub fn clear(short: f32, amount: f32) -> Recipe {
        let m = short.max(1.0);
        let a = amount.clamp(0.0, 1.0);
        let sigma = 2.0 * slid(0.0, 0.75, 0.75, a);
        Recipe {
            inner: (-(0.65 * m).min(60.0), (0.36 * m).min(20.0)),
            outer: (0.0, 0.0, 0.0),
            blur: [sigma, sigma * 0.5, sigma * 0.5, sigma],
            cloud: [if a > 0.5 { 16.0 } else { 0.0 }, 0.0, 0.0, slid(0.0, 0.0, 1.0, a)],
            face: [0.125, 1.08, 1.06, 1.0],
            shine: Recipe::shine(m),
            gleam: [1.2666, 1.3334, 0.2],
            ..Default::default()
        }
    }

    fn shine(m: f32) -> f32 {
        on(80.0, 90.0, ((m - 96.0) / 96.0).clamp(0.0, 1.0))
    }

    #[doc(hidden)]
    pub fn tweak(&mut self, name: &str, v: f32) {
        match name {
            "sigma" => self.blur = self.blur.map(|b| b * v),
            "cloud" => self.cloud[0] *= v,
            "ring" => self.ring *= v,
            "line" => self.line *= v,
            "bent" => self.inner.0 *= v,
            "over" => self.inner.1 *= v,
            "oval" => self.oval = v,
            "outer" => self.outer.2 *= v,
            _ => panic!("{name}"),
        }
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
struct Numbers([[f32; 4]; 20]);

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
    numbers: ID3D11Buffer,
    step: ID3D11Buffer,
    lin: ID3D11SamplerState,
    flat: ID3D11RasterizerState,
}

impl Liquid {
    fn new(dev: &ID3D11Device) -> R<Liquid> {
        unsafe {
            let (mut vs, mut down, mut glass, mut lin, mut flat) = (None, None, None, None, None);
            dev.CreateVertexShader(include_bytes!("liquid_vs.cso"), None, Some(&mut vs))?;
            dev.CreatePixelShader(include_bytes!("liquid_down.cso"), None, Some(&mut down))?;
            dev.CreatePixelShader(include_bytes!("liquid_glass.cso"), None, Some(&mut glass))?;
            let buffer = |bytes: usize| -> R<ID3D11Buffer> {
                let d = D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
                let mut b = None;
                dev.CreateBuffer(&d, None, Some(&mut b))?;
                b.ok_or_else(|| E_FAIL.into())
            };
            let edge = D3D11_TEXTURE_ADDRESS_CLAMP;
            dev.CreateSamplerState(
                &D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, AddressU: edge, AddressV: edge, AddressW: edge, MaxLOD: f32::MAX, ..Default::default() },
                Some(&mut lin),
            )?;
            dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() }, Some(&mut flat))?;
            let got = |e: &str| windows::core::Error::new(E_FAIL, e);
            Ok(Liquid {
                ctx: dev.GetImmediateContext()?,
                vs: vs.ok_or_else(|| got("no vertex shader"))?,
                down: down.ok_or_else(|| got("no blur shader"))?,
                glass: glass.ok_or_else(|| got("no glass shader"))?,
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
        self.behind_of(&t, size, fine, (r.left, r.top))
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
        let m = look.margin();
        // (On whole pixels: it is drawn as it is.)
        let at = |v: f32| (v * scale).floor() / scale;
        let up = |v: f32| (v * scale).ceil() / scale;
        let to = RectF { left: at(r.left - m), top: at(r.top - m), right: up(r.right + m), bottom: up(r.bottom + m) };
        let size = (((to.right - to.left) * scale).round().max(1.0) as u32, ((to.bottom - to.top) * scale).round().max(1.0) as u32);
        let l = self.liquid()?;
        l.put(&l.numbers, &numbers(behind, r, rad, look, scale, (to.left, to.top)));
        let t = texture(&self.dev, size, 1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        l.run(&l.glass, &[Some(behind.sharp.clone()), Some(behind.soft.clone())], &target(&self.dev, &t, 0, DXGI_FORMAT_B8G8R8A8_UNORM)?, size);
        let b = unsafe { self.rdc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&Self::props(false)))? };
        Ok((b, to))
    }
}

/// What the shader is told. `origin`: where its first pixel is (DIPs).
fn numbers(behind: &Behind, r: RectF, rad: f32, look: &Recipe, scale: f32, origin: (f32, f32)) -> Numbers {
    let (w, h) = ((r.right - r.left).max(0.01), (r.bottom - r.top).max(0.01));
    let mid = (r.left + w * 0.5, r.top + h * 0.5);
    let px = 1.0 / scale;
    let (iw, ih) = (behind.fine / behind.size.0 as f32, behind.fine / behind.size.1 as f32);
    let cos = |deg: f32| deg.to_radians().cos();
    let s = look;
    Numbers([
        [px, px, origin.0 - mid.0, origin.1 - mid.1],
        [w * 0.5, h * 0.5, rad.min(w * 0.5).min(h * 0.5).max(0.01), s.oval],
        [iw, ih, (mid.0 - behind.origin.0) * iw, (mid.1 - behind.origin.1) * ih],
        [behind.fine, behind.levels as f32, px, if s.early { 1.0 } else { 0.0 }],
        [s.inner.0, s.inner.1, s.outer.0, s.outer.1],
        s.blur,
        s.cloud,
        s.face,
        [s.wash.0, s.wash.0, s.wash.0, s.wash.1],
        [s.bleed.0, s.bleed.0.min(160.0), s.bleed.1, if s.bleed_tone[0] > 0.5 { 1.0 } else { 0.0 }],
        [s.bleed_tone[0], s.bleed_tone[1], s.bleed_tone[2], s.outer.2],
        // (Finer on screens with many pixels, as there.)
        [s.line, if px < 0.5 { -0.3 } else { -0.25 }, if px < 0.5 { 1.5 * px } else { px }, 0.0],
        [cos(s.shine), cos(s.shine * 0.65), 1.0, 1.0],
        [s.gleam[0], s.gleam[1], s.gleam[2], 0.0],
        [4.0, 5.0, 8.0, s.ring],
        [s.shadow.1, 8.0, s.shadow.0, 1.0],
        [0.0; 4],
        [0.0; 4],
        [0.0; 4],
        [0.0; 4],
    ])
}
