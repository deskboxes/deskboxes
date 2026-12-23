//! Which code an input reached: the counters `-C instrument-coverage` puts in every branch.

#[cfg(fuzz_coverage)]
extern "C" {
    fn __llvm_profile_begin_counters() -> *mut u64;
    fn __llvm_profile_end_counters() -> *mut u64;
}

/// The counters, without those an unaligned start leaves over.
#[cfg(fuzz_coverage)]
fn counters() -> &'static mut [u64] {
    unsafe {
        let (a, b) = (__llvm_profile_begin_counters() as usize, __llvm_profile_end_counters() as usize);
        let a = a.next_multiple_of(8);
        std::slice::from_raw_parts_mut(a as *mut u64, b.saturating_sub(a) / 8)
    }
}

#[cfg(not(fuzz_coverage))]
fn counters() -> &'static mut [u64] {
    &mut []
}

pub struct Coverage {
    on: bool,
    /// For each counter, how often inputs so far ran it: a bit for 1, 2, 3, 4–7, 8–15, ...
    seen: Vec<u8>,
}

impl Coverage {
    pub fn new(on: bool) -> Coverage {
        Coverage { on, seen: vec![0; if on { counters().len() } else { 0 }] }
    }

    pub fn reset(&self) {
        if self.on {
            counters().fill(0);
        }
    }

    /// The input just run reached something none before it did.
    pub fn is_new(&mut self) -> bool {
        if !self.on {
            return false;
        }
        let mut new = false;
        for (seen, n) in self.seen.iter_mut().zip(counters().iter()).filter(|(_, n)| **n != 0) {
            let bit = match *n {
                1 => 1,
                2 => 2,
                3 => 4,
                4..=7 => 8,
                8..=15 => 16,
                16..=31 => 32,
                32..=127 => 64,
                _ => 128,
            };
            new |= *seen & bit == 0;
            *seen |= bit;
        }
        new
    }

    pub fn reached(&self) -> usize {
        self.seen.iter().filter(|s| **s != 0).count()
    }
}
