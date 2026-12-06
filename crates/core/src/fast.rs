//! Maps looked into many times in each frame (the icons by their keys, their labels, their
//! pictures). The standard hasher is made to withstand keys chosen to collide; these keys are
//! Windows' own file ids, and hashing them was a twentieth of a frame with a thousand icons.

use std::hash::{BuildHasherDefault, Hasher};

pub type FastMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Fast>>;
pub type FastSet<K> = std::collections::HashSet<K, BuildHasherDefault<Fast>>;

#[derive(Clone, Copy)]
pub struct Fast(u64);

impl Default for Fast {
    fn default() -> Self {
        Self(0x9e37_79b9_7f4a_7c15)
    }
}

impl Fast {
    fn add(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for Fast {
    fn write(&mut self, b: &[u8]) {
        let mut c = b.chunks_exact(8);
        for w in &mut c {
            self.add(u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]));
        }
        let r = c.remainder();
        if !r.is_empty() {
            let mut w = [0u8; 8];
            w[..r.len()].copy_from_slice(r);
            self.add(u64::from_le_bytes(w));
        }
        self.add(b.len() as u64);
    }

    fn write_u8(&mut self, x: u8) {
        self.add(x as u64);
    }

    fn write_u32(&mut self, x: u32) {
        self.add(x as u64);
    }

    fn write_i32(&mut self, x: i32) {
        self.add(x as u32 as u64);
    }

    fn write_u64(&mut self, x: u64) {
        self.add(x);
    }

    fn write_usize(&mut self, x: usize) {
        self.add(x as u64);
    }

    /// (The tables use the top bits and the bottom ones: both have to depend on all of it.)
    fn finish(&self) -> u64 {
        let x = (self.0 ^ (self.0 >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x ^ (x >> 29)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemKey;
    use std::hash::Hash;

    fn of(k: &ItemKey) -> u64 {
        let mut h = Fast::default();
        k.hash(&mut h);
        h.finish()
    }

    /// Keys as Windows gives them (file ids next to each other) go into different places, by the
    /// bottom bits as by the top ones.
    #[test]
    fn keys_spread() {
        let keys: Vec<ItemKey> = (0..4096u128).map(|i| ItemKey::file(0xabcd_1234, 0x0001_0000_0000_2000 + i)).collect();
        for shift in [0, 52] {
            let mut seen = vec![0u32; 4096];
            for k in &keys {
                seen[((of(k) >> shift) & 4095) as usize] += 1;
            }
            let most = *seen.iter().max().unwrap();
            let used = seen.iter().filter(|n| **n > 0).count();
            // (Thrown at random, about 63 of 100 places are used, and the fullest has 6 or 7.)
            assert!(used > 2300 && most < 14, "shift {shift}: {used} used, {most} in one");
        }
    }

    #[test]
    fn other_texts_hash_otherwise() {
        assert_ne!(of(&ItemKey::path("a")), of(&ItemKey::path("b")));
        assert_ne!(of(&ItemKey("".into())), of(&ItemKey("\0".into())));
        assert_eq!(of(&ItemKey::path("C:\\Same")), of(&ItemKey::path("c:\\same")));
        let h = |b: &[u8]| {
            let mut f = Fast::default();
            f.write(b);
            f.finish()
        };
        assert_ne!(h(b"abc"), h(b"abc\0\0\0\0\x03"));
        assert_ne!(h(b""), h(&[0; 8]));
        let (mut a, mut b) = (Fast::default(), Fast::default());
        a.write_u64(0);
        b.write_u64(0);
        b.write_u64(0);
        assert_ne!(a.finish(), b.finish());
    }
}
