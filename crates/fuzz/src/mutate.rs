//! New inputs out of those there are.

use serde_json::{json, Value};

/// xorshift64*: the same inputs for the same seed.
pub struct Rnd(u64);

impl Rnd {
    pub fn new(seed: u64) -> Rnd {
        Rnd(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize) % n.max(1)
    }
    pub fn one<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.n(v.len())]
    }
}

/// Text that has tripped parsers before.
const TEXT: &[&str] = &[
    "", " ", "\0", "\n", "\r\n", "\t", "\\", "/", "..", ".", ":", "-", "+", "%", "\"", "{", "}", "[", "]", "<", "=", "@", "0", "-1", "00", "1e39", "1e999", "NaN", "inf", "-inf", "255", "256",
    "2147483647", "2147483648", "4294967295", "4294967296", "9223372036854775807", "18446744073709551615", "99999999999999999999999", "0x10", "null", "true", "ß", "İ", "ı", "ſ", "ą", "Ż", "é",
    "e\u{301}", "\u{2019}", "\u{202e}", "\u{feff}", "\u{fffd}", "\u{200d}", "🦋", "👨‍👩‍👧", "日本", "K", "٣", "²",
];

const BYTES: &[u8] = &[0, 1, 9, 10, 13, 32, 34, 45, 46, 47, 58, 91, 92, 93, 123, 125, 127, 128, 0xC3, 0xE2, 0xED, 0xF0, 0xFE, 0xFF];

/// An input made from one of `corpus`, whose first `seeds` are the target's own.
pub fn next(r: &mut Rnd, corpus: &[Vec<u8>], seeds: usize, words: &[String], json: bool, max: usize) -> Vec<u8> {
    // The newest ones (they reached what the others did not) and the target's own (the most like
    // the real thing) more often.
    let i = match r.n(3) {
        0 => r.n(seeds.clamp(1, corpus.len())),
        1 => corpus.len() - 1 - r.n(corpus.len().div_ceil(4)),
        _ => r.n(corpus.len()),
    };
    let mut b = corpus[i].clone();
    if json && r.n(20) != 0 {
        if let Ok(mut v) = serde_json::from_slice::<Value>(&b) {
            let other = r.one(corpus);
            let other = serde_json::from_slice::<Value>(other).unwrap_or(Value::Null);
            for _ in 0..1 + r.n(5) {
                change_json(r, &mut v, &other, words);
            }
            let out = serde_json::to_vec(&v).unwrap_or_default();
            if out.len() <= max {
                return out;
            }
        }
    }
    for _ in 0..1 + r.n(6) {
        change_bytes(r, &mut b, corpus, words);
    }
    b.truncate(max);
    b
}

fn word<'a>(r: &mut Rnd, words: &'a [String]) -> &'a str {
    if words.is_empty() || r.n(3) == 0 {
        r.one(TEXT)
    } else {
        r.one(words)
    }
}

fn change_bytes(r: &mut Rnd, b: &mut Vec<u8>, corpus: &[Vec<u8>], words: &[String]) {
    let at = r.n(b.len() + 1);
    let span = |r: &mut Rnd, len: usize| {
        let a = r.n(len + 1);
        let most = if r.n(3) == 0 { len } else { 16 };
        a..(a + 1 + r.n(most)).min(len)
    };
    match r.n(11) {
        0 if at < b.len() => b[at] ^= 1 << r.n(8),
        1 if at < b.len() => b[at] = *r.one(BYTES),
        2 if at < b.len() => b[at] = r.n(256) as u8,
        3 => b.insert(at, r.n(256) as u8),
        4 => {
            let s = span(r, b.len());
            b.drain(s);
        }
        5 => {
            let s = b[span(r, b.len())].to_vec();
            b.splice(at..at, s);
        }
        6 | 7 => {
            let w = word(r, words).as_bytes().to_vec();
            b.splice(at..at, w);
        }
        8 => {
            let o = r.one(corpus);
            let s = o[span(r, o.len())].to_vec();
            b.splice(at..at, s);
        }
        // A length or a count, as a little-endian number.
        9 if b.len() >= 4 => {
            let at = r.n(b.len() - 3);
            let v = *r.one(&[0u32, 1, 2, 0x7F, 0xFF, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF]);
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        10 => b.truncate(at),
        _ => {}
    }
}

fn count(v: &Value) -> usize {
    1 + match v {
        Value::Array(a) => a.iter().map(count).sum(),
        Value::Object(m) => m.values().map(count).sum(),
        _ => 0,
    }
}

/// The `n`th value in `v`, itself the first.
fn nth<'a>(v: &'a mut Value, n: &mut usize) -> Option<&'a mut Value> {
    if *n == 0 {
        return Some(v);
    }
    *n -= 1;
    match v {
        Value::Array(a) => a.iter_mut().find_map(|x| nth(x, n)),
        Value::Object(m) => m.values_mut().find_map(|x| nth(x, n)),
        _ => None,
    }
}

fn pick(r: &mut Rnd, v: &Value) -> Value {
    let mut v = v.clone();
    let mut n = r.n(count(&v));
    nth(&mut v, &mut n).map(Value::take).unwrap_or_default()
}

fn any(r: &mut Rnd, words: &[String]) -> Value {
    match r.n(10) {
        0 => Value::Null,
        1 => json!(true),
        2 => json!(false),
        3 => json!([]),
        4 => json!({}),
        5 => json!("x".repeat(r.n(3000))),
        6 | 7 => json!(word(r, words)),
        _ => number(r),
    }
}

/// A number at the edge of some type, or past it.
fn number(r: &mut Rnd) -> Value {
    match r.n(16) {
        0 => json!(0),
        1 => json!(-1),
        2 => json!(1),
        3 => json!(i32::MAX),
        4 => json!(i32::MIN),
        5 => json!(u32::MAX),
        6 => json!(u32::MAX as u64 + 1),
        7 => json!(i64::MIN),
        8 => json!(i64::MAX),
        9 => json!(u64::MAX),
        10 => json!(1e39),
        11 => json!(-1e39),
        12 => json!(1e308),
        13 => json!(1e-320),
        14 => json!(0.5),
        _ => json!(r.n(1000)),
    }
}

fn change_json(r: &mut Rnd, v: &mut Value, other: &Value, words: &[String]) {
    let whole = count(v);
    let from = if r.n(3) == 0 { pick(r, other) } else { pick(r, v) };
    let mut n = r.n(whole);
    let Some(at) = nth(v, &mut n) else { return };
    // (A value of another type is refused at once, most often: not too many of them.)
    match r.n(16) {
        0 => return *at = any(r, words),
        1 if count(&from) < 400 => return *at = from,
        _ => {}
    }
    match at {
        Value::Number(x) => {
            let f = x.as_f64().unwrap_or(0.0);
            *at = match r.n(8) {
                0 => json!(-f),
                1 => json!(f * 1e6),
                2 => json!(f / 3.0),
                3 if x.is_i64() => json!(x.as_i64().unwrap_or(0).wrapping_add(1)),
                4 if x.is_i64() => json!(x.as_i64().unwrap_or(0).wrapping_sub(1)),
                _ => number(r),
            };
        }
        Value::String(s) => {
            let mut c: Vec<char> = s.chars().collect();
            let i = r.n(c.len() + 1);
            match r.n(5) {
                0 => c.truncate(i),
                1 => {
                    c.drain(..i);
                }
                2 if i < c.len() => {
                    c.remove(i);
                }
                3 => c.extend(c.clone()),
                _ => {
                    c.splice(i..i, word(r, words).chars());
                }
            }
            *s = c.into_iter().take(4000).collect();
        }
        Value::Array(a) => {
            let i = r.n(a.len().max(1));
            match r.n(5) {
                0 if !a.is_empty() => {
                    a.remove(i);
                }
                1 if !a.is_empty() => {
                    let x = a[i].clone();
                    let most = if count(&x) < 40 { 60 } else { 2 };
                    for _ in 0..1 + r.n(most) {
                        a.push(x.clone());
                    }
                }
                2 => a.reverse(),
                3 if !a.is_empty() => {
                    let j = r.n(a.len());
                    a.swap(i, j);
                }
                _ => a.push(from),
            }
        }
        Value::Object(m) => {
            let keys: Vec<String> = m.keys().cloned().collect();
            let key = if keys.is_empty() { String::new() } else { r.one(&keys).clone() };
            match r.n(4) {
                0 => {
                    m.remove(&key);
                }
                1 => {
                    if let Some(x) = m.remove(&key) {
                        m.insert(word(r, words).to_string(), x);
                    }
                }
                2 => {
                    m.insert(word(r, words).to_string(), from);
                }
                _ => {
                    m.insert(key, any(r, words));
                }
            }
        }
        Value::Bool(b) => *b = !*b,
        Value::Null => *at = any(r, words),
    }
}

/// Smaller JSON that `fails` still: values taken out one after the other, long ones cut.
pub fn shrink_json(best: &mut Vec<u8>, fails: &impl Fn(&[u8]) -> bool) {
    let Ok(mut v) = serde_json::from_slice::<Value>(best) else { return };
    if !fails(&serde_json::to_vec(&v).unwrap_or_default()) {
        return;
    }
    loop {
        let mut smaller = false;
        let mut n = 0;
        while n < count(&v) {
            for way in 0..4 {
                let mut t = v.clone();
                let Some(at) = nth(&mut t, &mut { n }) else { break };
                match (way, &mut *at) {
                    // All of a list but its first half, its second half, one of its values.
                    (0, Value::Array(a)) if a.len() > 1 => a.truncate(a.len() / 2),
                    (1, Value::Array(a)) if a.len() > 1 => {
                        a.drain(..a.len() / 2);
                    }
                    (2, Value::Array(a)) if !a.is_empty() => {
                        a.pop();
                    }
                    (0, Value::String(s)) if s.chars().count() > 1 => *s = s.chars().take(s.chars().count() / 2).collect(),
                    (3, x) if !matches!(x, Value::Null | Value::Number(_) | Value::Bool(_)) && count(x) > 1 => *x = Value::Null,
                    _ => continue,
                }
                if fails(&serde_json::to_vec(&t).unwrap_or_default()) {
                    v = t;
                    smaller = true;
                }
            }
            // A key taken out.
            let keys: Vec<String> = match nth(&mut v.clone(), &mut { n }) {
                Some(Value::Object(m)) => m.keys().cloned().collect(),
                _ => vec![],
            };
            for k in keys {
                let mut t = v.clone();
                if let Some(Value::Object(m)) = nth(&mut t, &mut { n }) {
                    m.remove(&k);
                }
                if fails(&serde_json::to_vec(&t).unwrap_or_default()) {
                    v = t;
                    smaller = true;
                }
            }
            n += 1;
        }
        if !smaller {
            break;
        }
    }
    *best = serde_json::to_vec(&v).unwrap_or_default();
}
