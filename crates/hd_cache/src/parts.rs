//! The module of a program on the disk. An edit changes little of it, and
//! several entries hold it: what a build wrote, what the next one patches
//! (`docs/compiler/wasm.md` §23.45), and the artifact that a command gives. So
//! the disk store cuts a large entry of these into parts by what its bytes are
//! ([`cut`]), keeps each part once, as a `link` entry under a key made from its
//! bytes, and keeps of the entry itself its header and the keys of its parts.
//! Five edits of one number then add those parts that the number is in, where
//! each added the whole program twice.
//!
//! The header's length and sum are those of the list, so [`crate::is_whole`]
//! tells a damaged one, and a merge copies it as any other entry. The length
//! and the sum of the whole come first after it.
//!
//! cost: one pass over the bytes each way, and a lookup for each part.

use std::ops::Range;
use std::sync::Arc;

use hd_base::{Hash128, StableHasher};

use crate::store::{HEADER_LEN, MAGIC, checksum, decode_entry, encode_entry};
use crate::{EntryKind, LAYOUT_VERSION};

/// An entry of a program this long or longer is kept in parts. A shorter one
/// is hardly longer than the list of them.
const WHOLE: usize = LEAST;

/// Where the header has the length and the sum of what follows it.
const SUMS: Range<usize> = 40..56;
/// Where it has the flags, whose highest bit tells a list of parts.
const FORM: usize = 63;
const LISTED: u8 = 0x80;
/// The header, and the length and the sum of the whole.
const START: usize = HEADER_LEN + 16;

/// What an entry is kept as, if in parts.
pub(crate) fn parts(kind: EntryKind, entry: &[u8]) -> Option<Vec<&[u8]>> {
    let has_module = matches!(kind, EntryKind::Link | EntryKind::Linked);
    let large = has_module && entry.len() >= WHOLE && &entry[..4] == MAGIC;
    large.then(|| cut(&entry[HEADER_LEN..]))
}

/// The key of a part: by its bytes, by the compiler, which lets go of its
/// entries together, and by the command that `owner` names. A command lets go of
/// the parts that its last links had and this one has not, which another
/// command's program may need: so each command has its own.
pub(crate) fn part_key(owner: Hash128, toolchain: Hash128, part: &[u8]) -> Hash128 {
    let mut key = StableHasher::new("part");
    key.hash(owner);
    key.hash(toolchain);
    key.bytes(part);
    key.finish()
}

/// The entry of a part, which is a `link` entry: a command lets go of the
/// parts of a program that it replaced as it does of the program.
pub(crate) fn part(key: Hash128, toolchain: Hash128, part: &[u8]) -> Vec<u8> {
    let (kind, sections) = (EntryKind::Link, [(0, 0, part)]);
    encode_entry(kind, LAYOUT_VERSION, key, toolchain, 0, &sections)
}

/// `entry` as the keys of its parts.
pub(crate) fn listed(entry: &[u8], parts: &[Hash128]) -> Vec<u8> {
    let mut out = Vec::with_capacity(START + parts.len() * 16);
    out.extend_from_slice(&entry[..HEADER_LEN]);
    out.extend_from_slice(&entry[SUMS]);
    out[FORM] |= LISTED;
    for part in parts {
        out.extend_from_slice(&part.0.to_le_bytes());
    }
    let body = &out[HEADER_LEN..];
    let (len, sum) = (body.len() as u64, checksum(body));
    out[SUMS.start..][..8].copy_from_slice(&len.to_le_bytes());
    out[SUMS.start + 8..][..8].copy_from_slice(&sum.to_le_bytes());
    out
}

/// Whether `stored` lists the parts of an entry.
pub(crate) fn is_list(stored: &[u8]) -> bool {
    stored.get(FORM).is_some_and(|flags| flags & LISTED != 0)
}

/// The keys of the parts that `stored` lists. None for a damaged list.
pub(crate) fn list(stored: &[u8]) -> Option<Vec<Hash128>> {
    let (keys, rest) = stored.get(START..)?.as_chunks::<16>();
    let keys = keys.iter().map(|key| Hash128(u128::from_le_bytes(*key)));
    rest.is_empty().then(|| keys.collect())
}

/// An entry that is put together of its parts.
pub(crate) struct Whole {
    entry: Arc<[u8]>,
    /// The end of what is there.
    end: usize,
}

impl Whole {
    /// The one that `stored` lists, which has room for its parts and none of
    /// them. None when they cannot be as long as it says.
    pub(crate) fn new(stored: &[u8]) -> Option<Whole> {
        let sums = stored.get(HEADER_LEN..START)?;
        let len = usize::try_from(u64::from_le_bytes(sums[..8].try_into().ok()?)).ok()?;
        if len / LONGEST > (stored.len() - START) / 16 {
            return None;
        }
        let mut entry: Arc<[u8]> = std::iter::repeat_n(0, HEADER_LEN + len).collect();
        // ruled out: nobody else has it yet.
        let out = Arc::get_mut(&mut entry).expect("new bytes");
        out[..HEADER_LEN].copy_from_slice(&stored[..HEADER_LEN]);
        out[SUMS].copy_from_slice(sums);
        out[FORM] &= !LISTED;
        let end = HEADER_LEN;
        Some(Whole { entry, end })
    }

    /// Adds the part `key`, whose entry is `part`. None for another entry.
    pub(crate) fn add(&mut self, key: Hash128, part: &[u8]) -> Option<()> {
        let (header, sections) = decode_entry(part).ok()?;
        let &[(_, bytes)] = &sections[..] else {
            return None;
        };
        let end = self.end.checked_add(bytes.len())?;
        let out = Arc::get_mut(&mut self.entry)?;
        let to = out.get_mut(self.end..end)?;
        if header.key != key {
            return None;
        }
        to.copy_from_slice(bytes);
        self.end = end;
        Some(())
    }

    /// The entry, if it is what was cut. cost: one hash of its bytes.
    pub(crate) fn done(self) -> Option<Arc<[u8]>> {
        crate::is_whole(&self.entry).then_some(self.entry)
    }
}

/// The fewest bytes of a part, and the most. They are 12 KiB at the mean: an edit
/// adds about five parts, and half of these would be as many more to look up.
const LEAST: usize = 4 << 10;
const LONGEST: usize = 32 << 10;
/// The mark that a part ends at, in the highest bits of a product: one place
/// in 8 Ki has it.
const ENDS: u32 = 13;
/// The golden ratio in 64 bits, whose product spreads a word over them
/// (Knuth, TAOCP 3, 6.4).
const SPREAD: u64 = 0x9e37_79b9_7f4a_7c15;

/// The parts of `bytes`, which end where the 8 bytes before say so: bytes that
/// are in two values are in the same parts of both but at their ends, wherever
/// they lie. restic and Borg keep the versions of a file so, and read 64 bytes
/// by a rolling hash, each step of which waits for the last.
///
/// cost: a multiplication and a test for each byte.
pub(crate) fn cut(mut bytes: &[u8]) -> Vec<&[u8]> {
    let mut parts = Vec::with_capacity(bytes.len() / (LEAST * 4) + 1);
    while !bytes.is_empty() {
        let most = bytes.len().min(LONGEST);
        let words = bytes[..most].windows(8).skip(LEAST - 8);
        let ends = |word: &[u8]| {
            // ruled out: a window has 8 bytes.
            let word = u64::from_le_bytes(word.try_into().expect("8 bytes"));
            // One value over and over, as zeros, ends none.
            word.wrapping_add(1).wrapping_mul(SPREAD) >> (64 - ENDS) == 0
        };
        let end = words.map(ends).position(|end| end);
        let (part, rest) = bytes.split_at(end.map_or(most, |at| LEAST + at));
        parts.push(part);
        bytes = rest;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::{LEAST, LONGEST, START, Whole, cut, is_list, list, listed, part, part_key, parts};
    use crate::{EntryKind, encode_entry, is_whole};
    use hd_base::{Hash128, hash128};

    /// `len` bytes in which nothing repeats.
    fn noise(len: usize) -> Vec<u8> {
        let hashes = (0..=len as u64 / 16).map(|n| hash128(&n.to_le_bytes()).0);
        let mut bytes: Vec<u8> = hashes.flat_map(u128::to_le_bytes).collect();
        bytes.truncate(len);
        bytes
    }

    fn entry(body: &[u8]) -> Vec<u8> {
        let (key, toolchain) = (Hash128(9), Hash128(3));
        encode_entry(EntryKind::Linked, 1, key, toolchain, 7, &[(1, 2, body)])
    }

    #[test]
    fn a_list_of_parts_reads_back_and_a_lost_part_is_a_miss() {
        let entry = entry(&noise(300_000));
        let pieces = parts(EntryKind::Linked, &entry).expect("it is large");
        let keys: Vec<_> = (pieces.iter().map(|p| part_key(Hash128(8), Hash128(3), p))).collect();
        let stored = listed(&entry, &keys);
        assert!(is_whole(&stored) && stored.len() < 2_000);
        assert!(is_list(&stored) && !is_list(&entry));
        assert_eq!(list(&stored).as_ref(), Some(&keys));
        let read = |of: &[(Hash128, usize)]| {
            let mut whole = Whole::new(&stored).expect("it has room");
            for &(key, at) in of {
                whole.add(key, &part(keys[at], Hash128(3), pieces[at]))?;
            }
            whole.done()
        };
        let all: Vec<_> = keys.iter().copied().zip(0..).collect();
        assert_eq!(read(&all).as_deref(), Some(&entry[..]));
        // One is lost, is another, is there twice, or has another's bytes.
        assert!(read(&all[1..]).is_none());
        let mut bad = all.clone();
        bad.swap(1, 2);
        assert!(read(&bad).is_none());
        assert!(read(&[&all[..], &all[..1]].concat()).is_none());
        (bad[1].0, bad[2].0) = (keys[1], keys[2]);
        assert!(read(&bad).is_none());
        // A list that is cut off, and one of fewer parts than its length needs.
        assert!(list(&stored[..stored.len() - 1]).is_none());
        assert!(Whole::new(&stored[..START + 16]).is_none());
    }

    /// The parts of a value that was edited are those of the one before, but
    /// at the edit, however long the value is.
    #[test]
    fn an_edit_changes_the_parts_that_it_is_in() {
        for len in [200_000, 2_000_000] {
            let bytes = noise(len);
            let parts = cut(&bytes);
            assert_eq!(parts.concat(), bytes);
            let sizes = parts.iter().map(|part| part.len());
            assert!(sizes.clone().all(|len| len <= LONGEST));
            assert!(sizes.rev().skip(1).all(|len| len >= LEAST - 64));
            assert!((8 << 10..32 << 10).contains(&(len / parts.len())));
            for edited in [
                [&bytes[..100_000], b"more", &bytes[100_000..]].concat(),
                [&bytes[..100_000], &bytes[100_100..]].concat(),
            ] {
                let fresh = cut(&edited).into_iter().filter(|p| !parts.contains(p));
                assert!(fresh.count() <= 3, "{len}");
            }
        }
    }
}
