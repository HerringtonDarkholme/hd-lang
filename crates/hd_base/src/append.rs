//! `AppendVec` and the ranges of a frozen column
//! (`docs/compiler/data-structures.md` §3.9.4).

use std::sync::{Mutex, OnceLock, PoisonError};

const CHUNKS: usize = 22;
const BASE_BITS: u32 = 10;

/// A range of `extra` words or of another column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct Range32 {
    pub start: u32,
    pub len: u32,
}

impl Range32 {
    #[must_use]
    pub const fn new(start: u32, len: u32) -> Self {
        Self { start, len }
    }
    #[must_use]
    pub fn range(self) -> core::ops::Range<usize> {
        self.start as usize..(self.start + self.len) as usize
    }
}

/// Growable column whose items never move (`docs/compiler/data-structures.md` §3.9.4):
/// `T` slots in doubling chunks, each written once, so a read takes no lock.
pub struct AppendVec<T> {
    chunks: [OnceLock<Box<[OnceLock<T>]>>; CHUNKS],
    len: Mutex<u32>,
}

impl<T> Default for AppendVec<T> {
    fn default() -> Self {
        Self {
            chunks: std::array::from_fn(|_| OnceLock::new()),
            len: Mutex::new(0),
        }
    }
}

/// Chunk and offset of item `i`: chunk k covers `[2^(k+10) - 2^10, 2^(k+11) - 2^10)`.
#[inline]
fn locate(i: u32) -> (usize, usize) {
    let biased = u64::from(i) + (1 << BASE_BITS);
    let k = biased.ilog2() - BASE_BITS;
    let start = (1u64 << (k + BASE_BITS)) - (1 << BASE_BITS);
    (
        k as usize,
        usize::try_from(u64::from(i) - start).expect("offset"),
    )
}

impl<T> AppendVec<T> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends one item and returns its index. Appends are serialized;
    /// readers are never blocked.
    pub fn push(&self, value: T) -> u32 {
        let mut len = self.len.lock().unwrap_or_else(PoisonError::into_inner);
        let (k, off) = locate(*len);
        let slots = 1usize << (k + BASE_BITS as usize);
        let chunk = self.chunks[k].get_or_init(|| (0..slots).map(|_| OnceLock::new()).collect());
        let written = chunk[off].set(value).is_ok();
        assert!(written, "AppendVec wrote a slot twice");
        *len += 1;
        *len - 1
    }

    #[must_use]
    #[inline]
    pub fn get(&self, i: u32) -> Option<&T> {
        let (k, off) = locate(i);
        self.chunks.get(k)?.get()?[off].get()
    }

    #[must_use]
    pub fn len(&self) -> u32 {
        *self.len.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        (0..self.len()).filter_map(|i| self.get(i))
    }
}

impl<T> core::ops::Index<u32> for AppendVec<T> {
    type Output = T;
    #[inline]
    fn index(&self, i: u32) -> &T {
        self.get(i).expect("AppendVec index out of range")
    }
}

#[cfg(test)]
mod tests {
    use super::{AppendVec, locate};
    use crate::SliceSort as _;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn chunks_double() {
        assert_eq!(locate(0), (0, 0));
        assert_eq!(locate(1023), (0, 1023));
        assert_eq!(locate(1024), (1, 0));
        assert_eq!(locate(1024 + 2047), (1, 2047));
        assert_eq!(locate(1024 + 2048), (2, 0));
    }

    #[test]
    fn items_never_move() {
        let v = AppendVec::new();
        for i in 0..5000u32 {
            assert_eq!(v.push(i * 2), i);
        }
        let first: *const u32 = &raw const v[0];
        v.push(1);
        assert!(core::ptr::eq(first, &raw const v[0]));
        assert_eq!(v[4999], 9998);
        assert_eq!(v.len(), 5001);
    }

    /// Std-threads stress test (loom is not a dependency): four writers and
    /// four readers race; every published item reads back intact, every
    /// push gets a distinct index, and drop runs once per item.
    #[test]
    fn concurrent_push_and_read() {
        const PER: u64 = 20_000;
        struct Counted(u64, Arc<AtomicUsize>);
        impl Drop for Counted {
            fn drop(&mut self) {
                self.1.fetch_add(1, Ordering::Relaxed);
            }
        }
        let drops = Arc::new(AtomicUsize::new(0));
        let v: AppendVec<Counted> = AppendVec::new();

        std::thread::scope(|s| {
            for w in 0..4u64 {
                let v = &v;
                let drops = &drops;
                s.spawn(move || {
                    for n in 0..PER {
                        let i = v.push(Counted(w * PER + n, Arc::clone(drops)));
                        assert_eq!(v[i].0, w * PER + n);
                    }
                });
            }
            for _ in 0..4 {
                let v = &v;
                s.spawn(move || {
                    let mut seen = 0;
                    while seen < 4 * PER {
                        let len = v.len();
                        for i in 0..len {
                            let x = v.get(i).expect("published").0;
                            assert!(x < 4 * PER);
                        }
                        seen = u64::from(len);
                    }
                });
            }
        });
        let mut all: Vec<u64> = v.iter().map(|c| c.0).collect();
        all.sort_stable();
        assert_eq!(all, (0..4 * PER).collect::<Vec<_>>());
        drop(v);
        assert_eq!(
            drops.load(Ordering::Relaxed),
            usize::try_from(4 * PER).expect("n")
        );
    }
}
