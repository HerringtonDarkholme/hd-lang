//! The value at a [`CachePlace`], at any size. An entry of the
//! compiled cache holds at most [`hd_cache::MAX_ENTRY`] bytes, and a store
//! leaves a larger one out, so a large value is stored in parts, each under
//! a key made from its bytes, as restic and Borg store a large file. Parts
//! need no change to the store's format: an `hd` from before them shares
//! the directory, and its collection and eviction treat them as entries.

use hd_base::{Hash128, hash128};
use hd_cache::{CacheStore, EntryKind, decode_entry, depfiles_key, encode_entry};

use crate::{CacheSection, LAYOUT};

/// The most bytes of a value that one entry holds.
const PART: usize = 32 * 1024 * 1024;
const _: () = assert!(PART <= hd_cache::MAX_ENTRY / 2, "a part and its header fit");

/// What an entry's one section holds: the whole value, a part of one, or
/// the keys of a value's parts in their order.
const VALUE: u16 = 0;
const PIECE: u16 = 1;
const PARTS: u16 = 2;

/// Where a value is: its entry's kind, and the build and key that the
/// entry's header repeats.
#[derive(Clone, Copy)]
pub struct CachePlace {
    kind: EntryKind,
    toolchain: Hash128,
    key: Hash128,
}

impl CachePlace {
    /// The place `key` of the build `toolchain`. A `program` is a `link`
    /// entry, as the module it is made from, so the store lets it go once
    /// later builds replaced it.
    #[must_use]
    pub fn new(toolchain: Hash128, key: Hash128, program: bool) -> CachePlace {
        let kind = if program {
            EntryKind::Link
        } else {
            EntryKind::Depfiles
        };
        CachePlace {
            kind,
            toolchain,
            key,
        }
    }

    #[must_use]
    pub fn key(self) -> Hash128 {
        self.key
    }

    /// The value here, or `None` when it or a part of it is gone.
    ///
    /// cost: one lookup, and one more per [`PART`] bytes of a larger value.
    #[must_use]
    pub fn read(self, store: &dyn CacheStore) -> Option<Vec<u8>> {
        self.held(store).map(|value| value.to_vec())
    }

    /// [`Self::read`], a value of one entry in the store's own allocation.
    pub(crate) fn held(self, store: &dyn CacheStore) -> Option<CacheSection> {
        let (what, value) = self.entry(store)?;
        match what {
            VALUE => Some(value),
            PARTS => {
                let (keys, rest) = value.as_chunks::<16>();
                let mut value = Vec::new();
                for &key in keys {
                    let key = Hash128(u128::from_le_bytes(key));
                    let (what, part) = Self { key, ..self }.entry(store)?;
                    if what != PIECE {
                        return None;
                    }
                    if value.is_empty() {
                        value.reserve_exact(keys.len() * part.len());
                    }
                    value.extend_from_slice(&part);
                }
                rest.is_empty().then(|| CacheSection::whole(value.into()))
            }
            _ => None,
        }
    }

    fn entry(self, store: &dyn CacheStore) -> Option<(u16, CacheSection)> {
        let bytes = store.get(self.kind, &self.key)?;
        let (h, sections) = decode_entry(&bytes).ok()?;
        let &[(section, value)] = &sections[..] else {
            return None;
        };
        (h.key == self.key && h.toolchain == self.toolchain && h.layout == LAYOUT).then_some(())?;
        Some((section.kind, CacheSection::part(&bytes, section, value)?))
    }

    /// Stores `value` here.
    pub fn write(self, store: &dyn CacheStore, value: &[u8]) {
        self.write_by(store, value, PART);
    }

    /// The parts are put before the entry that names them. The part of an
    /// edited program that the edit left alone keeps its key.
    fn write_by(self, store: &dyn CacheStore, value: &[u8], part: usize) {
        if value.len() <= part {
            return self.put(store, VALUE, value);
        }
        let mut keys = Vec::new();
        for bytes in value.chunks(part) {
            let of = format!("part:{:032x}", hash128(bytes).0);
            let key = depfiles_key(self.toolchain, &of);
            Self { key, ..self }.put(store, PIECE, bytes);
            keys.extend(key.0.to_le_bytes());
        }
        self.put(store, PARTS, &keys);
    }

    fn put(self, store: &dyn CacheStore, what: u16, bytes: &[u8]) {
        let sections = [(what, 0, bytes)];
        let entry = encode_entry(self.kind, LAYOUT, self.key, self.toolchain, 0, &sections);
        store.put(self.kind, &self.key, &entry);
    }
}

#[cfg(test)]
mod tests {
    use super::{CachePlace, EntryKind};
    use hd_base::Hash128;
    use hd_cache::MemoryStore;

    const AT: CachePlace = CachePlace {
        kind: EntryKind::Link,
        toolchain: Hash128(1),
        key: Hash128(2),
    };

    fn value(len: usize) -> Vec<u8> {
        (0..len).map(|i| u8::try_from(i / 10).unwrap()).collect()
    }

    /// Cost Model: one entry per part and the one that names them, at two
    /// sizes; a value that fits in one part is one entry.
    #[test]
    fn a_value_of_any_size_reads_back_from_its_parts() {
        for (len, entries) in [
            (0, 1),
            (10, 1),
            (11, 3),
            (100, 11),
            (1000, 101),
            (1005, 102),
        ] {
            let store = MemoryStore::default();
            AT.write_by(&store, &value(len), 10);
            assert_eq!(store.len(), entries, "{len}");
            assert_eq!(AT.read(&store), Some(value(len)), "{len}");
        }
    }

    /// An edit's value shares the parts it left alone, and equal parts of
    /// one value are one entry.
    #[test]
    fn an_edited_value_writes_the_parts_that_changed() {
        let store = MemoryStore::default();
        AT.write_by(&store, &value(100), 10);
        store.drain_new();
        let mut edited = value(100);
        edited[55] = 0;
        let after = CachePlace {
            key: Hash128(3),
            ..AT
        };
        after.write_by(&store, &edited, 10);
        assert_eq!(store.len(), 13, "the part of the edit and its list");
        assert_eq!(after.read(&store), Some(edited));
        assert_eq!(AT.read(&store), Some(value(100)));
        AT.write_by(&store, &[200; 100], 10);
        assert_eq!(store.len(), 14);
        assert_eq!(AT.read(&store), Some(vec![200; 100]));
    }

    /// A part that the store let go is a miss of the value, never a shorter
    /// one, and so is one of another build of hd.
    #[test]
    fn a_missing_part_is_a_miss() {
        let whole = MemoryStore::default();
        AT.write_by(&whole, &value(30), 10);
        let written = whole.drain_new();
        assert_eq!(written.len(), 4);
        for gone in &written {
            let store = MemoryStore::default();
            for (kind, key) in written.iter().filter(|e| *e != gone) {
                use hd_cache::CacheStore as _;
                store.put(*kind, key, &whole.get(*kind, key).unwrap());
            }
            assert_eq!(AT.read(&store), None);
        }
        let other = CachePlace {
            toolchain: Hash128(9),
            ..AT
        };
        assert_eq!(other.read(&whole), None);
    }
}
