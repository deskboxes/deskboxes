//! What reaches the screen: each picture Windows shows, when, and what changed in a strip of it.
//! `onscreen <x> <y> <w> <h> <seconds> <out.txt> [<out.bin>]`: a line for each: ms, pictures since the last, how much of
//! the strip changed, the first and last changed column. The strip itself (BGRA, half size) goes to the second file.
use std::io::Write;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Performance::*;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let n = |i: usize| a[i].parse::<u32>().unwrap();
    let (x, y, w, h, secs) = (n(1), n(2), n(3), n(4), n(5) as f64);
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let f: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        // (The adapter the main screen is on.)
        let (adapter, output) = (0..).map_while(|i| f.EnumAdapters1(i).ok()).find_map(|ad| ad.EnumOutputs(0).ok().map(|o| (ad, o))).expect("a screen");
        let mut dev = None;
        let mut ctx = None;
        D3D11CreateDevice(&adapter.cast::<IDXGIAdapter>().unwrap(), windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).unwrap();
        let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
        let dup = output.cast::<IDXGIOutput1>().unwrap().DuplicateOutput(&dev).expect("the screen can be copied");
        let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
        let mut st = None;
        dev.CreateTexture2D(&desc, None, Some(&mut st)).unwrap();
        let st = st.unwrap();
        let (mut hz, mut t0) = (0i64, 0i64);
        QueryPerformanceFrequency(&mut hz).unwrap();
        QueryPerformanceCounter(&mut t0).unwrap();
        let ms = |t: i64| (t - t0) as f64 * 1000.0 / hz as f64;
        let mut out = std::io::BufWriter::new(std::fs::File::create(&a[6]).unwrap());
        let mut bin = a.get(7).map(|p| std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
        let mut last: Vec<u8> = vec![];
        let mut now = 0;
        while ms(now) < secs * 1000.0 {
            QueryPerformanceCounter(&mut now).unwrap();
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            if dup.AcquireNextFrame(100, &mut info, &mut res).is_err() {
                continue;
            }
            if info.LastPresentTime != 0 {
                let t: ID3D11Texture2D = res.unwrap().cast().unwrap();
                let from = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
                ctx.CopySubresourceRegion(&st, 0, 0, 0, 0, &t, 0, Some(&from));
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
                let mut px = Vec::with_capacity((w / 2 * (h / 2) * 4) as usize);
                for r in (0..h / 2 * 2).step_by(2) {
                    let row = std::slice::from_raw_parts((m.pData as *const u8).add((r * m.RowPitch) as usize), w as usize * 4);
                    row.chunks_exact(8).for_each(|p| px.extend_from_slice(&p[..4]));
                }
                ctx.Unmap(&st, 0);
                let cols = (w / 2) as usize;
                let (mut sum, mut lo, mut hi) = (0u64, cols, 0);
                if last.len() == px.len() {
                    for (i, (a, b)) in px.chunks_exact(4).zip(last.chunks_exact(4)).enumerate() {
                        let d = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>();
                        sum += d;
                        if d > 24 {
                            (lo, hi) = (lo.min(i % cols), hi.max(i % cols));
                        }
                    }
                }
                writeln!(out, "{:.3} {} {:.3} {} {}", ms(info.LastPresentTime), info.AccumulatedFrames, sum as f64 / (px.len() / 4) as f64, lo * 2, hi * 2).unwrap();
                if let Some(b) = &mut bin {
                    b.write_all(&px).unwrap();
                }
                last = px;
            }
            dup.ReleaseFrame().unwrap();
        }
    }
}
