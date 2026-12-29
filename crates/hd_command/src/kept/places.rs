//! The places that the last run of a command recorded (`pack-v3/runs/<name>`),
//! which any thread searches and reads from without the stage. Loaded directly
//! on the host with checksum verification, reading packs through the shared
//! [`super::packs::PackPool`], and reported back to the stage at settlement
//! ([`super::Job::Saw`]) when the stage ran.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{self, AtomicU8};

use hd_base::Hash128;
use hd_cache::EntryKind;

use super::index::{MAX_INDEX, Rows, decode_record, read_small};
use super::packs::{PackRead, USE_MARK_AGE, mark_used};
use super::{Entry, Store};

pub(super) struct Places {
    /// Verified run-record rows, sorted by kind and key.
    rows: Rows,
    /// A bit for each row that was used.
    used: Vec<AtomicU8>,
}

impl Places {
    /// Reads and verifies `<root>/pack-v3/runs/<name>` directly without
    /// starting the `cache` stage. Missing or corrupt records yield an empty
    /// table.
    pub(super) fn load(root: &Path, record: Option<Hash128>) -> Places {
        let Some(name) = record else {
            return Places::empty();
        };
        let path = root
            .join("pack-v3")
            .join("runs")
            .join(format!("{:032x}", name.0));
        if let Ok(meta) = std::fs::symlink_metadata(&path)
            && meta.file_type().is_file()
            && meta
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > USE_MARK_AGE)
        {
            mark_used(&path);
        }
        let rows = read_small(&path, MAX_INDEX)
            .ok()
            .flatten()
            .and_then(decode_record)
            .unwrap_or_else(Rows::empty);
        let count = rows.len();
        Places {
            used: (0..count.div_ceil(8)).map(|_| AtomicU8::new(0)).collect(),
            rows,
        }
    }

    const fn empty() -> Places {
        Places {
            rows: Rows::empty(),
            used: Vec::new(),
        }
    }

    pub(super) const fn has_rows(&self) -> bool {
        !self.rows.is_empty()
    }

    pub(super) fn header_checksum(&self) -> Option<[u8; 16]> {
        self.rows.header_checksum()
    }

    /// The bytes of `entry` where the last run found them. None when the
    /// index has to say. cost: O(log(rows)) binary search + one lock-free/pooled
    /// pack read.
    pub(super) fn read(&self, store: &Store, entry: Entry) -> Option<Arc<[u8]>> {
        if self.rows.is_empty() || matches!(entry.0, EntryKind::Clpack | EntryKind::Iface) {
            return None;
        }
        let at = self.rows.find_index(entry)?;
        let loc = self.rows.location_at(at)?;
        let PackRead::Hit(bytes) = store.packs.read(loc.pack, loc.offset, loc.len) else {
            return None;
        };
        let mask = 1 << (at % 8);
        let slot = &self.used[at / 8];
        if slot.load(atomic::Ordering::Relaxed) & mask == 0 {
            slot.fetch_or(mask, atomic::Ordering::Relaxed);
        }
        store.touch_if_stale(entry, loc.used);
        Some(bytes)
    }

    /// Gives the bits of the rows that were used.
    pub(super) fn end(&self) -> Vec<u8> {
        self.used
            .iter()
            .map(|b| b.load(atomic::Ordering::Relaxed))
            .collect()
    }
}
