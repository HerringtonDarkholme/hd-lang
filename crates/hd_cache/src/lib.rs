#![forbid(unsafe_code)]
//! `hd_cache`: the `CacheStore` interface with its memory and disk stores,
//! entry framing (`crates/hd_cache/DESIGN.md` §5) and the key rules of §5.3. Entries are
//! bytes by `(kind, key)`; every key is `H(tag, fields...)` over content,
//! never a run ID.

use hd_base::{BuildProfile, Hash128, StableHasher};

#[cfg(feature = "disk")]
pub mod disk;
pub mod flight;
pub mod store;
#[cfg(feature = "disk")]
pub use disk::{DiskStore, IndexedEntry, LockFile};
pub use flight::{FlightRun, SingleFlight};
pub use store::{
    CacheStore, DeferredStore, EntryKind, MAX_ENTRY, MemoryStore, OverlayStore, Recent, RecentRun,
    decode_entry, encode_entry,
};

/// The entry layout version (`docs/compiler/data-structures.md` §3.20): part of every
/// toolchain key, so a layout change misses instead of misreading. The number
/// is the one that `selfhost/src/cache/keys.hd` holds.
pub const LAYOUT_VERSION: u16 =
    layout_version(include_str!("../../../selfhost/src/cache/keys.hd").as_bytes());

/// The number after `LAYOUT_VERSION: u16 = ` in `source`. The build fails when
/// it is not there.
const fn layout_version(source: &[u8]) -> u16 {
    let mark = b"pub let LAYOUT_VERSION: u16 = ";
    let (mut at, mut found) = (0, 0);
    while found < mark.len() {
        found = if source[at] == mark[found] {
            found + 1
        } else {
            (source[at] == mark[0]) as usize
        };
        at += 1;
    }
    let first = at;
    let mut number = 0;
    while source[at].is_ascii_digit() {
        number = number * 10 + (source[at] - b'0') as u16;
        at += 1;
    }
    assert!(at > first, "the number of the layout");
    number
}

/// `toolchain_key`: the compiler, the target, the entry layout, the hash
/// function and any option that changes what a stage writes.
#[must_use]
pub fn toolchain_key(compiler: &str, target: &str, options: &str) -> Hash128 {
    let mut k = StableHasher::new("tc");
    k.str(compiler);
    k.str(target);
    k.u16(LAYOUT_VERSION);
    k.str("xxh3-128");
    k.str(options);
    k.finish()
}

/// The package key: the package's name from its manifest.
#[must_use]
pub fn package_key(name: &str) -> Hash128 {
    let mut k = StableHasher::new("pkg");
    k.str(name);
    k.finish()
}

/// `parse_key(f) = H("parse", toolchain, source_hash(f))`: an empty entry
/// whose presence says that these bytes parse without a diagnostic. A
/// `check` hit needs it, since its key ignores comments and blank lines,
/// which can still detach a documentation comment.
#[must_use]
pub fn parse_key(toolchain: Hash128, source_hash: Hash128) -> Hash128 {
    let mut k = StableHasher::new("parse");
    k.hash(toolchain);
    k.hash(source_hash);
    k.finish()
}

/// `depfiles_key(p) = H("depfiles", toolchain, identity(p))`: the skims of
/// a package whose files cannot change under one key, read once per
/// machine instead of skimming its files on every run (§5.5). The
/// browser std is one: its bundle has a stable source-set identity.
#[must_use]
pub fn depfiles_key(toolchain: Hash128, identity: &str) -> Hash128 {
    let mut k = StableHasher::new("depfiles");
    k.hash(toolchain);
    k.str(identity);
    k.finish()
}

/// `prog_key = H("prog", toolchain, pipeline, profile, entry, [(module,
/// content hash)])` (`crates/hd_mono/DESIGN.md` §11.3).
#[must_use]
pub fn prog_key(
    toolchain: Hash128,
    pipeline: Hash128,
    profile: BuildProfile,
    entry: &str,
    modules: &[(&str, Hash128)],
) -> Hash128 {
    let mut k = StableHasher::new("prog");
    k.hash(toolchain);
    k.hash(pipeline);
    k.str(profile.name());
    k.str(entry);
    for (m, h) in modules {
        k.str(m);
        k.hash(*h);
    }
    k.finish()
}

thread_local! {
    /// How many [`task`] frames this thread is inside.
    static TASK_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Runs `f` as one scheduler task on this thread. A work-stealing pool
/// runs a task inside another one's join on the same thread, while the
/// outer task is suspended; a claim records the depth it was taken at, so
/// the disk store tells a suspended task's claim from one this task left
/// behind (DESIGN.md §5.4, "Why claims cannot deadlock"). Cost: two
/// thread-local writes per task.
pub fn task<R>(f: impl FnOnce() -> R) -> R {
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            TASK_DEPTH.with(|d| d.set(d.get() - 1));
        }
    }
    TASK_DEPTH.with(|d| d.set(d.get() + 1));
    let _leave = Leave;
    f()
}

/// The number of [`task`] frames on this thread.
#[must_use]
pub fn task_depth() -> u32 {
    TASK_DEPTH.with(std::cell::Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_depth_counts_nested_tasks_and_unwinds() {
        assert_eq!(task_depth(), 0);
        task(|| {
            assert_eq!(task_depth(), 1);
            task(|| assert_eq!(task_depth(), 2));
            assert_eq!(task_depth(), 1);
            let unwound = std::panic::catch_unwind(|| task(|| panic!("task panics")));
            assert!(unwound.is_err());
            assert_eq!(task_depth(), 1);
        });
        assert_eq!(task_depth(), 0);
    }

    #[test]
    fn keys_change_with_each_field() {
        let tc = toolchain_key("hd 0", "wasm32", "");
        let dev = Hash128(10);
        let (checked, release) = (BuildProfile::Checked, BuildProfile::Release);
        let modules = [("pkg.main", Hash128(1))];
        let p = prog_key(tc, dev, checked, "pkg.main", &modules);
        assert_ne!(p, prog_key(tc, dev, release, "pkg.main", &modules));
        assert_ne!(package_key("a"), package_key("b"));
    }
}
