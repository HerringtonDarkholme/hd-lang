//! Stable hashing (`docs/compiler/data-structures.md` §3.2): xxh3-128, streaming, default
//! seed. Integers hash little-endian at their declared width; lists and
//! strings hash their length first. No `usize` is hashed, and no method takes a
//! run's ID, so none enters a key by accident.

use crate::Hash128;

/// 128-bit streaming hasher: xxh3-128.
#[derive(Clone, Default)]
pub struct StableHasher(xxhash_rust::xxh3::Xxh3);

impl core::fmt::Debug for StableHasher {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("StableHasher")
    }
}

impl StableHasher {
    #[must_use]
    pub fn new(tag: &str) -> Self {
        let mut h = Self::default();
        h.str(tag);
        h
    }
    pub fn bytes(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
    pub fn u8(&mut self, v: u8) {
        self.bytes(&[v]);
    }
    pub fn u16(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    /// A length prefix: the low 32 bits of `n`, the same bytes [`Self::u32`]
    /// writes for any length below 2^32. A prefix only separates the parts
    /// hashed after it, so a longer length still hashes (with its high
    /// bits dropped) instead of stopping the run.
    pub fn len(&mut self, n: usize) {
        let [a, b, c, d, ..] = n.to_le_bytes();
        self.bytes(&[a, b, c, d]);
    }
    pub fn hash(&mut self, v: Hash128) {
        self.bytes(&v.0.to_le_bytes());
    }
    /// Length (u32) then bytes.
    pub fn str(&mut self, s: &str) {
        self.u32(u32::try_from(s.len()).expect("string over 4 GiB"));
        self.bytes(s.as_bytes());
    }
    #[must_use]
    pub fn finish(&self) -> Hash128 {
        Hash128(self.0.digest128())
    }
}

#[cfg(test)]
mod tests {
    use super::StableHasher;

    #[test]
    fn a_length_prefix_hashes_as_its_u32() {
        let (mut a, mut b) = (StableHasher::new("t"), StableHasher::new("t"));
        a.len(70_000);
        b.u32(70_000);
        assert_eq!(a.finish(), b.finish());
    }

    #[test]
    fn length_prefix_separates_fields() {
        let mut a = StableHasher::new("t");
        a.str("ab");
        a.str("c");
        let mut b = StableHasher::new("t");
        b.str("a");
        b.str("bc");
        assert_ne!(a.finish(), b.finish());
    }

    #[test]
    fn streaming_equals_one_shot_xxh3() {
        let mut h = StableHasher::default();
        h.bytes(b"hello ");
        h.bytes(b"world");
        assert_eq!(h.finish(), crate::hash128(b"hello world"));
    }
}
