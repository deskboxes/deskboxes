//! How busy the PC is: the processor, the graphics card, memory, a disk and the network, looked at
//! once a second while a System widget is shown (Windows' own counters: GetSystemTimes,
//! GlobalMemoryStatusEx, GetDiskFreeSpaceEx, GetIfTable2, and `gpu`; nothing runs in the background).
//!
//! Small: each a name, a number and a bar, and the network's speeds. Medium: a card each, the
//! processor's and the graphics card's last minute as lines, the network in the header. Large: the
//! same two beside each other, the network's last minute, memory and disk under them. Which of them
//! show is the user's choice (`Shown`). A double-click opens Task Manager.

pub mod gpu;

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
    gpu: gpu::Reader,
    gpu_sampled_at: Option<Instant>,
    /// The use (0 to 1) of each graphics card each second, and of the busiest ("").
    gpus: HashMap<String, VecDeque<f32>>,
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
        let now = crate::beat::now();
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
    pub fn sample(&mut self, need_net: bool, need_gpu: bool) -> bool {
        let now = crate::beat::now();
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
        if need_gpu {
            let reading = self.gpu.next();
            self.accept_gpu(now, reading);
        }
        true
    }

    fn accept_gpu(&mut self, now: Instant, reading: Option<gpu::Reading>) {
        // Polls and the worker need not run in lockstep. Allow a short gap, but never
        // present a failed read or a queued reading from before sleep as current.
        const FRESH: std::time::Duration = std::time::Duration::from_secs(3);
        if matches!(reading, Some(gpu::Reading::Unavailable)) || self.gpu_sampled_at.is_some_and(|t| now.saturating_duration_since(t) >= FRESH) {
            self.gpus.clear();
            self.gpu_sampled_at = None;
        }
        if let Some(gpu::Reading::Measured { at, busy }) = reading {
            if now.saturating_duration_since(at) >= FRESH { return; }
            self.gpu_sampled_at = Some(at);
            let cards = self.gpu.cards();
            for id in cards.iter().map(|c| c.id.as_str()).chain([""]) {
                push(self.gpus.entry(id.into()).or_default(), gpu::of(&cards, &busy, id));
            }
        }
    }

    /// The PC's graphics cards.
    pub fn cards(&self) -> Vec<gpu::Card> {
        self.gpu.cards()
    }

    /// The last minute of the graphics card `w` shows: the one chosen, else (or if that is gone) the
    /// busiest.
    fn gpu_load(&self, w: &Widget) -> Option<&VecDeque<f32>> {
        let chosen = Some(w.opt("gpucard")).filter(|id| self.cards().iter().any(|c| c.id == *id));
        self.gpus.get(chosen.unwrap_or(""))
    }

    /// Another PC's readings, from a file (`DBX_SYSTEM`, tools/checks/widgets.py).
    #[cfg(debug_assertions)]
    fn made_up(&mut self, file: &std::ffi::OsStr) -> bool {
        let Some(v) = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return false };
        let row = |v: &serde_json::Value| v.as_array().into_iter().flatten().filter_map(|n| n.as_f64()).collect::<Vec<f64>>();
        let two = |v: &serde_json::Value| (v[0].as_u64().unwrap_or(0), v[1].as_u64().unwrap_or(0));
        self.cpu = row(&v["cpu"]).into_iter().map(|n| n as f32).collect();
        (self.down, self.up, self.mem) = (row(&v["down"]).into(), row(&v["up"]).into(), two(&v["mem"]));
        self.disks.insert("C:".into(), (Instant::now(), two(&v["disk"])));
        let cards: Vec<(&str, Vec<f64>)> = v["cards"].as_array().into_iter().flatten().map(|c| (c["name"].as_str().unwrap_or(""), row(&c["use"]))).collect();
        self.gpu.made_up(&cards.iter().map(|c| c.0).collect::<Vec<_>>());
        self.gpus.clear();
        for (i, card) in self.cards().iter().enumerate() {
            self.gpus.insert(card.id.clone(), cards[i].1.iter().map(|n| *n as f32).collect());
        }
        if let Some(most) = cards.iter().map(|c| c.1.len()).max().filter(|n| *n > 0) {
            self.gpus.insert(String::new(), (0..most).map(|i| cards.iter().filter_map(|c| c.1.get(i)).fold(0.0, |a: f64, b| a.max(*b)) as f32).collect());
        }
        self.at = Some(crate::beat::now());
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

fn pct(f: Option<f32>) -> String {
    f.map_or("\u{2013}".into(), |f| format!("{}%", (f * 100.0).round() as i32))
}

fn frac((used, total): (u64, u64)) -> f32 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64) as f32
    }
}

/// The readings a widget shows.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Shown {
    pub cpu: bool,
    pub gpu: bool,
    pub mem: bool,
    pub disk: bool,
    pub net: bool,
}

impl Shown {
    /// The ones turned on. `card`: there is a graphics card.
    pub fn of(w: &Widget, card: bool) -> Self {
        let s = Self { cpu: on(w, "cpu", true), gpu: card && on(w, "gpu", false), mem: on(w, "mem", true), disk: on(w, "disk", true), net: on(w, "net", true) };
        // (Never an empty widget: only the graphics card was on, and this PC has none.)
        Self { cpu: s.cpu || s.count() == 0, ..s }
    }

    /// Those there is room for in its size.
    pub fn fitting(self, size: &str) -> Self {
        Self { disk: self.disk && (size != "s" || self.count() == 1), ..self }
    }

    pub fn count(self) -> usize {
        [self.cpu, self.gpu, self.mem, self.disk, self.net].iter().filter(|v| **v).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(o: &[(&str, &str)]) -> Widget {
        Widget { kind: "system".into(), opts: o.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() }
    }

    /// One from before the graphics card stays as it was; a new one has it.
    #[test]
    fn an_older_widget_stays_as_it_was_and_a_new_one_has_the_graphics_card() {
        assert_eq!(Shown::of(&with(&[]), true), Shown { cpu: true, gpu: false, mem: true, disk: true, net: true });
        assert_eq!(Shown::of(&super::super::new_widget("system"), true).count(), 5);
        assert_eq!(Shown::of(&with(&[("cpu", "0"), ("gpu", "1"), ("mem", "0"), ("disk", "0"), ("net", "0")]), true), Shown { gpu: true, ..Default::default() });
    }

    /// This PC's own graphics cards, from the counters to what the widget draws.
    #[test]
    fn the_graphics_card_is_read_when_it_is_shown() {
        let mut s = Sys::default();
        s.sample(false, false);
        assert!(s.gpus.is_empty());
        let cards = s.cards();
        let end = Instant::now() + std::time::Duration::from_secs(20);
        while s.gpus.is_empty() && Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(100));
            s.at = None;
            s.sample(false, true);
        }
        for id in cards.iter().map(|c| c.id.as_str()).chain(["", "gone"]) {
            let load = s.gpu_load(&with(&[("gpucard", id)])).unwrap_or_else(|| panic!("nothing of {id}"));
            assert!(load.iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }

    #[test]
    fn without_a_graphics_card_there_is_nothing_about_one() {
        assert!(!Shown::of(&super::super::new_widget("system"), false).gpu);
    }

    /// (A widget with only the graphics card, on a PC without one.)
    #[test]
    fn something_always_shows() {
        let only = with(&[("cpu", "0"), ("gpu", "1"), ("mem", "0"), ("disk", "0"), ("net", "0")]);
        assert_eq!(Shown::of(&only, false), Shown { cpu: true, ..Default::default() });
    }

    #[test]
    fn a_small_one_has_no_room_for_the_disk_beside_others() {
        let all = Shown { cpu: true, gpu: true, mem: true, disk: true, net: true };
        assert_eq!(all.fitting("s"), Shown { disk: false, ..all });
        assert_eq!((all.fitting("m"), all.fitting("l")), (all, all));
        let disk = Shown { disk: true, ..Default::default() };
        assert_eq!(disk.fitting("s"), disk);
    }
}

/// A reading's place in the widget.
#[derive(Clone, Copy, PartialEq)]
enum Cell {
    Cpu,
    Gpu,
    Mem,
    Disk,
    Net,
}

/// From this width on a card has its line beside its name, else under it.
const WIDE: f32 = 240.0;

impl App {
    /// The readings `w` shows. (Whether there is a graphics card is only looked at if it is asked for.)
    fn sys_shown(&self, w: &Widget) -> Shown {
        Shown::of(w, on(w, "gpu", false) && !self.wid.sys.cards().is_empty())
    }

    /// What Settings needs to know of `w`: its readings, whether the network's are lines, the graphics cards.
    pub(super) fn sys_json(&self, w: &Widget) -> serde_json::Value {
        if w.kind != "system" {
            return serde_json::Value::Null;
        }
        let (cards, net) = (self.wid.sys.cards(), Shown { net: true, ..Default::default() });
        let s = Shown::of(w, !cards.is_empty());
        serde_json::json!({
            "cpu": s.cpu, "gpu": s.gpu, "mem": s.mem, "disk": s.disk, "net": s.net,
            "netLine": size_of(w) == "l" || (size_of(w) == "m" && s == net),
            "cards": cards.iter().map(|c| serde_json::json!({ "id": c.id, "name": c.name })).collect::<Vec<_>>(),
        })
    }

    /// A reading's name, color, use (none known yet: None) and that in numbers: the longest first, the
    /// last one in two lines.
    fn sys_reading(&self, w: &Widget, what: Cell, look: &Look) -> (String, Color, Option<f32>, Vec<String>) {
        use deskboxes_i18n::{t, S};
        let (l, s) = (self.lang, &self.wid.sys);
        // (Each its own color if chosen, else the accent; the network's the processor's.)
        let own = |k: &str, or: Color| super::gfx::hex(w.opt(k)).unwrap_or(or);
        match what {
            Cell::Cpu => (t(l, S::WProcessor).into(), own("cpucolor", look.accent), Some(s.cpu.back().copied().unwrap_or(0.0)), vec![]),
            Cell::Gpu => (t(l, S::WGraphics).into(), own("gpucolor", look.accent), s.gpu_load(w).and_then(|v| v.back()).copied(), vec![]),
            Cell::Mem => (t(l, S::WMemory).into(), own("memcolor", look.accent), Some(frac(s.mem)), vec![format!("{} / {}", short(s.mem.0), gb(s.mem.1)), format!("{} /\n{}", short(s.mem.0), gb(s.mem.1))]),
            Cell::Disk => {
                let drive = drive_of(w);
                let space = s.disk(&drive);
                let free = gb(space.1.saturating_sub(space.0));
                (format!("{} {drive}", t(l, S::WDisk)), own("diskcolor", look.accent), Some(frac(space)), vec![format!("{free} {} {}", t(l, S::WFreeOf), gb(space.1)), format!("{free} {}", t(l, S::WFree)), format!("{free}\n{}", t(l, S::WFree))])
            }
            Cell::Net => (t(l, S::WNetwork).into(), own("netcolor", own("cpucolor", look.accent)), None, vec![]),
        }
    }

    /// On glass: a ring for each, how much of it is in use under that. Large: the processor's last minute and the network's
    /// below.
    fn paint_glass_system(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        use super::gfx::Face;
        use super::glass::{tinted, GREEN, ORANGE, RED};
        let size = size_of(w);
        let shown = self.sys_shown(w).fitting(size);
        let meters: Vec<Cell> = [(Cell::Cpu, shown.cpu), (Cell::Gpu, shown.gpu), (Cell::Mem, shown.mem), (Cell::Disk, shown.disk)].into_iter().filter(|c| c.1).map(|c| c.0).collect();
        let say = |s: &str, size: f32, weight: i32, x: f32, cy: f32, align: f32, wide: f32, c: Color| self.text(dc, s, if size >= 20.0 { Face::Display } else { Face::Text }, size, weight, x, cy + size * 0.352, align, wide, c);
        let quiet = alpha(look.fg, 0.6);
        let short = |c: Cell| match c {
            Cell::Cpu => "CPU".to_string(),
            Cell::Gpu => "GPU".to_string(),
            Cell::Mem => "RAM".to_string(),
            _ => drive_of(w),
        };
        // (By how much is in use, unless one is given a color.)
        let own = |c: Cell| {
            let key = match c {
                Cell::Cpu => "cpucolor",
                Cell::Gpu => "gpucolor",
                Cell::Mem => "memcolor",
                Cell::Disk => "diskcolor",
                Cell::Net if super::gfx::hex(w.opt("netcolor")).is_some() => "netcolor",
                Cell::Net => "cpucolor",
            };
            super::gfx::hex(w.opt(key))
        };
        let ink = |c: Cell, f: f32| own(c).unwrap_or_else(|| tinted(if f >= 0.92 { RED } else if f >= 0.8 { ORANGE } else { GREEN }, look));
        let part = |c: Cell| self.sys_reading(w, c, look).2;
        let (down, up) = self.sys_rates();
        if size == "s" {
            let n = meters.len();
            if n == 0 {
                say(&down, 20.0, 500, EDGE, rc.h / 2.0 - 13.0, 0.0, rc.w - 2.0 * EDGE, look.fg)?;
                return say(&up, 20.0, 500, EDGE, rc.h / 2.0 + 13.0, 0.0, rc.w - 2.0 * EDGE, look.fg).map(|_| ());
            }
            // (One is large, up to four share the square.)
            let (rad, wide) = if n == 1 { (52.0, 9.0) } else { (28.5, 5.6) };
            for (i, c) in meters.iter().enumerate() {
                let (col, row) = ((i % 2) as f32, (i / 2) as f32);
                let cx = if n == 1 { rc.w / 2.0 } else { rc.w / 2.0 + (col - 0.5) * 69.0 };
                let cy = if n == 1 { rc.h / 2.0 } else if n == 2 { rc.h / 2.0 } else { rc.h / 2.0 + (row - 0.5) * 69.0 };
                let f = part(*c);
                self.glass_ring(dc, (cx, cy, rad), wide, f.unwrap_or(0.0), ink(*c, f.unwrap_or(0.0)), look)?;
                let k: f32 = if n == 1 { 1.9 } else { 1.0 };
                say(&short(*c), 11.0 * k.min(1.3), 600, cx, cy - 7.0 * k, 0.5, rad * 1.6, quiet)?;
                say(&pct(f), 13.0 * k, 700, cx, cy + 7.0 * k, 0.5, rad * 1.7, look.fg)?;
            }
            // (The network in the place that is left, or under two.)
            if shown.net && n == 3 {
                let cx = rc.w / 2.0 + 34.5;
                say(&down, 11.0, 600, cx, rc.h / 2.0 + 27.0, 0.5, 64.0, look.fg)?;
                say(&up, 11.0, 600, cx, rc.h / 2.0 + 43.0, 0.5, 64.0, quiet)?;
            } else if shown.net && n == 2 {
                say(&down, 11.0, 600, rc.w / 2.0, rc.h - 36.0, 0.5, rc.w - 2.0 * EDGE, look.fg)?;
                say(&up, 11.0, 600, rc.w / 2.0, rc.h - 21.0, 0.5, rc.w - 2.0 * EDGE, quiet)?;
            }
            return Ok(());
        }
        let n = meters.len().max(1) as f32;
        let pitch = if n > 3.0 { 81.6 } else { 96.0 };
        // (The medium one with the network under them: all of it a little higher, as much room over it as under it.)
        let cy = if size == "m" && shown.net { 54.0 } else { 63.5 };
        for (i, c) in meters.iter().enumerate() {
            let cx = rc.w / 2.0 + (i as f32 - (n - 1.0) / 2.0) * pitch;
            let f = part(*c);
            self.glass_ring(dc, (cx, cy, 30.3), 5.6, f.unwrap_or(0.0), ink(*c, f.unwrap_or(0.0)), look)?;
            say(&short(*c), 13.0, 600, cx, cy, 0.5, 50.0, look.fg)?;
            say(&pct(f), 20.0, 400, cx, cy + 56.0, 0.5, pitch, look.fg)?;
        }
        let s = &self.wid.sys;
        let (x, wide) = (EDGE, rc.w - 2.0 * EDGE);
        let network = |y: f32, h: f32| -> r::R<()> {
            say(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WNetwork), 13.0, 600, x, y + 18.0, 0.0, 100.0, look.fg)?;
            say(&format!("{down}   {up}"), 12.0, 500, x + wide, y + 18.0, 1.0, wide - 100.0, quiet)?;
            let got: Vec<f64> = s.down.iter().copied().collect();
            self.graph(dc, &got, Some(got.iter().copied().fold(64_000.0f64, f64::max)), Rect::new(x + 1.0, y + 32.0, wide - 2.0, h - 40.0), own(Cell::Net).unwrap_or_else(|| tinted(super::glass::BLUE, look)))
        };
        if size != "l" {
            return match (shown.net, meters.is_empty()) {
                (false, _) => Ok(()),
                (_, true) => network(8.0, rc.h - 12.0),
                _ => say(&format!("{down}   {up}"), 11.0, 500, rc.w / 2.0, 135.5, 0.5, rc.w - 2.0 * EDGE, quiet).map(|_| ()),
            };
        }
        let line = |y: f32| r::fill_rect(dc, r::rect(x, y, wide, 1.0 / self.scale.max(1.0)), alpha(look.fg, 0.2));
        // (The processor's last minute too, when that is shown. Without any ring they have all of it.)
        let (y0, graphs) = (if meters.is_empty() { 4.0 } else { 152.0 }, usize::from(shown.cpu) + usize::from(shown.net));
        let h = (rc.h - y0 - 12.0) / graphs.max(1) as f32;
        let mut y = y0;
        if shown.cpu {
            line(y)?;
            say(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WProcessor), 13.0, 600, x, y + 18.0, 0.0, wide - 60.0, look.fg)?;
            say(&pct(part(Cell::Cpu)), 13.0, 600, x + wide, y + 18.0, 1.0, 60.0, quiet)?;
            let cpu: Vec<f64> = s.cpu.iter().map(|v| f64::from(*v)).collect();
            self.graph(dc, &cpu, Some(1.0), Rect::new(x + 1.0, y + 32.0, wide - 2.0, h - 42.0), own(Cell::Cpu).unwrap_or_else(|| tinted(GREEN, look)))?;
            y += h;
        }
        if shown.net {
            if !meters.is_empty() {
                line(y)?;
            }
            network(y, h)?;
        }
        Ok(())
    }

    pub(super) fn paint_system(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        if look.glass {
            return self.paint_glass_system(dc, w, rc, look);
        }
        let size = size_of(w);
        let shown = self.sys_shown(w).fitting(size);
        let of = |cells: &[(Cell, bool)]| cells.iter().filter(|c| c.1).map(|c| c.0).collect::<Vec<_>>();
        let (loads, parts, net) = (of(&[(Cell::Cpu, shown.cpu), (Cell::Gpu, shown.gpu)]), of(&[(Cell::Mem, shown.mem), (Cell::Disk, shown.disk)]), of(&[(Cell::Net, shown.net)]));
        let meters = [loads.clone(), parts.clone()].concat();
        let (down, up) = self.sys_rates();
        let (at, tiles) = (win::content(rc), win::tiles(rc));
        let mut right = rc.w - EDGE;
        if size == "m" && shown.net && !meters.is_empty() {
            right -= self.win_text(dc, &format!("{down}  {up}"), Type::Caption, right, HEADER / 2.0, 1.0, 180.0, look.fg2)? + 8.0;
        }
        self.win_header(dc, &icons::PULSE, self.widget_label("wSystem"), right, look)?;
        if size == "s" && shown.count() > 1 {
            let h = at.h / shown.count() as f32;
            // (Four are closer together, each bar closest to its own name.)
            let near = h < 30.0;
            let (higher, bar, low) = if near { (3.0, 19.0, 8.0) } else { (0.0, 25.0, 10.0) };
            for (i, what) in meters.iter().enumerate() {
                let (name, c, f, _) = self.sys_reading(w, *what, look);
                let y = at.y + i as f32 * h;
                self.win_text(dc, &name, Type::Caption, at.x, y + 11.0 - higher, 0.0, at.w - 44.0, look.fg2)?;
                self.win_text(dc, &pct(f), Type::Body, at.right(), y + 10.0 - higher, 1.0, 44.0, look.fg)?;
                self.win_bar(dc, at.x, y + bar, at.w, f.unwrap_or(0.0), c, look)?;
            }
            if shown.net {
                let cy = at.bottom() - low;
                self.win_text(dc, &down, Type::Caption, at.x, cy, 0.0, at.w / 2.0, look.fg2)?;
                self.win_text(dc, &up, Type::Caption, at.right(), cy, 1.0, at.w / 2.0, look.fg2)?;
            }
            return Ok(());
        }
        let at = tiles;
        let row = |cells: &[Cell], y: f32, h: f32| -> r::R<()> {
            let wide = (at.w - 4.0 * (cells.len() as f32 - 1.0)) / cells.len() as f32;
            for (i, what) in cells.iter().enumerate() {
                self.sys_card(dc, w, *what, Rect::new(at.x + i as f32 * (wide + 4.0), y, wide, h), look)?;
            }
            Ok(())
        };
        if size != "l" {
            return row(if meters.is_empty() { &net } else { &meters }, at.y, at.h);
        }
        // The rows of a large one; the first has the room the others leave.
        let rows: Vec<Vec<Cell>> = match (loads.is_empty(), net.is_empty()) {
            (true, true) => parts.iter().map(|p| vec![*p]).collect(),
            _ => [loads, net, parts].into_iter().filter(|r| !r.is_empty()).collect(),
        };
        let alike = rows[0].iter().all(|c| matches!(c, Cell::Mem | Cell::Disk));
        let low = if alike { (at.h - 4.0 * (rows.len() as f32 - 1.0)) / rows.len() as f32 } else { 88.0 };
        let mut y = at.y;
        for (i, cells) in rows.iter().enumerate() {
            let h = if i == 0 { at.h - (rows.len() - 1) as f32 * (low + 4.0) } else { low };
            row(cells, y, h)?;
            y += h + 4.0;
        }
        Ok(())
    }

    /// How fast the network is now, down and up.
    fn sys_rates(&self) -> (String, String) {
        let last = |v: &VecDeque<f64>| rate(v.back().copied().unwrap_or(0.0));
        (format!("\u{2193} {}", last(&self.wid.sys.down)), format!("\u{2191} {}", last(&self.wid.sys.up)))
    }

    /// A card with a reading: its name and how much of it is in use, with the last minute as a line,
    /// or a bar and what that is in numbers.
    fn sys_card(&self, dc: &Dc, w: &Widget, what: Cell, at: Rect, look: &Look) -> r::R<()> {
        self.win_card(dc, at, 0.0, look)?;
        let s = &self.wid.sys;
        let (name, color, f, said) = self.sys_reading(w, what, look);
        let pad = win::TILE;
        let (x, room) = (at.x + pad, at.w - 2.0 * pad);
        let chart = if at.w >= WIDE { Rect::new(at.x + 104.0, at.y + 12.0, at.w - 105.0 - pad, at.h - 24.0) } else { Rect::new(x + 1.0, at.y + 56.0, room - 2.0, at.h - 64.0) };
        if what == Cell::Net {
            let (down, up) = self.sys_rates();
            let (wide, y) = (at.w >= WIDE, at.y + (at.h.min(100.0) - 88.0) / 2.0);
            for (i, (s, t, c)) in [(&name, Type::Caption, look.fg2), (&down, Type::Body, look.fg), (&up, Type::Body, look.fg)].into_iter().enumerate() {
                self.win_text(dc, s, t, x, y + 20.0 + 23.0 * i as f32, 0.0, if wide { 88.0 } else { room }, c)?;
            }
            if wide {
                let hi = s.down.iter().chain(s.up.iter()).copied().fold(64_000.0f64, f64::max);
                self.graph(dc, &s.down.iter().copied().collect::<Vec<_>>(), Some(hi), chart, color)?;
                self.graph(dc, &s.up.iter().copied().collect::<Vec<_>>(), Some(hi), chart, look.fg3)?;
            }
            return Ok(());
        }
        self.win_text(dc, &name, Type::Caption, x, at.y + 16.0, 0.0, room, look.fg2)?;
        self.win_text(dc, &pct(f), Type::Subtitle, x, at.y + 38.0, 0.0, room, look.fg)?;
        let load = match what {
            Cell::Cpu => Some(&s.cpu),
            Cell::Gpu => s.gpu_load(w),
            _ => None,
        };
        if let Some(load) = load {
            return self.graph(dc, &load.iter().map(|v| f64::from(*v)).collect::<Vec<_>>(), Some(1.0), chart, color);
        }
        self.win_bar(dc, x, at.y + 58.0, room, f.unwrap_or(0.0), color, look)?;
        let one = said.iter().find(|s| !s.contains('\n') && self.win_width(s, Type::Caption) <= room);
        // (In two lines where four are beside each other.)
        let lines = one.or(said.last()).into_iter().flat_map(|s| s.lines()).collect::<Vec<_>>();
        // (The first line right under the bar, also beside a card with two.)
        for (i, s) in lines.iter().enumerate() {
            self.win_text(dc, s, Type::Caption, x, at.y + 73.0 + 16.0 * i as f32, 0.0, room, look.fg2)?;
        }
        Ok(())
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
        #[cfg(debug_assertions)]
        if let Some(f) = std::env::var_os("DBX_SYSTEM") {
            return self.wid.sys.made_up(&f);
        }
        if crate::seen::unseen(self.hwnd) {
            return false;
        }
        let shown: Vec<(Shown, String)> = self.shown_widgets().filter(|w| w.kind == "system").map(|w| (self.sys_shown(w).fitting(size_of(w)), drive_of(w))).collect();
        if shown.is_empty() {
            return false;
        }
        for (_, drive) in shown.iter().filter(|(s, _)| s.disk) {
            self.wid.sys.sample_disk(drive);
        }
        self.wid.sys.sample(shown.iter().any(|(s, _)| s.net), shown.iter().any(|(s, _)| s.gpu))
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
