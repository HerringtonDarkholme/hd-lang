//! A table split into shards, each behind its own lock, as rustc's
//! `rustc_data_structures::sharded::Sharded` splits its query caches and
//! interners: a key's hash picks one shard, so a lookup locks that shard
//! alone and threads that ask about different keys rarely wait on each
//! other. The shard count is a power of two sized from the threads that
//! share the table, and one for a single thread, which then pays one
//! uncontended lock as an unsharded table does. Each shard has cache
//! lines of its own, so a lock taken on one does not move its
//! neighbours' lines between cores.
//!
//! Where rustc's shard is a mutex, this one is a reader-writer lock: a
//! link's instances all ask for the same few types (`i32`, `String`),
//! so one shard holds the keys every thread reads, and readers of a
//! mutex shard waited on each other there. Readers share a reader-writer
//! shard; only an insert takes it alone.
//!
//! Which shard holds a key never reaches output: a caller reads a key's
//! value, never a shard's order. A key's hash may be a run's interned id
//! or an address, which vary with the threads' interleaving; so may a
//! shard's growth, and with it the allocation count, but only past one
//! thread: one thread's table has one shard, so a serial run's counts
//! are exact.
//!
//! [`Memo`] puts shards in front of a memo that one lock guards and whose
//! entries share work, as a Merkle digest memo shares its parts'
//! digests: a key asked before is found in its shard, and only a new key
//! takes the whole memo's lock, so the whole memo does the work it does
//! alone. A serial run uses the underlying memo directly, since there
//! is no contention to justify a second index.

use std::hash::Hash;
use std::sync::{Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::HashMap;

/// The most shards a table has: past the threads that share it, more
/// shards only cost memory (rustc keeps 32).
const MAX_SHARDS: usize = 64;

/// One shard, on cache lines of its own.
#[repr(align(128))]
#[derive(Default)]
struct Shard<T>(RwLock<T>);

/// `T` in shards ([module docs](self)).
pub struct Sharded<T> {
    shards: Box<[Shard<T>]>,
    /// The bits of a key's hash that pick its shard: the shard count's
    /// base-2 logarithm.
    bits: u32,
}

impl<T: Default> Sharded<T> {
    /// A table for `threads` threads: four shards per thread, rounded up
    /// to a power of two, at most [`MAX_SHARDS`]; one for one thread.
    #[must_use]
    pub fn new(threads: usize) -> Self {
        let n = if threads <= 1 {
            1
        } else {
            (threads.min(MAX_SHARDS / 4) * 4).next_power_of_two()
        };
        Sharded {
            shards: (0..n).map(|_| Shard::default()).collect(),
            bits: n.trailing_zeros(),
        }
    }
}

impl<T> Sharded<T> {
    /// The shard of the key whose hash is `key`, to read: other readers
    /// share it.
    pub fn read(&self, key: u64) -> RwLockReadGuard<'_, T> {
        (self.shards[self.at(key)].0.read()).unwrap_or_else(PoisonError::into_inner)
    }

    /// The shard of the key whose hash is `key`, to write: alone.
    pub fn write(&self, key: u64) -> RwLockWriteGuard<'_, T> {
        (self.shards[self.at(key)].0.write()).unwrap_or_else(PoisonError::into_inner)
    }

    /// The shard of the key whose hash is `key`. Fibonacci hashing
    /// spreads a dense key, an interned id or an address, over the
    /// shards by its high bits.
    fn at(&self, key: u64) -> usize {
        if self.bits == 0 {
            return 0;
        }
        // ruled out: the shift leaves `bits` <= 6 bits.
        usize::try_from(key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - self.bits)).expect("shard")
    }

    /// How many shards the table has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.shards.len()
    }

    /// Whether the table has no shard: never, as it has one at least.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shards.is_empty()
    }
}

/// A memo `M` behind one lock, with each key's answer kept in shards in
/// front of it ([module docs](self)).
pub struct Memo<K, V, M> {
    front: Option<Sharded<HashMap<K, V>>>,
    whole: Mutex<M>,
}

impl<K: Copy + Eq + Hash, V: Clone, M: Default> Memo<K, V, M> {
    /// An empty memo for `threads` threads.
    #[must_use]
    pub fn new(threads: usize) -> Self {
        Memo {
            front: (threads > 1).then(|| Sharded::new(threads)),
            whole: Mutex::default(),
        }
    }

    /// `key`'s answer, whose hash is `hash`: the one a shard keeps, else
    /// `make`'s from the whole memo, which the shard then keeps. Two
    /// threads that both miss a new key both ask the whole memo, whose
    /// second answer is its memo's. Cost: one shard read and probe; on
    /// a new key, the whole lock, `make` and a shard write.
    pub fn get(&self, key: K, hash: u64, make: impl FnOnce(&mut M) -> V) -> V {
        let query = || make(&mut self.whole.lock().unwrap_or_else(PoisonError::into_inner));
        let Some(front) = &self.front else {
            return query();
        };
        if let Some(v) = front.read(hash).get(&key) {
            return v.clone();
        }
        let v = query();
        front.write(hash).insert(key, v.clone());
        v
    }
}

#[cfg(test)]
mod tests {
    use super::{Memo, Sharded};
    use crate::HashMap;

    #[test]
    fn a_table_is_a_power_of_two_of_shards_from_its_threads() {
        let counts: Vec<usize> = [0, 1, 2, 3, 8, 64, usize::MAX]
            .iter()
            .map(|&t| Sharded::<()>::new(t).len())
            .collect();
        assert_eq!(counts, [1, 1, 8, 16, 32, 64, 64]);
    }

    #[test]
    fn each_key_finds_what_was_put_under_it() {
        let table: Sharded<HashMap<u32, u32>> = Sharded::new(8);
        for k in 0..1000u32 {
            table.write(u64::from(k)).insert(k, k * 2);
        }
        for k in 0..1000u32 {
            assert_eq!(table.read(u64::from(k)).get(&k), Some(&(k * 2)));
        }
        // Dense keys reach every shard, none with more than twice its share.
        let mut per = vec![0usize; table.len()];
        for k in 0..1000u64 {
            per[table.at(k)] += 1;
        }
        let share = 1000 / table.len();
        assert!(per.iter().all(|&n| n > 0 && n <= 2 * share), "{per:?}");
    }

    // A key asked again, from any thread, is the shard's: the whole memo
    // makes each key once.
    #[test]
    fn a_memo_makes_each_key_once_at_any_thread_count() {
        for threads in [1, 8] {
            let memo: Memo<u32, u32, (HashMap<u32, u32>, u64)> = Memo::new(threads);
            std::thread::scope(|s| {
                for _ in 0..4 {
                    // cost: four threads each query the same 500 keys once.
                    s.spawn(|| {
                        for k in 0..500u32 {
                            let v = memo.get(k, u64::from(k), |(whole, made)| {
                                *whole.entry(k).or_insert_with(|| {
                                    *made += 1;
                                    k + 1
                                })
                            });
                            assert_eq!(v, k + 1);
                        }
                    });
                }
            });
            assert_eq!(memo.whole.lock().expect("unpoisoned").1, 500);
            assert_eq!(memo.front.is_some(), threads > 1);
            if threads == 1 {
                continue;
            }
            // Once every key is in front, no ask reaches the whole memo.
            for k in 0..500u32 {
                memo.get(k, u64::from(k), |_| unreachable!("in front"));
            }
        }
    }
}
