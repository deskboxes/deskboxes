//! Glass on a workbench.
//!
//! `liquid_lab compile`: compile `src/liquid.hlsl` into the files the app holds.
//! `liquid_lab render <jobs>`: draw glass over pictures. One job a line, fields apart by tabs: picture
//! (raw BGRA), its width and height, pixels to a DIP, the glass' x y w h and corner radius (DIPs), `light`,
//! `dark` or `clear` (`onlight`, `ondark`: the app's slider), the slider (0 to 1), where to write the picture with the glass on it,
//! `early` for corners as on iOS, a color (`RRGGBB`).
//! `liquid_lab bench`: how long a new picture of a live wallpaper takes.

use deskboxes_render::*;
use windows::core::{s, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::ID3DBlob;

fn compile() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/");
    let source = std::fs::read(format!("{dir}liquid.hlsl")).unwrap();
    for (entry, kind, out) in [(s!("vs"), s!("vs_4_0"), "vs"), (s!("down"), s!("ps_4_0"), "down"), (s!("main"), s!("ps_4_0"), "glass"), (s!("copied"), s!("ps_4_0"), "copied"), (s!("lens"), s!("ps_4_0"), "lens")] {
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

/// How long one new picture of a live wallpaper takes, with as many boxes and widgets as somebody has.
fn bench() {
    use windows::Win32::Graphics::Direct3D11::*;
    let gpu = Gpu::new().unwrap();
    let size = (2560u32, 1440u32);
    let shots: Vec<Desk> = (0..2).map(|k| Desk::of_pixels(&gpu, &(0..size.0 * size.1).flat_map(|i| { let (x, y) = (i % size.0 + k * 40, i / size.0); [(x / 9) as u8, (y / 6) as u8, ((x ^ y) / 5) as u8, 255] }).collect::<Vec<u8>>(), size).unwrap()).collect();
    let behind = gpu.behind_picture(&gpu.moving(size).unwrap(), 1.0).unwrap();
    let widget = |short: f32, clear: f32| Material::new(Kind::Liquid, false, None).cleared(Some(clear)).liquid(short).unwrap();
    let at = [(16.0, 8.0, 552.0, 308.0), (1452.0, 8.0, 1092.0, 442.0), (580.0, 8.0, 862.0, 424.0), (858.0, 788.0, 312.0, 244.0), (2200.0, 500.0, 344.0, 164.0), (2200.0, 680.0, 344.0, 164.0), (2200.0, 860.0, 344.0, 344.0), (1840.0, 680.0, 344.0, 344.0), (1840.0, 500.0, 344.0, 164.0), (1170.0, 1300.0, 220.0, 32.0)];
    let done = || unsafe {
        let c = gpu.dev.GetImmediateContext().unwrap();
        let mut q = None;
        gpu.dev.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q)).unwrap();
        let q = q.unwrap();
        c.End(&q);
        c.Flush();
        let mut ended = windows::core::BOOL(0);
        while !ended.as_bool() {
            let _ = c.GetData(&q, Some(&mut ended as *mut _ as *mut _), 4, 0);
        }
    };
    for clear in [0.0, 0.3, 0.7, 1.0] {
        let looks: Vec<(RectF, Recipe)> = at.iter().map(|(x, y, w, h): &(f32, f32, f32, f32)| (rect(*x, *y, *w, *h), widget(w.min(*h), clear))).collect();
        let made: Vec<_> = looks.iter().map(|(r, l)| gpu.liquid_glass(&behind, *r, 22.0, l, 1.0).unwrap()).collect();
        let (mut cpu, mut all) = (vec![], vec![]);
        for i in 0..60 {
            done();
            let t = std::time::Instant::now();
            gpu.moved(&behind, &shots[i % 2], (0, 0)).unwrap();
            for ((r, l), (b, to)) in looks.iter().zip(&made) {
                gpu.liquid_again(b, to, &behind, *r, 22.0, l, 1.0).unwrap();
            }
            cpu.push(t.elapsed().as_secs_f32() * 1000.0);
            done();
            all.push(t.elapsed().as_secs_f32() * 1000.0);
        }
        cpu.sort_by(f32::total_cmp);
        all.sort_by(f32::total_cmp);
        println!("clear {clear:.1}: this thread {:.2} ms (95%: {:.2}), with the graphics card {:.2} ms (95%: {:.2})", cpu[30], cpu[56], all[30], all[56]);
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
        Some("bench") => {
            unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().unwrap() };
            bench()
        }
        _ => println!("compile, render <jobs> or bench"),
    }
}
