//! How busy the PC is: the processor, memory, a disk and the network, looked at once a second
//! while a System widget is shown (Windows' own counters: GetSystemTimes, GlobalMemoryStatusEx,
//! GetDiskFreeSpaceEx, GetIfTable2; nothing runs in the background).
//!
//! Small: two rings (processor, memory) and the network's speeds. Medium: the processor's last
//! minute as a line, memory, disk and network as bars and numbers. Large: the processor's and
//! the network's last minute as lines, memory and disk under them. A double-click opens Task
//! Manager.

use super::gfx::{alpha, polyline};
use super::win::{self, Type, EDGE, HEADER};
use super::{icons, on, size_of, Look};
use crate::app::App;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, Color, Dc, Paint};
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

/// The same without the unit, before another in the same one.
fn short(b: u64) -> String {
    dec(b as f64 / (1u64 << 30) as f64)
}

fn pct(f: f32) -> String {
    format!("{}%", (f * 100.0).round() as i32)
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
    /// the accent, the network's the processor's.
    fn sys_colors(&self, w: &Widget, look: &Look) -> [Color; 4] {
        let own = |k: &str, or: Color| super::gfx::hex(w.opt(k)).unwrap_or(or);
        let cpu = own("cpucolor", look.accent);
        [cpu, own("memcolor", look.accent), own("diskcolor", look.accent), own("netcolor", cpu)]
    }

    pub(super) fn paint_system(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        use deskboxes_i18n::{t, S};
        let (l, s, size) = (self.lang, &self.wid.sys, size_of(w));
        let [c_cpu, c_mem, c_disk, c_net] = self.sys_colors(w, look);
        let cpu = s.cpu.back().copied().unwrap_or(0.0);
        let (net, disk, drive) = (on(w, "net", true), on(w, "disk", true), drive_of(w));
        let space = s.disk(&drive);
        let load: Vec<f64> = s.cpu.iter().map(|v| f64::from(*v)).collect();
        let last = |v: &VecDeque<f64>| rate(v.back().copied().unwrap_or(0.0));
        let (down, up) = (format!("\u{2193} {}", last(&s.down)), format!("\u{2191} {}", last(&s.up)));
        let disk_name = format!("{} {drive}", t(l, S::WDisk));
        let free = gb(space.1.saturating_sub(space.0));
        let at = win::content(rc);
        let mut right = rc.w - EDGE;
        if net && size == "m" {
            right -= self.win_text(dc, &format!("{down}  {up}"), Type::Caption, right, HEADER / 2.0, 1.0, 180.0, look.fg2)? + 8.0;
        }
        self.win_header(dc, &icons::PULSE, self.widget_label("wSystem"), right, look)?;
        match size {
            "s" => {
                let h = at.h / if net { 3.0 } else { 2.0 };
                let bar = |i: usize, name: &str, f: f32, c: Color| -> r::R<()> {
                    let y = at.y + i as f32 * h;
                    self.win_text(dc, name, Type::Caption, at.x, y + 11.0, 0.0, at.w - 44.0, look.fg2)?;
                    self.win_text(dc, &pct(f), Type::Body, at.right(), y + 10.0, 1.0, 44.0, look.fg)?;
                    self.win_bar(dc, at.x, y + 25.0, at.w, f, c, look)
                };
                bar(0, t(l, S::WProcessor), cpu, c_cpu)?;
                bar(1, t(l, S::WMemory), frac(s.mem), c_mem)?;
                if net {
                    let cy = at.bottom() - 10.0;
                    self.win_text(dc, &down, Type::Caption, at.x, cy, 0.0, at.w / 2.0, look.fg2)?;
                    self.win_text(dc, &up, Type::Caption, at.right(), cy, 1.0, at.w / 2.0, look.fg2)?;
                }
                Ok(())
            }
            "m" => {
                let n = if disk { 3.0 } else { 2.0 };
                let wide = (at.w - 4.0 * (n - 1.0)) / n;
                let card = |i: usize| Rect::new(at.x + i as f32 * (wide + 4.0), at.y, wide, at.h);
                let c = card(0);
                self.sys_card(dc, c, t(l, S::WProcessor), cpu, look)?;
                self.graph(dc, &load, Some(1.0), Rect::new(c.x + 8.0, c.y + 56.0, c.w - 16.0, c.h - 64.0), c_cpu)?;
                self.sys_meter(dc, card(1), t(l, S::WMemory), frac(s.mem), &format!("{} / {}", short(s.mem.0), gb(s.mem.1)), c_mem, look)?;
                if disk {
                    self.sys_meter(dc, card(2), &disk_name, frac(space), &format!("{free} {}", t(l, S::WFree)), c_disk, look)?;
                }
                Ok(())
            }
            _ => {
                let low = 88.0;
                let chart = |y: f32, h: f32| Rect::new(at.x + 104.0, y + 12.0, at.w - 116.0, h - 24.0);
                let high = (at.h - low - 4.0 - if net { low + 4.0 } else { 0.0 }).max(low);
                self.sys_card(dc, Rect::new(at.x, at.y, at.w, high), t(l, S::WProcessor), cpu, look)?;
                self.graph(dc, &load, Some(1.0), chart(at.y, high), c_cpu)?;
                let mut y = at.y + high + 4.0;
                if net {
                    self.win_card(dc, Rect::new(at.x, y, at.w, low), 0.0, look)?;
                    for (i, (s, t, c)) in [(t(l, S::WNetwork), Type::Caption, look.fg2), (&down, Type::Body, look.fg), (&up, Type::Body, look.fg)].into_iter().enumerate() {
                        self.win_text(dc, s, t, at.x + 12.0, y + 20.0 + 23.0 * i as f32, 0.0, 88.0, c)?;
                    }
                    let hi = s.down.iter().chain(s.up.iter()).copied().fold(64_000.0f64, f64::max);
                    self.graph(dc, &s.down.iter().copied().collect::<Vec<_>>(), Some(hi), chart(y, low), c_net)?;
                    self.graph(dc, &s.up.iter().copied().collect::<Vec<_>>(), Some(hi), chart(y, low), look.fg3)?;
                    y += low + 4.0;
                }
                let wide = if disk { (at.w - 4.0) / 2.0 } else { at.w };
                self.sys_meter(dc, Rect::new(at.x, y, wide, low), t(l, S::WMemory), frac(s.mem), &format!("{} / {}", short(s.mem.0), gb(s.mem.1)), c_mem, look)?;
                if disk {
                    self.sys_meter(dc, Rect::new(at.x + wide + 4.0, y, wide, low), &disk_name, frac(space), &format!("{free} {} {}", t(l, S::WFreeOf), gb(space.1)), c_disk, look)?;
                }
                Ok(())
            }
        }
    }

    /// A card with a name and how much of it is in use.
    fn sys_card(&self, dc: &Dc, at: Rect, name: &str, f: f32, look: &Look) -> r::R<()> {
        self.win_card(dc, at, 0.0, look)?;
        let pad = if at.w > 110.0 { 12.0 } else { 8.0 };
        self.win_text(dc, name, Type::Caption, at.x + pad, at.y + 16.0, 0.0, at.w - 2.0 * pad, look.fg2)?;
        self.win_text(dc, &pct(f), Type::Subtitle, at.x + pad, at.y + 38.0, 0.0, at.w - 2.0 * pad, look.fg).map(|_| ())
    }

    /// The same with a bar, and what that is in numbers under it.
    #[allow(clippy::too_many_arguments)]
    fn sys_meter(&self, dc: &Dc, at: Rect, name: &str, f: f32, said: &str, c: Color, look: &Look) -> r::R<()> {
        self.sys_card(dc, at, name, f, look)?;
        let pad = if at.w > 110.0 { 12.0 } else { 8.0 };
        self.win_bar(dc, at.x + pad, at.y + 58.0, at.w - 2.0 * pad, f, c, look)?;
        self.win_text(dc, said, Type::Caption, at.x + pad, at.bottom() - 15.0, 0.0, at.w - 2.0 * pad, look.fg2).map(|_| ())
    }

    /// The last minute as a line over a fading fill, the newest at the right; `hi` the top
    /// (else the highest).
    fn graph(&self, dc: &Dc, v: &[f64], hi: Option<f64>, at: Rect, c: Color) -> r::R<()> {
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
        let br = Paint::linear(0.0, at.y, 0.0, at.bottom(), &[(0.0, alpha(c, 0.18)), (1.0, alpha(c, 0.0))]);
        super::gfx::fill(dc, &g, &br)?;
        let g = polyline(f, &pts, false)?;
        let sh = self.shapes()?;
        super::gfx::stroke_c(dc, &g, c, 1.5, &sh.round)?;
        Ok(())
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
    if deskboxes_shell::not_opened("Task Manager") {
        return;
    }
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), windows::core::w!("taskmgr.exe"), windows::core::PCWSTR::null(), windows::core::PCWSTR::null(), SW_SHOWNORMAL);
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/system.rs"));
