//! How busy the PC is: the processor, memory, a disk and the network, looked at once a second
//! while a System widget is shown (Windows' own counters: GetSystemTimes, GlobalMemoryStatusEx,
//! GetDiskFreeSpaceEx, GetIfTable2; nothing runs in the background).
//!
//! Small: two rings (processor, memory) and the network's speeds. Medium: the processor's last
//! minute as a line, memory, disk and network as bars and numbers. Large: the processor's and
//! the network's last minute as lines, memory and disk under them. A double-click opens Task
//! Manager.

use super::gfx::{alpha, mix, polyline, Face};
use super::{on, size_of, tr, Look};
use crate::app::App;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, rgba, Color, Dc, Paint};
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

/// How many seconds the lines show.
const KEEP: usize = 60;

#[derive(Default)]
pub struct Sys {
    pub at: Option<Instant>,
    cpu_last: Option<(u64, u64)>,
    net_last: Option<(u64, u64, Instant)>,
    /// The processor's use (0…1) each second, the oldest first.
    pub cpu: VecDeque<f32>,
    /// Bytes a second, down and up.
    pub down: VecDeque<f64>,
    pub up: VecDeque<f64>,
    pub mem: (u64, u64),
    /// Each drive shown: when it was looked at, and (used, all of it).
    disks: HashMap<String, (Instant, (u64, u64))>,
}

fn ft(f: windows::Win32::Foundation::FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

fn push<T>(q: &mut VecDeque<T>, v: T) {
    q.push_back(v);
    while q.len() > KEEP {
        q.pop_front();
    }
}

/// The bytes all real network adapters that are up have received and sent.
fn net_totals() -> Option<(u64, u64)> {
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return None;
        }
        let n = (*t).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), n);
        let (mut i, mut o) = (0u64, 0u64);
        for row in rows {
            // (Hardware adapters only: virtual switches count the same bytes again.)
            let hw = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
            if hw && row.OperStatus.0 == 1 && row.Type != 24 {
                i += row.InOctets;
                o += row.OutOctets;
            }
        }
        FreeMibTable(t as *const _);
        Some((i, o))
    }
}

impl Sys {
    /// Look at `drive` again (at most once every 30 seconds).
    fn sample_disk(&mut self, drive: &str) {
        let now = Instant::now();
        let last = self.disks.get(drive).copied();
        if last.is_some_and(|(t, _)| now.duration_since(t).as_millis() < 30_000) {
            return;
        }
        let root = windows::core::HSTRING::from(format!("{drive}\\"));
        let (mut free, mut total) = (0u64, 0u64);
        let ok = unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows::core::PCWSTR(root.as_ptr()), None, Some(&mut total), Some(&mut free)).is_ok() };
        let disk = if ok { (total.saturating_sub(free), total) } else { self.disk(drive) };
        self.disks.insert(drive.to_string(), (now, disk));
    }

    fn disk(&self, drive: &str) -> (u64, u64) {
        self.disks.get(drive).map(|(_, d)| *d).unwrap_or_default()
    }

    /// Look again (at most once a second).
    pub fn sample(&mut self, need_net: bool) -> bool {
        let now = Instant::now();
        if self.at.map(|t| now.duration_since(t).as_millis() < 900).unwrap_or(false) {
            return false;
        }
        self.at = Some(now);
        unsafe {
            use windows::Win32::Foundation::FILETIME;
            let (mut idle, mut kern, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if windows::Win32::System::Threading::GetSystemTimes(Some(&mut idle), Some(&mut kern), Some(&mut user)).is_ok() {
                // (Kernel time includes idle time.)
                let all = ft(kern).saturating_add(ft(user));
                let busy = all.saturating_sub(ft(idle));
                if let Some((b0, a0)) = self.cpu_last {
                    let da = all.saturating_sub(a0).max(1);
                    push(&mut self.cpu, (busy.saturating_sub(b0) as f64 / da as f64).clamp(0.0, 1.0) as f32);
                }
                self.cpu_last = Some((busy, all));
            }
            let mut ms = windows::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: std::mem::size_of::<windows::Win32::System::SystemInformation::MEMORYSTATUSEX>() as u32, ..Default::default() };
            if windows::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut ms).is_ok() {
                self.mem = (ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys), ms.ullTotalPhys);
            }
        }
        if need_net {
            if let Some((i, o)) = net_totals() {
                if let Some((i0, o0, t0)) = self.net_last {
                    let s = now.duration_since(t0).as_secs_f64().max(0.2);
                    push(&mut self.down, i.saturating_sub(i0) as f64 / s);
                    push(&mut self.up, o.saturating_sub(o0) as f64 / s);
                }
                self.net_last = Some((i, o, now));
            }
        }
        true
    }
}

/// The drive a widget shows: its own, else Windows' own.
pub fn drive_of(w: &Widget) -> String {
    let d = w.opt("drive");
    if d.len() == 2 && d.ends_with(':') {
        d.to_uppercase()
    } else {
        std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())
    }
}

/// "1,2 MB/s", "340 KB/s" with the user's decimal sign.
fn rate(b: f64) -> String {
    let (v, u) = if b >= 1e9 {
        (b / 1e9, "GB/s")
    } else if b >= 1e6 {
        (b / 1e6, "MB/s")
    } else if b >= 1e3 {
        (b / 1e3, "KB/s")
    } else {
        (b, "B/s")
    };
    format!("{} {u}", dec(v))
}

fn dec(v: f64) -> String {
    let s = if v >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}") };
    s.replace('.', &super::data::number_signs().1)
}

fn gb(b: u64) -> String {
    let g = b as f64 / (1u64 << 30) as f64;
    if g >= 1000.0 {
        format!("{} TB", dec(g / 1024.0))
    } else {
        format!("{} GB", dec(g))
    }
}

fn frac((used, total): (u64, u64)) -> f32 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64) as f32
    }
}

impl App {
    /// The processor's, memory's, disk's and the network's colors: each its own if chosen, else
    /// the accent, a violet, a teal and a soft text color that read on light and dark.
    fn sys_colors(&self, w: &Widget, look: &Look) -> (Color, Color, Color, Color) {
        let own = |k: &str, d: Color| super::gfx::hex(w.opt(k)).unwrap_or(d);
        let mem = if look.light { rgba(0x8A, 0x3F, 0xC8, 1.0) } else { rgba(0xC6, 0x9C, 0xFF, 1.0) };
        let disk = if look.light { rgba(0x0B, 0x7A, 0x75, 1.0) } else { rgba(0x5E, 0xD6, 0xCC, 1.0) };
        let cpu = own("cpucolor", look.accent);
        (cpu, own("memcolor", mem), own("diskcolor", disk), own("netcolor", cpu))
    }

    pub(super) fn paint_system(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let s = &self.wid.sys;
        let p = 16.0;
        let (c_cpu, c_mem, c_disk, c_net) = self.sys_colors(w, look);
        let cpu = s.cpu.back().copied().unwrap_or(0.0);
        let pct = |f: f32| format!("{}%", (f * 100.0).round() as i32);
        let net = on(w, "net", true);
        let disk = on(w, "disk", true);
        let drive = drive_of(w);
        let space = s.disk(&drive);
        let down = s.down.back().copied().unwrap_or(0.0);
        let up = s.up.back().copied().unwrap_or(0.0);
        let t_cpu = tr(l, "Processor", "Procesor");
        let t_mem = tr(l, "Memory", "Pamięć");
        match size_of(w) {
            "s" => {
                let rad = 30.0;
                let cy = if net { 62.0 } else { 74.0 };
                for (k, (f, c, name)) in [(cpu, c_cpu, tr(l, "CPU", "CPU")), (frac(s.mem), c_mem, t_mem)].into_iter().enumerate() {
                    let cx = rc.w / 2.0 + if k == 0 { -38.0 } else { 38.0 };
                    self.ring(dc, cx, cy, rad, f, c, look)?;
                    self.text(dc, &pct(f), Face::Display, 15.0, 600, cx, cy + 5.0, 0.5, 2.0 * rad, look.fg)?;
                    self.text(dc, name, Face::Text, 11.5, 400, cx, cy + rad + 17.0, 0.5, 74.0, look.fg2)?;
                }
                if net {
                    self.text(dc, &format!("\u{2193} {}   \u{2191} {}", rate(down), rate(up)), Face::Small, 11.0, 400, rc.w / 2.0, rc.h - 13.0, 0.5, rc.w - 16.0, look.fg3)?;
                }
                Ok(())
            }
            "m" => {
                // Left: the processor's minute. Right: memory, disk, network.
                let half = rc.w / 2.0;
                self.text(dc, t_cpu, Face::Text, 12.0, 400, p, 28.0, 0.0, half - p, look.fg2)?;
                self.text(dc, &pct(cpu), Face::Display, 26.0, 600, p, 60.0, 0.0, half - p, look.fg)?;
                self.graph(dc, &s.cpu.iter().map(|v| *v as f64).collect::<Vec<_>>(), Some(1.0), Rect::new(p, 72.0, half - p - 8.0, rc.h - 72.0 - p), c_cpu, look)?;
                let x = half + 8.0;
                let bw = rc.w - x - p;
                let mut y = 28.0;
                let bar = |dc: &Dc, name: &str, val: String, f: f32, c: Color, y: f32| -> r::R<()> {
                    self.text(dc, name, Face::Text, 12.0, 400, x, y, 0.0, bw * 0.55, look.fg2)?;
                    self.text(dc, &val, Face::Text, 12.0, 600, x + bw, y, 1.0, bw * 0.6, look.fg)?;
                    self.bar(dc, Rect::new(x, y + 7.0, bw, 5.0), f, c, look)
                };
                bar(dc, t_mem, format!("{} / {}", gb(s.mem.0), gb(s.mem.1)), frac(s.mem), c_mem, y)?;
                y += 42.0;
                if disk {
                    bar(dc, &format!("{} {drive}", tr(l, "Disk", "Dysk")), format!("{} {}", gb(space.1.saturating_sub(space.0)), tr(l, "free", "wolne")), frac(space), c_disk, y)?;
                    y += 42.0;
                }
                if net {
                    self.text(dc, &format!("\u{2193} {}", rate(down)), Face::Text, 12.0, 600, x, y, 0.0, bw / 2.0, look.fg)?;
                    self.text(dc, &format!("\u{2191} {}", rate(up)), Face::Text, 12.0, 600, x + bw, y, 1.0, bw / 2.0, look.fg2)?;
                }
                Ok(())
            }
            _ => {
                let iw = rc.w - 2.0 * p;
                let mut y = 28.0;
                self.text(dc, t_cpu, Face::Text, 12.0, 400, p, y, 0.0, iw / 2.0, look.fg2)?;
                self.text(dc, &pct(cpu), Face::Display, 22.0, 600, p + iw, y + 2.0, 1.0, iw / 2.0, look.fg)?;
                let gh = if net { 70.0 } else { 120.0 };
                self.graph(dc, &s.cpu.iter().map(|v| *v as f64).collect::<Vec<_>>(), Some(1.0), Rect::new(p, y + 10.0, iw, gh), c_cpu, look)?;
                y += gh + 34.0;
                if net {
                    self.text(dc, tr(l, "Network", "Sieć"), Face::Text, 12.0, 400, p, y, 0.0, iw / 3.0, look.fg2)?;
                    self.text(dc, &format!("\u{2193} {}   \u{2191} {}", rate(down), rate(up)), Face::Text, 12.0, 600, p + iw, y, 1.0, iw * 0.7, look.fg)?;
                    let hi = s.down.iter().chain(s.up.iter()).copied().fold(64_000.0f64, f64::max);
                    let at = Rect::new(p, y + 10.0, iw, 56.0);
                    self.graph(dc, &s.down.iter().copied().collect::<Vec<_>>(), Some(hi), at, c_net, look)?;
                    self.graph(dc, &s.up.iter().copied().collect::<Vec<_>>(), Some(hi), at, mix(look.fg2, c_net, 0.25), look)?;
                    y += 56.0 + 34.0;
                }
                let bar = |dc: &Dc, name: &str, val: String, f: f32, c: Color, y: f32| -> r::R<()> {
                    self.text(dc, name, Face::Text, 12.0, 400, p, y, 0.0, iw * 0.5, look.fg2)?;
                    self.text(dc, &val, Face::Text, 12.0, 600, p + iw, y, 1.0, iw * 0.6, look.fg)?;
                    self.bar(dc, Rect::new(p, y + 7.0, iw, 5.0), f, c, look)
                };
                bar(dc, t_mem, format!("{} / {}", gb(s.mem.0), gb(s.mem.1)), frac(s.mem), c_mem, y)?;
                if disk {
                    bar(dc, &format!("{} {drive}", tr(l, "Disk", "Dysk")), format!("{} {} {}", gb(space.1.saturating_sub(space.0)), tr(l, "free of", "wolne z"), gb(space.1)), frac(space), c_disk, y + 38.0)?;
                }
                Ok(())
            }
        }
    }

    /// A ring filled `f` of the way round from the top, clockwise.
    #[allow(clippy::too_many_arguments)]
    fn ring(&self, dc: &Dc, cx: f32, cy: f32, rad: f32, f: f32, c: Color, look: &Look) -> r::R<()> {
        r::stroke_round(dc, r::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, look.line, 5.0)?;
        let f = f.clamp(0.0, 1.0);
        if f <= 0.002 {
            return Ok(());
        }
        let n = (f * 72.0).ceil().max(2.0) as usize;
        let pts: Vec<(f32, f32)> = (0..=n)
            .map(|i| {
                let a = -std::f32::consts::FRAC_PI_2 + f * std::f32::consts::TAU * i as f32 / n as f32;
                (cx + rad * a.cos(), cy + rad * a.sin())
            })
            .collect();
        let g = polyline(&self.gpu.factory, &pts, false)?;
        let sh = self.shapes()?;
        super::gfx::stroke_c(dc, &g, c, 5.0, &sh.round)
    }

    fn bar(&self, dc: &Dc, at: Rect, f: f32, c: Color, look: &Look) -> r::R<()> {
        r::fill_round(dc, super::gfx::rf(at), at.h / 2.0, look.line)?;
        let w = (at.w * f.clamp(0.0, 1.0)).max(at.h);
        r::fill_round(dc, r::rect(at.x, at.y, w, at.h), at.h / 2.0, c)
    }

    /// The last minute as a line over a fading fill, the newest at the right; `hi` the top
    /// (else the highest).
    fn graph(&self, dc: &Dc, v: &[f64], hi: Option<f64>, at: Rect, c: Color, look: &Look) -> r::R<()> {
        r::fill_rect(dc, r::rect(at.x, at.bottom() - 0.5, at.w, 1.0), look.line)?;
        if v.len() < 2 || at.h < 4.0 {
            return Ok(());
        }
        let hi = hi.unwrap_or_else(|| v.iter().copied().fold(1e-6, f64::max)).max(1e-6);
        let step = at.w / (KEEP - 1) as f32;
        let x0 = at.right() - (v.len() - 1) as f32 * step;
        let pts: Vec<(f32, f32)> = v.iter().enumerate().map(|(i, y)| (x0 + i as f32 * step, at.bottom() - 1.0 - ((y / hi).clamp(0.0, 1.0) as f32) * (at.h - 2.0))).collect();
        let f = &self.gpu.factory;
        let mut poly = pts.clone();
        poly.push((at.right(), at.bottom()));
        poly.push((x0, at.bottom()));
        let g = polyline(f, &poly, true)?;
        let br = Paint::linear(0.0, at.y, 0.0, at.bottom(), &[(0.0, alpha(c, 0.3)), (1.0, alpha(c, 0.0))]);
        super::gfx::fill(dc, &g, &br)?;
        let g = polyline(f, &pts, false)?;
        let sh = self.shapes()?;
        super::gfx::stroke_c(dc, &g, c, 1.6, &sh.round)
    }

    /// Look again if a System widget is visible on this screen (true: something changed).
    pub(super) fn system_due(&mut self) -> bool {
        if crate::seen::unseen(self.hwnd) {
            return false;
        }
        let mut any = false;
        let mut need_net = false;
        let mut drives: Vec<String> = Vec::new();
        for w in self.shown_widgets().filter(|w| w.kind == "system") {
            any = true;
            if on(w, "net", true) {
                need_net = true;
            }
            if size_of(w) != "s" && on(w, "disk", true) {
                drives.push(drive_of(w));
            }
        }
        if !any {
            return false;
        }
        for d in &drives {
            self.wid.sys.sample_disk(d);
        }
        self.wid.sys.sample(need_net)
    }
}

/// Task Manager, as Ctrl+Shift+Esc opens it.
pub fn task_manager() {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), windows::core::w!("taskmgr.exe"), windows::core::PCWSTR::null(), windows::core::PCWSTR::null(), SW_SHOWNORMAL);
    }
}
