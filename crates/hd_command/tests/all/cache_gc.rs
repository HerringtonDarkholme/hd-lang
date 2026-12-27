//! The tests of the compiled cache that write entries and ages into a store
//! (Compiled Cache, `cli.cache.obj.*`, `cli.cache.gc.*`), which only the store
//! itself can: the kinds of entry that `hd cache gc` keeps, and
//! least-recently-used order. The others are in `tests/command/tests/cache_gc.hd`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hd_base::Hash128;
use hd_cache::{CacheStore, DiskStore, EntryKind};
use hd_testkit::{Ran, Scratch};

fn scratch(name: &str) -> Scratch {
    Scratch::new(env!("CARGO_TARGET_TMPDIR"), name)
}

const CART: &str = include_str!("../command/programs/cache_gc/cart.hd");
const TAX: &str = include_str!("../command/programs/cache_gc/tax.hd");
const GROWTH_TAX: &str = include_str!("../command/programs/cache_gc/growth_tax.hd");
const MAIN: &str = include_str!("../command/programs/cache_gc/main.hd");

/// A package `shop` of three modules in `src`.
fn package(name: &str) -> Scratch {
    let dir = scratch(name);
    std::fs::write(
        dir.join("hd.toml"),
        "[package]\nname = \"shop\"\n\n[capabilities]\nConsole = true\n",
    )
    .expect("write");
    std::fs::create_dir_all(dir.join("src")).expect("src");
    for (file, text) in [("main.hd", MAIN), ("cart.hd", CART), ("tax.hd", TAX)] {
        std::fs::write(dir.join("src").join(file), text).expect("write");
    }
    dir
}

/// `hd ARGS` in `cwd` over the cache directory `cache`, with the cap `cap`.
/// The cap is the compiled entries', so the cache links the images that the
/// tests share; `hd cache` runs none, and finds the cache as it is.
fn hd(cwd: &Path, cache: &Path, cap: Option<&str>, args: &[&str]) -> Ran {
    if args[0] != "cache" {
        crate::shared_images(cache);
    }
    let mut c = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
    c.env("HD_CACHE", cache).env_remove("HD_CACHE_MAX_SIZE");
    if let Some(cap) = cap {
        c.env("HD_CACHE_MAX_SIZE", cap);
    }
    c.current_dir(cwd)
        .args(args)
        .output()
        .expect("run hd")
        .into()
}

/// One logical compiled entry. Its identity survives pack compaction.
struct Entry {
    kind: EntryKind,
    key: Hash128,
    pack: PathBuf,
    bytes: u64,
    modified: SystemTime,
}

impl Entry {
    fn identity(&self) -> (EntryKind, Hash128) {
        (self.kind, self.key)
    }
}

/// Read the logical directory and verify every indexed range exists in a
/// physical pack. Merely enumerating loose files would silently test none.
/// The pack lengths are read with the index, under its lock: another
/// test's hd may merge packs of a shared store right after.
fn entries(obj: &Path) -> Vec<Entry> {
    DiskStore::new(obj.to_path_buf())
        .index_entries()
        .into_iter()
        .map(|e| {
            assert!(
                e.offset.checked_add(e.len).unwrap() <= e.pack_len.expect("indexed pack"),
                "{e:?} past its pack"
            );
            Entry {
                kind: e.kind,
                key: e.key,
                pack: e.pack,
                bytes: e.len,
                modified: SystemTime::UNIX_EPOCH + Duration::from_secs(e.used),
            }
        })
        .collect()
}

/// The managed files of `dir` that `keep` accepts, by name, in bytes.
fn sizes(dir: &Path, keep: impl Fn(&str) -> bool) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| {
            let entry = entry.expect("pack directory entry");
            let name = entry.file_name();
            if entry.file_type().expect("pack type").is_file() && keep(&name.to_string_lossy()) {
                entry.metadata().expect("pack size").len()
            } else {
                0
            }
        })
        .sum()
}

/// The bytes of every file under `dir`.
fn tree(dir: &Path) -> u64 {
    // cost: walks the cache's few directories once per check.
    let mut bytes = 0;
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("cache directory") {
            let entry = entry.expect("cache entry");
            if entry.file_type().expect("type").is_dir() {
                dirs.push(entry.path());
            } else {
                bytes += entry.metadata().expect("size").len();
            }
        }
    }
    bytes
}

/// The index's bytes: each shard's head, pages and pack table.
fn index_bytes(obj: &Path) -> u64 {
    DiskStore::folded_index_dirs(obj)
        .map(|dir| sizes(&dir, |name| !name.contains('.') && name != "lock"))
        .sum()
}

fn set_age(obj: &Path, entry: &Entry, days: u64) {
    let time = SystemTime::now() - Duration::from_secs(days * 86_400);
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!(
        DiskStore::new(obj.to_path_buf()).set_last_use(entry.kind, &entry.key, seconds),
        "logical entry"
    );
}

fn recent(e: &Entry) -> bool {
    e.modified
        .elapsed()
        .is_ok_and(|age| age < Duration::from_mins(10))
}

/// The collection, which is hd's, knows every kind of entry that is stored:
/// it takes a page with an unknown one for damaged.
#[test]
fn a_collection_keeps_an_entry_of_every_kind() {
    let dir = scratch("cache-gc-kinds");
    let cache = dir.join("cache");
    let store = DiskStore::new(cache.join("obj"));
    let kinds = EntryKind::ALL
        .into_iter()
        .filter(|&kind| kind != EntryKind::Clpack);
    let entries: Vec<_> = kinds
        .flat_map(|kind| (0..40u128).map(move |n| (kind, Hash128(n << 120 | n))))
        .map(|(kind, key)| {
            let bytes = hd_cache::encode_entry(kind, 1, key, Hash128(7), 0, &[]);
            (kind, key, std::sync::Arc::from(bytes))
        })
        .collect();
    store.put_many(&entries);
    drop(store);
    crate::shared_images(&cache);
    let r = hd(&dir, &cache, None, &["cache", "gc"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    let store = DiskStore::new(cache.join("obj"));
    for (kind, key, bytes) in &entries {
        assert!(
            store.get(*kind, key).as_ref() == Some(bytes),
            "{kind:?} {key:?}"
        );
    }
}

#[test]
fn a_recently_hit_entry_outlives_older_ones() {
    let pkg = package("gc-lru");
    let cache = pkg.cache();
    let obj = cache.join("obj");
    let r = hd(&pkg, &cache, None, &["check"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    let initial = entries(&obj);
    let first: Vec<_> = initial.iter().map(Entry::identity).collect();
    for entry in &initial {
        set_age(&obj, entry, 10);
    }
    // An edit leaves the old entries of `tax` unused; the rest are hits,
    // which mark their entries used.
    std::fs::write(
        pkg.join("src/tax.hd"),
        include_str!("../command/programs/cache_gc/a_recently_hit_entry_outlives_older_ones.hd"),
    )
    .expect("write");
    let r = hd(&pkg, &cache, None, &["check"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    // A collection under the default cap folds the index logs into pages,
    // so the index's bytes below are the ones eviction keeps.
    let r = hd(&pkg, &cache, None, &["cache", "gc"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    let all = entries(&obj);
    let (used, unused): (Vec<&Entry>, Vec<&Entry>) = all.iter().partition(|e| recent(e));
    assert!(!unused.is_empty());
    // The hits are entries of the first run that are recent again.
    assert!(used.iter().any(|e| first.contains(&e.identity())));
    // The cap fits every recently used logical entry and the index, but
    // neither the ten-day-old entries nor a three-day-old filler.
    let used_bytes = used.iter().map(|e| e.bytes).sum::<u64>();
    let filler = (EntryKind::Check, Hash128(u128::MAX));
    assert!(!all.iter().any(|entry| entry.identity() == filler));
    {
        let store = DiskStore::new(obj.clone());
        store.put(
            filler.0,
            &filler.1,
            &vec![0; usize::try_from(used_bytes + index_bytes(&obj) + 8192).unwrap()],
        );
    }
    // Each kept frame also keeps its 34-byte footer row, and each pack
    // its 32-byte footer trailer.
    let packs = used.iter().map(|e| &e.pack).collect::<BTreeSet<_>>().len();
    let footers = u64::try_from(used.len() * 34 + packs * 32).unwrap();
    let kept_bytes = used_bytes + index_bytes(&obj) + footers;
    let fillers = entries(&obj)
        .into_iter()
        .filter(|e| e.identity() == filler)
        .collect::<Vec<_>>();
    assert_eq!(fillers.len(), 1);
    for entry in &fillers {
        set_age(&obj, entry, 3);
    }
    let cap = (kept_bytes.div_ceil(9) * 10).to_string();
    let r = hd(&pkg, &cache, Some(&cap), &["cache", "gc"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    let survivors = entries(&obj)
        .into_iter()
        .map(|e| e.identity())
        .collect::<Vec<_>>();
    for entry in &used {
        assert!(
            survivors.contains(&entry.identity()),
            "a used entry was evicted: {:?}",
            entry.identity()
        );
    }
    for entry in &unused {
        assert!(
            !survivors.contains(&entry.identity()),
            "an unused entry stayed: {:?}",
            entry.identity()
        );
    }
    for entry in &fillers {
        assert!(
            !survivors.contains(&entry.identity()),
            "a filler stayed: {:?}",
            entry.identity()
        );
    }
    // Everything the check reads survived, so it checks no module again.
    let r = hd(&pkg, &cache, None, &["check", "--format", "json"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    assert!(r.out.contains("\"modules_checked\":0}"), "{}", r.out);
}

/// The cache holds the live program and the edited bodies, not a program per
/// edit (#3396). Each edit changes one function's body and builds. So the
/// linked modules are those of the last two builds, the records of the
/// source set are the last ones, and what the later edits add is the entries
/// of the edited bodies and their module, and the small packs that wait for
/// their merge.
#[test]
fn body_edits_leave_the_live_program_and_the_edited_bodies() {
    let pkg = package("body-edits");
    let cache = pkg.cache();
    let obj = cache.join("obj");
    let build = |edit: usize| {
        let tax = GROWTH_TAX.replacen("x * 1000", &format!("x * {}", 2000 + edit), 1);
        assert_ne!(tax, GROWTH_TAX);
        std::fs::write(pkg.join("src/tax.hd"), tax).expect("write");
        let r = hd(&pkg, &cache, None, &["build"]);
        assert_eq!(r.code, Some(0), "{}", r.err);
    };
    // The live bytes of the kinds that hold a whole program or source set,
    // those of the others, and the count of the linked modules.
    let live = || {
        let entries = DiskStore::new(obj.clone()).index_entries();
        let bytes = |whole: bool| -> u64 {
            (entries.iter())
                .filter(|e| matches!(e.kind, EntryKind::Link | EntryKind::Depfiles) == whole)
                .map(|e| e.len)
                .sum()
        };
        let links = entries.iter().filter(|e| e.kind == EntryKind::Link);
        (bytes(true), bytes(false), links.count())
    };
    (0..8).for_each(build);
    let (whole, bodies, links) = live();
    let disk = tree(&obj);
    (8..24).for_each(build);
    let (whole_after, bodies_after, links_after) = live();
    let disk_after = tree(&obj);
    assert_eq!(
        (links, links_after),
        (4, 4),
        "a module and its artifact, twice"
    );
    // The record of the files' stamps, some 200 bytes, holds those of the
    // files saved two seconds before, so its length depends on the machine.
    let added = whole_after.saturating_sub(whole);
    assert!(added < whole / 100, "{added} over {whole}");
    let grown = disk_after.saturating_sub(disk);
    let edited = bodies_after - bodies;
    assert!(
        grown < edited + 2 * whole,
        "{grown} over {edited} and twice {whole}"
    );
}
