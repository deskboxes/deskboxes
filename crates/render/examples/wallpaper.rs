//! A live wallpaper for tests: a window of its own between Explorer's wallpaper and its icons, as Wallpaper
//! Engine puts one there, with a picture sliding to and fro. It goes by itself.
//!
//!     wallpaper <picture.bgra> <width> <height> <seconds> <px a second>
//!
//! (The picture is as high as the screen or higher and wider than it: what is over slides.)

use windows::core::{w, Interface, BOOL};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}

fn main() -> windows::core::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let n = |i: usize| a[i].parse::<f64>().unwrap();
    let (pw, ph) = (n(2) as u32, n(3) as u32);
    let px = std::fs::read(&a[1]).unwrap();
    unsafe {
        let top = FindWindowW(w!("Progman"), None)?;
        // (Makes the window for wallpapers, if it is not there yet.)
        SendMessageTimeoutW(top, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None);
        let host = FindWindowExW(Some(top), None, w!("WorkerW"), None)?;
        let mut r = RECT::default();
        GetClientRect(host, &mut r)?;
        let (sw, sh) = (r.right as u32, r.bottom as u32);
        assert!(pw > sw && ph >= sh, "the picture has to be bigger than {sw}x{sh}");
        let inst = GetModuleHandleW(None)?;
        let c = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("DeskboxesTestWallpaper"), ..Default::default() };
        RegisterClassW(&c);
        let h = CreateWindowExW(WS_EX_NOACTIVATE, c.lpszClassName, w!(""), WS_CHILD | WS_VISIBLE | WS_DISABLED, 0, 0, sw as i32, sh as i32, Some(host), None, Some(inst.into()), None)?;
        SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
        let (mut dev, mut ctx) = (None, None);
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
        let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
        let td = D3D11_TEXTURE2D_DESC { Width: pw, Height: ph, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
        let mut pic = None;
        dev.CreateTexture2D(&td, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr().cast(), SysMemPitch: pw * 4, SysMemSlicePitch: 0 }), Some(&mut pic))?;
        let pic = pic.unwrap();
        let fac: IDXGIFactory2 = CreateDXGIFactory1()?;
        let sd = DXGI_SWAP_CHAIN_DESC1 { Width: sw, Height: sh, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, ..Default::default() };
        let chain = fac.CreateSwapChainForHwnd(&dev, h, &sd, None, None)?;
        let t0 = std::time::Instant::now();
        let mut frames = 0;
        while t0.elapsed().as_secs_f64() < n(4) && IsWindow(Some(h)).as_bool() {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            let room = f64::from(pw - sw);
            let at = (t0.elapsed().as_secs_f64() * n(5)) % (2.0 * room);
            let x = if at > room { 2.0 * room - at } else { at } as u32;
            let back: ID3D11Texture2D = chain.GetBuffer(0)?;
            ctx.CopySubresourceRegion(&back, 0, 0, 0, 0, &pic, 0, Some(&D3D11_BOX { left: x, top: 0, front: 0, right: x + sw, bottom: sh, back: 1 }));
            chain.Present(1, DXGI_PRESENT(0)).ok()?;
            frames += 1;
        }
        println!("{:.0} frames a second", f64::from(frames) / t0.elapsed().as_secs_f64());
        let _ = (DestroyWindow(h), BOOL(0), pic.cast::<IDXGISurface>());
    }
    Ok(())
}
