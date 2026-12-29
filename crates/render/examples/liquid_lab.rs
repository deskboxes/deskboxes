//! Glass on a workbench.
//!
//! `liquid_lab compile`: compile `src/liquid.hlsl` into the files the app holds.
//! `liquid_lab render <jobs>`: draw glass over pictures. One job a line, fields apart by tabs: picture
//! (raw BGRA), its width and height, pixels to a DIP, the glass' x y w h and corner radius (DIPs), `light`,
//! `dark` or `clear` (`onlight`, `ondark`: the app's slider), the slider (0 to 1), where to write the picture with the glass on it,
//! `liquid_lab live <jobs>`: the same as the compositor makes it over a live wallpaper, on a desktop nobody sees.
//! `early` for corners as on iOS, a color (`RRGGBB`).

use deskboxes_render::*;
use windows::core::{s, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::ID3DBlob;

fn compile() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/");
    let source = std::fs::read(format!("{dir}liquid.hlsl")).unwrap();
    for (entry, kind, out) in [(s!("vs"), s!("vs_4_0"), "vs"), (s!("down"), s!("ps_4_0"), "down"), (s!("main"), s!("ps_4_0"), "glass"), (s!("rim"), s!("ps_4_0"), "rim"), (s!("clean"), s!("ps_4_0"), "clean"), (s!("edge"), s!("ps_4_0"), "edge")] {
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

/// A window with the picture, and in it a child of our kind with the glass.
fn live(jobs: &str) {
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::System::StationsAndDesktops::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;
    extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    fn pump(ms: u64) {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        let mut m = MSG::default();
        while std::time::Instant::now() < end {
            unsafe {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    }
    unsafe {
        let desk = CreateDesktopW(w!("LiquidLab"), None, None, DESKTOP_CONTROL_FLAGS(0), 0x1FF, None).unwrap();
        SetThreadDesktop(desk).unwrap();
        windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED).ok().unwrap();
        let gpu = Gpu::new().unwrap();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("LiquidLab"), ..Default::default() });
        for line in std::fs::read_to_string(jobs).unwrap().lines().filter(|l| !l.is_empty()) {
            let f: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| f[i].parse::<f32>().unwrap();
            let (w, h, scale) = (n(1) as i32, n(2) as i32, n(3));
            let px = std::fs::read(f[0]).unwrap();
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let top = CreateWindowExW(WINDOW_EX_STYLE(0), w!("LiquidLab"), w!(""), WS_POPUP, 0, 0, w, h, None, None, None, None).unwrap();
            let _ = ShowWindow(top, SW_SHOWNOACTIVATE);
            let child = CreateWindowExW(WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP, w!("LiquidLab"), w!(""), WS_CHILD | WS_VISIBLE, 0, 0, w, h, Some(top), None, None, None).unwrap();
            SetLayeredWindowAttributes(child, COLORREF(0), 255, LWA_ALPHA).unwrap();
            let dc = GetDC(Some(top));
            SetDIBitsToDevice(dc, 0, 0, w as u32, h as u32, 0, 0, 0, h as u32, px.as_ptr() as _, &info, DIB_RGB_COLORS);
            ReleaseDC(Some(top), dc);
            let glass = LiveGlass::new(&gpu, child).unwrap();
            let r = rect(n(4), n(5), n(6), n(7));
            let m = Material::new(Kind::Liquid, f[9] == "onlight", None).cleared(Some(1.0 - n(10)));
            let all = rect(0.0, 0.0, w as f32 / scale, h as f32 / scale);
            let show = |r: RectF, rad: f32| glass.set(&[Glass { mask: None, r, clip: all, rad, blur: m.blur(), material: Some(m), opacity: 1.0 }], scale, all).unwrap();
            // ("grow": from a smaller piece in its middle to the whole, bent from a picture of the smaller one. "late":
            // the same without being bent again.)
            let what = f.get(12).copied().unwrap_or("");
            let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
            let small = if matches!(what, "grow" | "late") { rect(cx - n(6) * 0.3, cy - n(7) * 0.35, n(6) * 0.6, n(7) * 0.7) } else { r };
            show(small, n(8) * n(7).min(small.bottom - small.top) / n(7));
            pump(500);
            let shoot = || {
                let s = GetDC(None);
                let mem = CreateCompatibleDC(Some(s));
                let mut bits = std::ptr::null_mut();
                let b = CreateDIBSection(Some(s), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
                let old = SelectObject(mem, b.into());
                let _ = PrintWindow(top, mem, PRINT_WINDOW_FLAGS(3));
                let _ = GdiFlush();
                let px = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
                SelectObject(mem, old);
                let _ = DeleteObject(b.into());
                let _ = DeleteDC(mem);
                ReleaseDC(None, s);
                px
            };
            // (Twice: the second time from a picture that has an edge already.)
            for _ in 0..2 {
                glass.bend_from(&gpu, &shoot(), (w as u32, h as u32), (w as f32 / scale, h as f32 / scale), (0, None), &[]).unwrap();
                pump(200);
            }
            let taken = std::time::Instant::now();
            let mut before = shoot();
            pump(60);
            if small != r {
                show(r, n(8));
                if what == "grow" {
                    glass.bend_from(&gpu, &before, (w as u32, h as u32), (w as f32 / scale, h as f32 / scale), (1, Some(taken)), &[]).unwrap();
                }
                pump(60);
            }
            // ("shade", "shaded": a light color over it in the picture, told or not. "part", "parted": over a part of it.)
            if let "shade" | "shaded" | "part" | "parted" = what {
                let at = if what.starts_with("part") { rect(r.left + 24.0, r.top + 5.0, 170.0, 32.0) } else { r };
                let rad = (at.bottom - at.top).min(n(8) * 2.0) / 2.0;
                for (i, p) in before.chunks_exact_mut(4).enumerate() {
                    let (x, y) = ((i as i32 % w) as f32 / scale + 0.5, (i as i32 / w) as f32 / scale + 0.5);
                    let (qx, qy) = ((x - (at.left + at.right) / 2.0).abs() - (at.right - at.left) / 2.0 + rad, (y - (at.top + at.bottom) / 2.0).abs() - (at.bottom - at.top) / 2.0 + rad);
                    let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad;
                    let a = 0.15 * (0.5 - d * scale).clamp(0.0, 1.0);
                    p[..3].iter_mut().for_each(|v| *v = (*v as f32 * (1.0 - a) + 255.0 * a).round() as u8);
                }
                let shades: &[Shade] = if matches!(what, "shade" | "part") { &[Shade { r: at, rad, color: [0.15; 4] }] } else { &[] };
                glass.bend_from(&gpu, &before, (w as u32, h as u32), (w as f32 / scale, h as f32 / scale), (2, None), shades).unwrap();
                pump(60);
            }
            let s = GetDC(None);
            let mem = CreateCompatibleDC(Some(s));
            let mut bits = std::ptr::null_mut();
            let b = CreateDIBSection(Some(s), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(mem, b.into());
            let _ = PrintWindow(top, mem, PRINT_WINDOW_FLAGS(3));
            let _ = GdiFlush();
            std::fs::write(f[11], std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize)).unwrap();
            SelectObject(mem, old);
            let _ = DeleteObject(b.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, s);
            drop(glass);
            let _ = DestroyWindow(top);
            println!("{}", f[11]);
        }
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
        Some("live") => live(&args[2]),
        _ => println!("compile, render <jobs> or live <jobs>"),
    }
}
