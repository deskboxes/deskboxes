//! A small fuzzer for what Deskboxes reads from outside: files, web answers, text typed or pasted.
//! Nothing to install: each crate's fuzz targets are tests of its own, so private functions can be
//! reached.
//!
//! `cargo test` runs every target briefly, always with the same inputs. `tools\fuzz.ps1` runs them
//! for as long as asked, built with `-C instrument-coverage`: an input that reaches new code is
//! kept and changed further. A run looks for panics, broken promises (`assert!` in the target),
//! more memory than an input can be worth, and inputs that take too long.
//!
//! What it finds is made as small as it can and written to `target\fuzz\<target>\`.

mod alloc;
mod coverage;
mod mutate;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

pub use mutate::Rnd;

/// Runs of a target in a plain `cargo test`.
const QUICK_RUNS: usize = 300;
/// An input that takes longer is a finding; one that takes `HUNG` ends the process.
const SLOW: Duration = Duration::from_secs(1);
const HUNG: Duration = Duration::from_secs(20);
/// Memory in use at once by one input, past what its length explains.
const MEMORY: usize = 64 << 20;

/// A fuzz target: what it starts from, and what it knows about its inputs.
pub struct Fuzz {
    name: &'static str,
    seeds: Vec<Vec<u8>>,
    words: Vec<String>,
    json: bool,
    max_len: usize,
}

#[derive(Clone)]
struct Failure {
    /// Which failure it is (where it panicked): one finding for each.
    key: String,
    text: String,
}

thread_local! {
    static FUZZING: Cell<bool> = const { Cell::new(false) };
    static PANIC: RefCell<Option<Failure>> = const { RefCell::new(None) };
}

impl Fuzz {
    /// Inputs of any bytes.
    pub fn bytes(name: &'static str) -> Fuzz {
        Fuzz { name, seeds: vec![], words: vec![], json: false, max_len: 4096 }
    }

    /// Inputs that are JSON most of the time: values, keys and whole branches are changed, moved
    /// and dropped, so that they get past the JSON parser.
    pub fn json(name: &'static str) -> Fuzz {
        Fuzz { json: true, max_len: 64 << 10, ..Fuzz::bytes(name) }
    }

    /// An input to start from.
    pub fn seed(mut self, s: impl AsRef<[u8]>) -> Fuzz {
        self.seeds.push(s.as_ref().to_vec());
        self
    }

    /// Text the target gives a meaning to.
    pub fn words(mut self, w: &[&str]) -> Fuzz {
        self.words.extend(w.iter().map(|s| s.to_string()));
        self
    }

    pub fn max_len(mut self, n: usize) -> Fuzz {
        self.max_len = n;
        self
    }

    /// Give `f` inputs until the time is up. Panics when it found something.
    pub fn run(self, f: impl Fn(&[u8])) {
        quiet_panics();
        if let Some(file) = std::env::var_os("FUZZ_INPUT") {
            return f(&std::fs::read(file).expect("FUZZ_INPUT"));
        }
        let time = std::env::var("FUZZ_SECS").ok().and_then(|s| s.parse::<f64>().ok()).map(Duration::from_secs_f64);
        let dir = PathBuf::from(std::env::var_os("FUZZ_DIR").unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/fuzz").into())).join(self.name);
        let mut rnd = Rnd::new(std::env::var("FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1));
        let now = Arc::new(Mutex::new((Vec::new(), Instant::now(), false)));
        watch(now.clone(), dir.clone());

        let mut cover = coverage::Coverage::new(time.is_some());
        let mut corpus = self.seeds.clone();
        if time.is_some() {
            for e in std::fs::read_dir(dir.join("corpus")).into_iter().flatten().flatten() {
                corpus.extend(std::fs::read(e.path()));
            }
        }
        if corpus.is_empty() {
            corpus.push(vec![]);
        }
        let mut found: BTreeMap<String, (Failure, Vec<u8>)> = BTreeMap::new();
        let try_one = |input: &[u8]| -> Option<Failure> {
            {
                let mut n = now.lock().unwrap();
                n.0.clear();
                n.0.extend_from_slice(input);
                n.1 = Instant::now();
                n.2 = true;
            }
            let r = one(&f, input);
            now.lock().unwrap().2 = false;
            r
        };

        let start = Instant::now();
        let (mut runs, mut kept) = (0usize, 0usize);
        let known = corpus.len();
        loop {
            let input = if runs < known {
                corpus[runs].clone()
            } else {
                if time.map_or(runs >= known + QUICK_RUNS, |t| start.elapsed() >= t) {
                    break;
                }
                mutate::next(&mut rnd, &corpus, self.seeds.len(), &self.words, self.json, self.max_len)
            };
            cover.reset();
            let failed = try_one(&input);
            let new = cover.is_new();
            runs += 1;
            if let Some(why) = failed {
                if !found.contains_key(&why.key) {
                    let small = shrink(&input, &why.key, self.json, &try_one);
                    let why = try_one(&small).unwrap_or(why);
                    found.insert(why.key.clone(), (why, small));
                }
            } else if new && runs > known {
                kept += 1;
                let _ = std::fs::create_dir_all(dir.join("corpus"));
                let _ = std::fs::write(dir.join("corpus").join(format!("{:016x}", hash(&input))), &input);
                corpus.push(input);
            }
        }
        if time.is_some() {
            println!("{}: {runs} runs in {:.0} s, {kept} inputs kept, {} places reached, {} found", self.name, start.elapsed().as_secs_f64(), cover.reached(), found.len());
        }
        if found.is_empty() {
            return;
        }
        let mut text = String::new();
        for (why, input) in found.values() {
            let _ = std::fs::create_dir_all(&dir);
            let file = dir.join(format!("found-{:016x}", hash(why.key.as_bytes())));
            let _ = std::fs::write(&file, input);
            text += &format!("\n- {}\n  input ({} bytes, {}): {}\n", why.text, input.len(), file.display(), String::from_utf8_lossy(&input[..input.len().min(600)]).escape_debug());
        }
        panic!("fuzzing {} found {}:{text}", self.name, found.len());
    }
}

/// One run: what went wrong, if anything did.
fn one(f: &impl Fn(&[u8]), input: &[u8]) -> Option<Failure> {
    alloc::start();
    FUZZING.set(true);
    let t = Instant::now();
    let r = catch_unwind(AssertUnwindSafe(|| f(input)));
    let took = t.elapsed();
    FUZZING.set(false);
    let most = alloc::most();
    let panicked = PANIC.take();
    if r.is_err() {
        return Some(panicked.unwrap_or(Failure { key: "panic".into(), text: "panic".into() }));
    }
    if most > MEMORY + input.len() * 64 {
        return Some(Failure { key: "memory".into(), text: format!("{} MB in use at once", most >> 20) });
    }
    (took > SLOW).then(|| Failure { key: "slow".into(), text: format!("took {} ms", took.as_millis()) })
}

/// The input made as small as it can be while it still fails in the same way.
fn shrink(input: &[u8], key: &str, json: bool, try_one: &impl Fn(&[u8]) -> Option<Failure>) -> Vec<u8> {
    let until = Instant::now() + Duration::from_secs(20);
    let fails = |b: &[u8]| Instant::now() < until && try_one(b).is_some_and(|w| w.key == key);
    let mut best = input.to_vec();
    if json {
        mutate::shrink_json(&mut best, &fails);
    }
    let mut size = best.len().div_ceil(2);
    while size > 0 && Instant::now() < until {
        let mut at = 0;
        while at < best.len() {
            let mut b = best.clone();
            b.drain(at..(at + size).min(best.len()));
            if fails(&b) {
                best = b;
            } else {
                at += size;
            }
        }
        size /= 2;
    }
    best
}

/// A target that never comes back: its input is written, and the process ends.
fn watch(now: Arc<Mutex<(Vec<u8>, Instant, bool)>>, dir: PathBuf) {
    let now = Arc::downgrade(&now);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        let Some(now) = now.upgrade() else { return };
        let n = now.lock().unwrap();
        if n.2 && n.1.elapsed() > HUNG {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("found-hung"), &n.0);
            eprintln!("hung for {} s: {}", HUNG.as_secs(), dir.join("found-hung").display());
            std::process::abort();
        }
    });
}

/// Panics inside a target are kept, not printed.
fn quiet_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !FUZZING.get() {
                return before(info);
            }
            let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            let why = info.payload_as_str().unwrap_or("panic");
            PANIC.set(Some(Failure { key: at.clone(), text: format!("{at}: {}", why.chars().take(400).collect::<String>()) }));
        }));
    });
}

fn hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_shrinks() {
        let r = catch_unwind(|| {
            Fuzz::bytes("self-test").seed("hello [world]").run(|b| {
                let s = String::from_utf8_lossy(b);
                if let (Some(a), Some(z)) = (s.find('['), s.find(']')) {
                    let _ = &s[a..z];
                }
            })
        });
        let text = *r.unwrap_err().downcast::<String>().unwrap();
        assert!(text.contains("(2 bytes") && text.contains("]["), "{text}");
    }

    #[test]
    fn finds_too_much_memory() {
        let r = catch_unwind(|| Fuzz::bytes("self-test-memory").seed("x").run(|b| drop(std::hint::black_box(vec![1u8; b.len().min(1) * (100 << 20)]))));
        assert!(r.is_err());
    }

    #[test]
    fn json_stays_json() {
        let seeds = [br#"{"a":[1,2,{"b":"c"}],"d":null}"#.to_vec()];
        let mut r = Rnd::new(7);
        let ok = (0..500).filter(|_| serde_json::from_slice::<serde_json::Value>(&mutate::next(&mut r, &seeds, 1, &[], true, 4096)).is_ok()).count();
        assert!(ok > 400, "{ok}");
    }
}
