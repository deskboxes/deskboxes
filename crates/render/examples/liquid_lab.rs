//! Liquid Glass on a workbench.
//!
//! `liquid_lab compile`: compile `src/liquid.hlsl` into the files the app holds.
//! `liquid_lab render <jobs>`: draw glass over pictures. One job a line, fields apart by tabs: picture
//! (raw BGRA), its width and height, pixels to a DIP, the glass' x y w h and corner radius (DIPs), `light`,
//! `dark` or `clear` (`onlight`, `ondark`: the app's slider), the slider (0 to 1), where to write the picture with the glass on it,
//! `early` for corners as on iOS, a color (`RRGGBB`).

use deskboxes_render::*;
use windows::core::{s, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::ID3DBlob;

fn compile() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/");
    let source = std::fs::read(format!("{dir}liquid.hlsl")).unwrap();
    for (entry, kind, out) in [(s!("vs"), s!("vs_4_0"), "vs"), (s!("down"), s!("ps_4_0"), "down"), (s!("main"), s!("ps_4_0"), "glass")] {
        let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
        let done = unsafe { D3DCompile(source.as_ptr() as _, source.len(), PCSTR::null(), None, None, entry, kind, D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_ENABLE_STRICTNESS, 0, &mut code, Some(&mut errors)) };
        let bytes = |b: &ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec() };
        if let Some(e) = &errors {
            println!("{}", String::from_utf8_lossy(&bytes(e)));
        }
        done.expect("it compiles");
        let code = bytes(&code.unwrap());
        println!("liquid_{out}.cso: {} bytes", code.len());
        std::fs::write(format!("{dir}liquid_{out}.cso"), code).unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("compile") => compile(),
        Some("render") => {
            unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().unwrap() };
            let gpu = Gpu::new().unwrap();
            for line in std::fs::read_to_string(&args[2]).unwrap().lines().filter(|l| !l.is_empty()) {
                let f: Vec<&str> = line.split('\t').collect();
                let n = |i: usize| f[i].parse::<f32>().unwrap();
                let (w, h, scale) = (n(1) as u32, n(2) as u32, n(3));
                let all = rect(0.0, 0.0, w as f32 / scale, h as f32 / scale);
                let img = gpu.bitmap(&deskboxes_core::snapshot::IconImage { w, h, bgra: std::fs::read(f[0]).unwrap() }).unwrap();
                let r = rect(n(4), n(5), n(6), n(7));
                let short = n(6).min(n(7));
                let mut look = match f[9] {
                    "clear" => Recipe::clear(short, n(10)),
                    "light" | "dark" => Recipe::regular(short, f[9] == "light", n(10)),
                    k => Recipe::new(short, k == "onlight", n(10)),
                };
                if let Some(c) = f.get(13).and_then(|c| u32::from_str_radix(c, 16).ok()) {
                    look = look.colored(Some(((c >> 16) as u8, (c >> 8) as u8, c as u8)));
                }
                look.early = f.get(12) == Some(&"early");
                let t = std::time::Instant::now();
                let behind = gpu.behind(all, scale, |dc| { dc.bitmap(&img, all, None, 1.0); Ok(()) }).unwrap();
                let (glass, to) = gpu.liquid_glass(&behind, r, n(8), &look, scale).unwrap();
                let took = t.elapsed();
                let px = gpu.render_pixels(w, h, scale, (0.0, 0.0), |dc| { dc.bitmap(&img, all, None, 1.0); dc.bitmap(&glass, to, None, 1.0); Ok(()) }).unwrap();
                std::fs::write(f[11], px).unwrap();
                println!("{} {took:?}", f[11]);
            }
        }
        _ => println!("compile, or render <jobs>"),
    }
}
