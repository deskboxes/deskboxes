//! How busy the graphics cards are, from Windows' "GPU Engine" counters, which Task Manager's figure
//! can be made from. No administrator rights are needed.
//!
//! A reading costs about 1 ms and the first one in a process about 160 ms, so a thread of its own
//! takes them. It takes one only when asked and ends when nobody has asked for a while.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND};
use windows::Win32::System::Performance::*;

/// How long the thread waits to be asked again. (Another one costs next to nothing.)
const IDLE: Duration = Duration::from_secs(10);
/// How long until the counters are tried again where Windows did not give them.
const RETRY: Duration = Duration::from_secs(60);

/// A graphics card.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Card {
    /// The same after a restart, unlike `luid`: its maker and model, and which of several like it.
    pub id: String,
    pub name: String,
    luid: u64,
}

/// What Windows says of an adapter.
struct Found {
    luid: u64,
    name: String,
    maker: u32,
    model: u32,
    software: bool,
}

/// The real cards among the adapters.
fn cards_of(found: Vec<Found>) -> Vec<Card> {
    let mut cards: Vec<Card> = vec![];
    for f in found.into_iter().filter(|f| !f.software) {
        if cards.iter().any(|c| c.luid == f.luid) {
            continue;
        }
        let model = format!("{:04x}:{:04x}", f.maker, f.model);
        let name = f.name.replace("(TM)", "").replace("(R)", "").split_whitespace().collect::<Vec<_>>().join(" ");
        let twins = cards.iter().filter(|c| c.id.split('#').next() == Some(&model)).count();
        let (id, name) = if twins == 0 { (model, name) } else { (format!("{model}#{}", twins + 1), format!("{name} ({})", twins + 1)) };
        cards.push(Card { id, name, luid: f.luid });
    }
    cards
}

fn found(f: &IDXGIFactory1) -> windows::core::Result<Vec<Found>> {
    let mut v = vec![];
    unsafe {
        loop {
            let a = match f.EnumAdapters1(v.len() as u32) {
                Ok(a) => a,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e),
            };
            let d = a.GetDesc1()?;
            let end = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
            v.push(Found {
                luid: (d.AdapterLuid.HighPart as u32 as u64) << 32 | d.AdapterLuid.LowPart as u64,
                name: String::from_utf16_lossy(&d.Description[..end]),
                maker: d.VendorId,
                model: d.DeviceId,
                software: d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            });
        }
    }
    Ok(v)
}

/// The card and the engine of it in a counter's name
/// ("pid_1234_luid_0x00000000_0x00010B5C_phys_0_eng_7_engtype_3D").
fn engine(name: &str) -> Option<(u64, &str)> {
    let (_, rest) = name.split_once("luid_0x")?;
    let (high, rest) = rest.split_once("_0x")?;
    let (low, rest) = rest.split_once('_')?;
    let (engine, _) = rest.split_once("_engtype")?;
    let part = |s| u32::from_str_radix(s, 16).ok();
    Some(((part(high)? as u64) << 32 | part(low)? as u64, engine))
}

/// How busy each card is (0 to 1): as busy as its busiest engine, as Task Manager says. Each
/// counter is what one program uses of one engine, in percent.
fn busy<'a>(counters: impl Iterator<Item = (&'a str, f64)>) -> HashMap<u64, f32> {
    let mut engines: HashMap<(u64, &str), f64> = HashMap::new();
    for (name, percent) in counters {
        if let Some(at) = engine(name) {
            *engines.entry(at).or_default() += if percent > 0.0 { percent } else { 0.0 };
        }
    }
    let mut cards = HashMap::new();
    for ((luid, _), percent) in engines {
        let most: &mut f32 = cards.entry(luid).or_default();
        *most = most.max((percent / 100.0).min(1.0) as f32);
    }
    cards
}

/// How busy the card `id` is; "" and one that is gone: the busiest of all.
pub fn of(cards: &[Card], busy: &HashMap<u64, f32>, id: &str) -> f32 {
    let one = |c: &Card| busy.get(&c.luid).copied().unwrap_or(0.0);
    match cards.iter().find(|c| c.id == id) {
        Some(c) => one(c),
        None => cards.iter().map(one).fold(0.0, f32::max),
    }
}

/// The counters of all programs on all engines.
struct Counters {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    room: Vec<u64>,
}

impl Counters {
    fn open() -> Result<Self, u32> {
        unsafe {
            let mut c = Self { query: Default::default(), counter: Default::default(), room: vec![] };
            let e = PdhOpenQueryW(None, 0, &mut c.query);
            if e != 0 {
                return Err(e);
            }
            // (By its English name, whatever the language of Windows.)
            match PdhAddEnglishCounterW(c.query, windows::core::w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut c.counter) {
                0 => Ok(c),
                e => Err(e),
            }
        }
    }

    /// Rates since the last collection. A failed/warming-up counter is not measured idle.
    fn read(&mut self) -> Result<HashMap<u64, f32>, u32> {
        unsafe {
            let status = PdhCollectQueryData(self.query);
            if status != 0 { return Err(status); }
            let (mut size, mut n) = (0u32, 0u32);
            match PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut n, None) {
                PDH_MORE_DATA => {}
                0 if n == 0 => return Ok(HashMap::new()),
                e => return Err(e),
            }
            self.room.resize((size as usize).div_ceil(8), 0);
            let items = self.room.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            let status = PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut n, Some(items));
            if status != 0 { return Err(status); }
            // (One that was not there the last time has no value yet.)
            let known = |i: &&PDH_FMT_COUNTERVALUE_ITEM_W| matches!(i.FmtValue.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA);
            let values: Vec<(String, f64)> = std::slice::from_raw_parts(items, n as usize).iter().filter(known).filter_map(|i| Some((i.szName.to_string().ok()?, i.FmtValue.Anonymous.doubleValue))).collect();
            measured(n, &values)
        }
    }
}

// An empty *successful* array means no active engines. A nonempty array with no
// usable engine values (e.g. the first rate collection) does not establish zero.
fn measured(total: u32, values: &[(String, f64)]) -> Result<HashMap<u64, f32>, u32> {
    let rates = busy(values.iter().map(|(n, v)| (n.as_str(), *v)));
    if total > 0 && rates.is_empty() { Err(PDH_NO_DATA) } else { Ok(rates) }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

pub(super) enum Reading {
    Measured { at: Instant, busy: HashMap<u64, f32> },
    Unavailable,
}

#[derive(Default)]
struct Got {
    busy: Option<Reading>,
    failed: Option<Instant>,
}

impl Got {
    fn record(&mut self, at: Instant, busy: Option<HashMap<u64, f32>>) {
        self.busy = Some(match busy {
            Some(busy) => Reading::Measured { at, busy },
            None => Reading::Unavailable,
        });
    }

    /// Keep a warming or temporarily empty query. Reopen a permanently invalid handle
    /// after the same backoff as a failed open, and only if a visible meter still asks.
    fn finish_read(&mut self, now: Instant, result: Result<HashMap<u64, f32>, u32>) -> bool {
        let broken = matches!(&result, Err(e) if *e == PDH_INVALID_HANDLE);
        self.record(now, result.ok());
        if broken { self.failed = Some(now); }
        !broken
    }
}

fn worker(asked: Receiver<()>, got: &Mutex<Got>) {
    let mut counters = match Counters::open() {
        Ok(c) => c,
        Err(e) => {
            log::warn!("graphics card usage: no counters ({e:#x})");
            let now = Instant::now();
            let mut state = got.lock().unwrap();
            state.record(now, None);
            state.failed = Some(now);
            return;
        }
    };
    while asked.recv_timeout(IDLE).is_ok() {
        while asked.try_recv().is_ok() {}
        let busy = counters.read();
        if !got.lock().unwrap().finish_read(Instant::now(), busy) { return; }
    }
}

enum CardList {
    /// A successful enumeration, even when there were no real cards. No factory for test data.
    Known(Option<IDXGIFactory1>, Vec<Card>),
    FailedUntil(Instant),
}

#[derive(Default)]
pub struct Reader {
    cards: RefCell<Option<CardList>>,
    worker: Option<Sender<()>>,
    got: Arc<Mutex<Got>>,
}

impl Reader {
    /// The PC's graphics cards.
    pub fn cards(&self) -> Vec<Card> {
        self.cards_with(Instant::now(), || {
            let f = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok()?;
            let cards = cards_of(found(&f).ok()?);
            Some((Some(f), cards))
        })
    }

    fn cards_with(&self, now: Instant, discover: impl FnOnce() -> Option<(Option<IDXGIFactory1>, Vec<Card>)>) -> Vec<Card> {
        let mut known = self.cards.borrow_mut();
        match known.as_ref() {
            Some(CardList::Known(factory, cards)) if factory.as_ref().is_none_or(|f| unsafe { f.IsCurrent().as_bool() }) => return cards.clone(),
            Some(CardList::FailedUntil(t)) if now < *t => return vec![],
            _ => {}
        }
        match discover() {
            Some((factory, cards)) => {
                *known = Some(CardList::Known(factory, cards.clone()));
                cards
            }
            None => {
                *known = Some(CardList::FailedUntil(now + RETRY));
                vec![]
            }
        }
    }

    /// How busy the cards are, as read since this was called last. Asks for the next reading.
    pub(super) fn next(&mut self) -> Option<Reading> {
        let (busy, failed) = {
            let mut got = self.got.lock().unwrap();
            (got.busy.take(), got.failed)
        };
        if self.worker.as_ref().is_some_and(|w| w.send(()).is_ok()) {
            return busy;
        }
        if failed.is_none_or(|t| t.elapsed() > RETRY) {
            let (ask, asked) = mpsc::channel();
            let _ = ask.send(());
            self.got = Default::default();
            let got = self.got.clone();
            std::thread::spawn(move || worker(asked, &got));
            self.worker = Some(ask);
        }
        busy
    }

    /// Cards of nobody's PC, by name.
    #[cfg(any(debug_assertions, test))]
    pub fn made_up(&mut self, names: &[&str]) {
        let found = names.iter().zip(1..).map(|(n, i)| Found { luid: i, name: n.to_string(), maker: 0, model: i as u32, software: false }).collect();
        *self.cards.borrow_mut() = Some(CardList::Known(None, cards_of(found)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(luid: u64, name: &str, model: u32) -> Found {
        Found { luid, name: name.into(), maker: 0x1002, model, software: name.starts_with("Microsoft") }
    }

    fn two() -> Vec<Card> {
        cards_of(vec![found(0x10b5c, "AMD Radeon RX 7900 XTX", 0x744c), found(0x1361a, "AMD Radeon(TM) Graphics", 0x13c0), found(0x135d8, "Microsoft Basic Render Driver", 0x8c)])
    }

    #[test]
    fn windows_own_drawing_is_no_card() {
        assert_eq!(two().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["AMD Radeon RX 7900 XTX", "AMD Radeon Graphics"]);
        assert!(cards_of(vec![found(1, "Microsoft Basic Render Driver", 0x8c)]).is_empty());
    }

    #[test]
    fn a_card_keeps_its_id_after_a_restart_and_twins_differ() {
        let after = cards_of(vec![found(0x999, "AMD Radeon RX 7900 XTX", 0x744c)]);
        assert_eq!(after[0].id, two()[0].id);
        let twins = cards_of(vec![found(1, "RTX", 7), found(2, "RTX", 7)]);
        assert_ne!(twins[0].id, twins[1].id);
        assert_ne!(twins[0].name, twins[1].name);
    }

    #[test]
    fn a_card_listed_twice_counts_once() {
        assert_eq!(cards_of(vec![found(1, "RTX", 7), found(1, "RTX", 7)]).len(), 1);
    }

    #[test]
    fn a_counters_name_says_card_and_engine() {
        assert_eq!(engine("pid_1234_luid_0x00000001_0x00010B5C_phys_0_eng_7_engtype_Video Codec Engine"), Some((0x1_0001_0b5c, "phys_0_eng_7")));
        for bad in ["", "_Total", "pid_1_luid_0x_0x_phys_0_eng_0_engtype_3D", "pid_1_luid_0x0_0xZZ_phys_0_eng_0_engtype_3D", "pid_1_luid_0x0"] {
            assert_eq!(engine(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_card_is_as_busy_as_its_busiest_engine_with_all_programs() {
        let b = busy(
            [
                ("pid_1_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 20.0),
                ("pid_2_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 15.0),
                ("pid_1_luid_0x0_0xA_phys_0_eng_1_engtype_Copy", 30.0),
                ("pid_1_luid_0x0_0xB_phys_0_eng_0_engtype_3D", 5.0),
            ]
            .into_iter(),
        );
        assert_eq!((b[&0xa], b[&0xb]), (0.35, 0.05));
    }

    #[test]
    fn it_is_never_over_all_of_it_nor_under_nothing() {
        let b = busy([("pid_1_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 80.0), ("pid_2_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 70.0), ("pid_2_luid_0x0_0xB_phys_0_eng_0_engtype_3D", f64::NAN), ("pid_3_luid_0x0_0xB_phys_0_eng_0_engtype_3D", -3.0)].into_iter());
        assert_eq!((b[&0xa], b[&0xb]), (1.0, 0.0));
    }

    #[test]
    fn the_chosen_card_else_the_busiest() {
        let (cards, b) = (two(), HashMap::from([(0x10b5c, 0.2), (0x1361a, 0.6), (0x135d8, 0.9)]));
        assert_eq!(of(&cards, &b, &cards[0].id), 0.2);
        assert_eq!(of(&cards, &b, ""), 0.6);
        assert_eq!(of(&cards, &b, "10de:1"), 0.6, "taken out of the PC");
        // (Nothing runs on it: no counter is about it.)
        assert_eq!(of(&cards, &HashMap::new(), &cards[0].id), 0.0);
    }

    #[test]
    fn reliability_adapter_discovery_retries_failed_probe_but_caches_clean_empty_list() {
        let r = Reader::default();
        let start = Instant::now();
        assert!(r.cards_with(start, || None).is_empty());
        assert!(r.cards_with(start + Duration::from_secs(1), || panic!("don't retry on every paint")).is_empty());
        assert_eq!(r.cards_with(start + RETRY, || Some((None, two()))), two(), "a temporary failure is not a permanent empty factory");
        assert_eq!(r.cards_with(start + RETRY * 2, || panic!("keep successful snapshot")), two());

        let empty = Reader::default();
        assert!(empty.cards_with(start, || Some((None, vec![]))).is_empty());
        assert!(empty.cards_with(start + RETRY * 2, || panic!("a known, current list may be empty")).is_empty());
    }

    #[test]
    fn reliability_failed_read_is_not_a_held_percent_or_an_idle_zero() {
        use super::super::{pct, Sys};
        let now = Instant::now();
        let mut sys = Sys::default();
        sys.gpu.made_up(&["test card"]);
        let widget = deskboxes_core::Widget::default();
        let shown = |s: &Sys| pct(s.gpu_load(&widget).and_then(|v| v.back().copied()));
        let mut results = Got::default();
        results.record(now, Some(HashMap::from([(1, 0.64)])));
        sys.accept_gpu(now, results.busy.take());
        assert_eq!(shown(&sys), "64%");
        let next = now + Duration::from_secs(1);
        results.record(next, None);
        sys.accept_gpu(next, results.busy.take());
        assert_eq!(shown(&sys), "\u{2013}", "a completed failed read isn't 64% and it isn't 0%");
        results.record(next, Some(HashMap::from([(1, 0.0)])));
        sys.accept_gpu(next, results.busy.take());
        assert_eq!(shown(&sys), "0%", "an actual idle reading");
    }

    #[test]
    fn reliability_late_or_stalled_worker_does_not_make_an_old_reading_current() {
        use super::super::Sys;
        let now = Instant::now();
        let mut sys = Sys::default();
        sys.gpu.made_up(&["test card"]);
        let sample = || Reading::Measured { at: now, busy: HashMap::from([(1, 0.73)]) };
        let widget = deskboxes_core::Widget::default();
        let shown = |s: &Sys| s.gpu_load(&widget).and_then(|v| v.back().copied());
        sys.accept_gpu(now, Some(sample()));
        sys.accept_gpu(now + Duration::from_secs(1), None); // next tick, worker still working
        assert_eq!(shown(&sys), Some(0.73));
        let later = now + Duration::from_secs(20);
        sys.accept_gpu(later, None);
        assert_eq!(shown(&sys), None, "20-second-old reading expired");
        sys.accept_gpu(later, Some(sample()));
        assert_eq!(shown(&sys), None, "old queued response after returning to widget");
    }

    #[test]
    fn reliability_warming_idle_and_invalid_counter_are_distinct() {
        let at = Instant::now();
        let mut g = Got::default();
        assert_eq!(measured(2, &[]), Err(PDH_NO_DATA)); // two instances, neither valid
        assert!(g.finish_read(at, Err(PDH_NO_DATA)));
        assert!(matches!(g.busy, Some(Reading::Unavailable)));
        assert!(g.failed.is_none());
        assert_eq!(measured(0, &[]), Ok(HashMap::new()));
        let idle = measured(1, &[("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D".into(), 0.0)]);
        assert_eq!(idle, Ok(HashMap::from([(1, 0.0)])));
        assert!(g.finish_read(at, idle));
        assert!(matches!(g.busy, Some(Reading::Measured { .. })));
        assert!(!g.finish_read(at, Err(PDH_INVALID_HANDLE)));
        assert_eq!(g.failed, Some(at));
        assert!(matches!(g.busy, Some(Reading::Unavailable)));
    }

    /// This PC's own cards, without administrator rights.
    #[test]
    fn this_pcs_cards_are_read() {
        let mut r = Reader::default();
        let (cards, end) = (r.cards(), Instant::now() + Duration::from_secs(20));
        if cards.is_empty() {
            return;
        }
        let busy = loop {
            if let Some(Reading::Measured { busy: b, .. }) = r.next() {
                break b;
            }
            assert!(Instant::now() < end, "no reading");
            std::thread::sleep(Duration::from_millis(100));
        };
        for id in cards.iter().map(|c| c.id.as_str()).chain([""]) {
            assert!((0.0..=1.0).contains(&of(&cards, &busy, id)));
        }
    }

    /// `cargo test -p deskboxes what_a_reading_costs -- --ignored --nocapture`
    #[test]
    #[ignore = "measures"]
    fn what_a_reading_costs() {
        let t = Instant::now();
        let mut c = Counters::open().unwrap();
        println!("opened in {:.1?}", t.elapsed());
        let _ = c.read();
        let mut took: Vec<Duration> = (0..20)
            .map(|_| {
                std::thread::sleep(Duration::from_millis(200));
                let t = Instant::now();
                assert!(c.read().is_ok());
                t.elapsed()
            })
            .collect();
        took.sort();
        println!("a reading: {:.2?}, at the most {:.2?}, {} KB of counters", took[10], took[19], c.room.len() / 128);
        drop(c);
        let t = Instant::now();
        drop(Counters::open().unwrap());
        println!("opened again in {:.1?}", t.elapsed());
        let mut r = Reader::default();
        r.next();
        std::thread::sleep(IDLE + Duration::from_secs(1));
        assert!(r.worker.as_ref().unwrap().send(()).is_err(), "the thread goes on with nobody asking");
        let t = Instant::now();
        let n = r.cards().len();
        println!("{n} cards found in {:.1?}", t.elapsed());
        let t = Instant::now();
        for _ in 0..1000 {
            r.cards();
        }
        println!("asked again whether they are the same: {:.2?}", t.elapsed() / 1000);
    }
}
