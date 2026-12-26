//! The compiled cache (Compiled Cache, `cli.cache.obj.*`, `cli.cache.gc.*`):
//! the cap from `HD_CACHE_MAX_SIZE`, automatic eviction over later
//! commands, least-recently-used order, `hd cache gc` inside and outside a
//! package, fetched versions left alone, and evicted entries read as misses.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use hd_base::{Hash128, SliceSort as _};
use hd_cache::{CacheStore, DiskStore, EntryKind};
use hd_testkit::{Ran, Scratch};

fn scratch(name: &str) -> Scratch {
    Scratch::new(env!("CARGO_TARGET_TMPDIR"), name)
}

const CART: &str = include_str!("programs/cache_gc/cart.hd");
const TAX: &str = include_str!("programs/cache_gc/tax.hd");
const MAIN: &str = include_str!("programs/cache_gc/main.hd");
const GROWTH_TAX: &str = include_str!("programs/cache_gc/growth_tax.hd");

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
pub(super) struct Entry {
    pub(super) kind: EntryKind,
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
pub(super) fn entries(obj: &Path) -> Vec<Entry> {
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

/// The index's bytes: each shard's head, pages and pack table.
fn index_bytes(obj: &Path) -> u64 {
    DiskStore::folded_index_dirs(obj)
        .map(|dir| sizes(&dir, |name| !name.contains('.') && name != "lock"))
        .sum()
}

/// Physical compiled bytes, including index and obsolete pack records;
/// leases and the publication lock are not entries.
fn total(obj: &Path) -> u64 {
    let packs = sizes(&obj.join("pack-v3"), |name| {
        name.strip_suffix(".pack")
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    });
    packs + index_bytes(obj)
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

/// The two size lines of `hd cache gc`.
fn gc_lines(r: &Ran) -> (String, String) {
    let lines: Vec<&str> = r.out.lines().collect();
    assert_eq!(lines.len(), 2, "{}", r.out);
    assert!(lines[0].starts_with("compiled cache before: "), "{}", r.out);
    assert!(lines[1].starts_with("compiled cache after: "), "{}", r.out);
    (lines[0].to_owned(), lines[1].to_owned())
}

#[test]
fn gc_outside_a_package_prints_both_sizes_and_makes_no_entries() {
    let dir = scratch("gc-outside");
    let cache = dir.join("cache");
    let r = hd(&dir, &cache, None, &["cache", "gc"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    let (before, after) = gc_lines(&r);
    assert_eq!(before, "compiled cache before: 0 B");
    assert_eq!(after, "compiled cache after: 0 B (cap 10.0 GiB)");
    // `native` holds the image of the program `hd` itself.
    assert!(!cache.join("obj").exists());
    // `cli.cache.gc.anywhere`: it reads no manifest, so a broken one is fine.
    std::fs::write(dir.join("hd.toml"), "[package\nname = ").expect("write");
    let r = hd(&dir, &cache, Some("2G"), &["cache", "gc"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    assert_eq!(gc_lines(&r).1, "compiled cache after: 0 B (cap 2.0 GiB)");
}

#[cfg(unix)]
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

#[cfg(unix)]
#[test]
fn gc_reports_an_unreadable_inventory_without_printing_partial_sizes() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch("gc-incomplete");
    let cache = dir.join("cache");
    let shard = cache.join("obj/clpack/00");
    std::fs::create_dir_all(&shard)?;
    std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o000))?;
    // A superuser lists the shard anyway: then there is nothing to test.
    if std::fs::read_dir(&shard).is_err() {
        let r = hd(&dir, &cache, None, &["cache", "gc"]);
        assert_eq!(r.code, Some(101), "{}", r.err);
        assert!(r.out.is_empty(), "{}", r.out);
        assert!(r.err.contains("cannot collect compiled cache"), "{}", r.err);
    }
    std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[test]
fn gc_rejects_an_invalid_cap_and_extra_words() {
    let dir = scratch("gc-usage");
    let cache = dir.join("cache");
    for (cap, args) in [
        (Some("10X"), &["cache", "gc"][..]),
        (Some(""), &["cache", "gc"][..]),
        (None, &["cache"][..]),
        (None, &["cache", "gc", "now"][..]),
        (None, &["cache", "trim"][..]),
    ] {
        let r = hd(&dir, &cache, cap, args);
        assert_eq!(r.code, Some(101), "{cap:?} {args:?}: {}", r.out);
        assert!(r.out.is_empty());
    }
    // A command that compiles rejects the invalid cap too.
    let pkg = package("gc-usage-pkg");
    let r = hd(&pkg, &pkg.cache(), Some("lots"), &["check"]);
    assert_eq!(r.code, Some(101));
    assert!(r.err.contains("HD_CACHE_MAX_SIZE"), "{}", r.err);
}

#[test]
fn gc_evicts_down_to_the_cap_and_leaves_fetched_versions() {
    let pkg = package("gc-cap");
    let cache = pkg.cache();
    let obj = cache.join("obj");
    let r = hd(&pkg, &cache, None, &["build"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    let full = total(&obj);
    assert!(full > 64 * 1024, "{full}");
    // A fetched version and the other cache entries hd owns.
    let version = cache.join("pkg/github.com/acme/json@1.0.0");
    std::fs::create_dir_all(&version).expect("pkg");
    std::fs::write(
        version.join("hd.toml"),
        "[package]\nname = \"json\"\n\n[capabilities]\nConsole = true\n",
    )
    .expect("write");
    std::fs::create_dir_all(cache.join("hash")).expect("hash");
    std::fs::write(cache.join("hash/github.com"), "h1").expect("write");
    let r = hd(&pkg, &cache, Some("16K"), &["cache", "gc"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    let left = total(&obj);
    assert!(left <= 16 * 1024, "{left} bytes left");
    assert!(left < full);
    let (before, after) = gc_lines(&r);
    assert!(
        before.ends_with("KiB") || before.ends_with("MiB"),
        "{before}"
    );
    assert!(after.ends_with("(cap 16.0 KiB)"), "{after}");
    assert!(version.join("hd.toml").exists());
    assert!(cache.join("hash/github.com").exists());
    // A second run finds the cache within the cap and removes nothing.
    let r = hd(&pkg, &cache, Some("16K"), &["cache", "gc"]);
    assert_eq!(total(&obj), left);
    let (before, after) = gc_lines(&r);
    let before = before.strip_prefix("compiled cache before: ");
    let after = after.strip_prefix("compiled cache after: ");
    assert_eq!(before, after.and_then(|a| a.split(" (cap").next()));
    // The evicted entries are misses: the build still succeeds.
    let r = hd(&pkg, &cache, None, &["build"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
}

#[test]
fn commands_evict_over_the_cap_from_hd_cache_max_size() {
    let pkg = package("gc-auto");
    let cache = pkg.cache();
    let obj = cache.join("obj");
    let r = hd(&pkg, &cache, None, &["build"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    assert!(total(&obj) > 64 * 1024);
    let store = DiskStore::new(obj.clone());
    assert_eq!(store.last_collection_cap(), None, "the build fits its cap");
    // One command over a smaller cap, whose index alone passes 90% of it,
    // evicts no pack itself (#2842) and asks for a collection, which a
    // detached `hd cache gc` runs to the low-water mark (#1932); the
    // command does not wait for it. The test does, on the collector's own
    // signals: it records its cap under `obj/gc`'s lock before it
    // collects, and holds that lock until it ends. No later command runs
    // first: one would recompute the evicted entries, which the spec
    // allows within the hour (`cli.cache.obj.evict`).
    let r = hd(&pkg, &cache, Some("16K"), &["check"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    // A hang guard for a collector that never starts, not a time budget:
    // the verdict below does not depend on how fast it runs.
    let started = std::time::Instant::now();
    while store.last_collection_cap() != Some(16 * 1024) {
        assert!(
            started.elapsed() < Duration::from_mins(2),
            "no collection under the 16K cap started"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    store
        .wait_for_collection()
        .expect("wait for the collection");
    let left = total(&obj);
    assert!(left <= 16 * 1024, "{left} bytes left");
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
        include_str!("programs/cache_gc/a_recently_hit_entry_outlives_older_ones.hd"),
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

#[test]
fn evicted_and_vanished_entries_read_as_misses() {
    let pkg = package("gc-vanish");
    let cache = pkg.cache();
    let obj = cache.join("obj");
    let first = hd(&pkg, &cache, None, &["check", "--format", "json"]);
    assert_eq!(first.code, Some(0), "{}", first.err);
    // Alternate packs disappear, as if another process evicted their
    // entries. Multiple index rows can address the same immutable file.
    let packs = entries(&obj)
        .into_iter()
        .map(|e| e.pack)
        .collect::<BTreeSet<_>>();
    for (i, pack) in packs.iter().enumerate() {
        if i % 2 == 0 {
            std::fs::remove_file(pack).expect("remove");
        }
    }
    let second = hd(&pkg, &cache, None, &["check", "--format", "json"]);
    assert_eq!(second.code, Some(0), "{}", second.err);
    // The output, but for how many modules were checked again.
    let summary = |r: &Ran| {
        r.out
            .split(",\"modules_checked\":")
            .next()
            .unwrap_or("")
            .to_owned()
    };
    assert_eq!(summary(&first), summary(&second));
    // An entry cut short is a miss too. A row whose pack went stays when the
    // second check had no need of its entry.
    let packs = DiskStore::new(obj)
        .index_entries()
        .into_iter()
        .filter(|e| e.pack_len.is_some())
        .map(|e| e.pack)
        .collect::<BTreeSet<_>>();
    assert!(!packs.is_empty());
    for pack in packs {
        let bytes = std::fs::read(&pack).expect("entry");
        std::fs::write(pack, &bytes[..bytes.len() / 2]).expect("truncate");
    }
    let third = hd(&pkg, &cache, None, &["check", "--format", "json"]);
    assert_eq!(third.code, Some(0), "{}", third.err);
    assert_eq!(summary(&first), summary(&third));
}

#[test]
fn eviction_running_beside_a_check_never_breaks_it() {
    let pkg = package("gc-concurrent");
    let cache = pkg.cache();
    let warm = hd(&pkg, &cache, None, &["build"]);
    assert_eq!(warm.code, Some(0), "{}", warm.err);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let (builds, gcs) = std::thread::scope(|s| {
        let gc = s.spawn(|| {
            let mut runs = Vec::new();
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                runs.push(hd(&pkg, &cache, Some("0"), &["cache", "gc"]));
            }
            runs
        });
        let builds: Vec<Ran> = (0..6).map(|_| hd(&pkg, &cache, None, &["build"])).collect();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        (builds, gc.join().expect("gc thread"))
    });
    assert!(!gcs.is_empty());
    for r in gcs {
        assert_eq!(r.code, Some(0), "{}", r.err);
    }
    for r in builds {
        assert_eq!((r.code, &r.out), (warm.code, &warm.out), "{}", r.err);
    }
}

/// One `hd check` of `file` over the cache `cache`, its work counted by
/// `HD_WORK` on one thread (`HD_JOBS=1`, as counted runs need).
fn counted_check(dir: &Path, cache: &Path, file: &str, n: usize) -> Command {
    let mut c = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
    c.env("HD_CACHE", crate::counted_images(cache))
        .env_remove("HD_CACHE_MAX_SIZE")
        .env("HD_JOBS", "1")
        .env("HD_WORK", dir.join(format!("work-{n}.json")))
        .current_dir(dir)
        .args(["check", file])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    c
}

/// Counter `name` of run `n`'s work report.
fn counter(dir: &Path, n: usize, name: &str) -> u64 {
    let text = std::fs::read_to_string(dir.join(format!("work-{n}.json"))).expect("work report");
    let at = text.find(&format!("\"{name}\":")).expect("counter") + name.len() + 3;
    text[at..]
        .split([',', '}'])
        .next()
        .and_then(|n| n.parse().ok())
        .expect("count")
}

/// The stall log under cache root `cache`, if any run stopped waiting.
/// A run waits for another run's entry at most `WAIT_DEADLINE` (1 s) and
/// then computes it itself, logging the stall (#2056). On a loaded machine
/// that is the designed bounded duplicate, not a second computation by
/// mistake.
fn stalls(cache: &Path) -> Option<String> {
    // cost: walks the cache's few directories once, after the runs exit.
    let mut dirs = vec![cache.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.file_name().is_some_and(|name| name == "stalls") {
                return std::fs::read_to_string(path).ok();
            }
        }
    }
    None
}

/// Checks the runs' counts against a sequential baseline. Without a stall
/// the runs together do exactly the baseline's work. After a stall, each
/// run does at most one cold run's work, `cold`: a bounded duplicate.
fn assert_computed_once(
    cache: &Path,
    runs: &[(u64, u64)],
    baseline: &[(u64, u64)],
    cold: (u64, u64),
) {
    let sum =
        |runs: &[(u64, u64)], pick: fn(&(u64, u64)) -> u64| runs.iter().map(pick).sum::<u64>();
    if let Some(log) = stalls(cache) {
        for run in runs {
            assert!(
                run.0 <= cold.0 && run.1 <= cold.1,
                "a stalled run computes at most one cold run's work: {runs:?} {cold:?}\n{log}",
            );
        }
        return;
    }
    assert_eq!(
        sum(runs, |r| r.0),
        sum(baseline, |r| r.0),
        "{runs:?} {baseline:?}"
    );
    assert_eq!(
        sum(runs, |r| r.1),
        sum(baseline, |r| r.1),
        "{runs:?} {baseline:?}"
    );
}

/// Waits for every run to exit, each successfully. One that does not
/// within a minute is a deadlock, and the test fails rather than hang.
fn exit_all(runs: Vec<std::process::Child>) {
    let deadline = std::time::Instant::now() + Duration::from_mins(1);
    for mut run in runs {
        let status = loop {
            if let Some(status) = run.try_wait().expect("wait hd") {
                break status;
            }
            if std::time::Instant::now() > deadline {
                let _ = run.kill();
                panic!("an `hd check` run did not exit: a deadlock");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(status.success());
    }
}

/// Runs `files` together over one empty cache, each `hd check`ing its
/// file, and returns each run's `item_body_checks` and `header_types`.
fn together(dir: &Path, cache: &Path, files: &[String]) -> Vec<(u64, u64)> {
    // cost: one process per file, run together.
    exit_all(
        files
            .iter()
            .enumerate()
            .map(|(i, f)| counted_check(dir, cache, f, i).spawn().expect("spawn hd"))
            .collect(),
    );
    (0..files.len())
        .map(|i| {
            (
                counter(dir, i, "item_body_checks"),
                counter(dir, i, "header_types"),
            )
        })
        .collect()
}

/// Each entry is computed once (#1932): N `hd check` processes of one
/// file start together on one empty cache. One checks the file and its
/// std; the others wait for those entries and check nothing, by count.
#[test]
fn processes_checking_one_program_together_compute_each_entry_once() {
    for n in [4, 16] {
        let dir = scratch(&format!("compute-once-{n}"));
        std::fs::write(dir.join("a.hd"), include_str!("programs/cache_gc/processes_checking_one_program_together_compute_each_entry_once.hd")).expect("write");
        let alone = together(&dir, &dir.join("alone"), &["a.hd".to_owned()]);
        let cache = dir.join("cache");
        let runs = together(&dir, &cache, &vec!["a.hd".to_owned(); n]);
        assert_computed_once(&cache, &runs, &alone, alone[0]);
    }
}

/// Files outside folded indexes, relative to `cache`, with every
/// name of sixteen or more hex digits (a pack, a key) as `*`, sorted: two
/// caches of the same shape hold as many files of each kind.
fn shape(cache: &Path) -> Vec<String> {
    let folded: BTreeSet<_> = DiskStore::folded_index_dirs(&cache.join("obj")).collect();
    let mut files = Vec::new();
    // cost: walks the cache's few directories once, after the runs exit.
    let mut dirs = vec![cache.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("cache directory") {
            let path = entry.expect("cache entry").path();
            if path.is_dir() {
                if !folded.contains(&path) {
                    dirs.push(path);
                }
                continue;
            }
            let name = path.strip_prefix(cache).expect("under the cache");
            let mut shaped = String::new();
            let name = name.to_string_lossy();
            for part in name.split_inclusive(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                let word = part.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
                if word.len() >= 16 && word.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                {
                    shaped.push('*');
                    shaped.push_str(&part[word.len()..]);
                } else {
                    shaped.push_str(part);
                }
            }
            files.push(shaped);
        }
    }
    files.sort_stable();
    files
}

/// Cover every shard even when no check happens to trigger a fold.
/// A sibling directory, the logs and the locks must remain visible.
#[test]
fn cache_shape_skips_only_the_stores_folded_directories() {
    let cache = scratch("folded");
    let obj = cache.join("obj");
    let mut visible = Vec::new();
    for dir in DiskStore::folded_index_dirs(&obj) {
        std::fs::create_dir_all(&dir).expect("shard");
        std::fs::write(dir.join("head"), []).expect("head");
        for ext in ["log", "lock"] {
            visible.push(dir.with_extension(ext));
        }
    }
    assert!(!visible.is_empty());
    let sibling = visible[0].parent().expect("index").join("unrelated");
    std::fs::create_dir(&sibling).expect("sibling");
    visible.push(sibling.join("head"));
    let mut want = Vec::new();
    for path in visible {
        std::fs::write(&path, []).expect("file");
        want.push(
            path.strip_prefix(&*cache)
                .expect("relative")
                .to_string_lossy()
                .into_owned(),
        );
    }
    want.sort_stable();
    assert_eq!(shape(&cache), want);
}

/// Eight `hd check`s of one package at once, twice, leave the files one
/// check leaves alone (#2842): each shard's log and lock, the run files
/// and the image of the program `hd`, in no more packs. The front stage's
/// image is there before (`own_images`). Each entry is
/// published once; the runs that met share one pack each, which the last to
/// leave merges, and it removes the claim files, `waits` and `group`. A pack
/// that the first run made before it met another stays, as when it runs alone.
/// So how many there are depends on when the processes start; `hd_cache`'s
/// tests of a group have the merge itself. A stall, which a loaded machine may
/// cause, adds its log and nothing else. A run that reads a shard's total
/// while another writes it does not know the total, so it asks for a
/// collection, whose record is `obj/gc`. Runs that meet append more index
/// records than one run, so a shard's log may pass its fold size and fold
/// into pages (`index/N/`), as any long-lived cache does; those files are
/// the index's own and are not compared.
#[test]
fn eight_checks_of_one_package_at_once_leave_the_files_of_one_check() {
    let pkg = package("contend");
    // Keep all three files inside disk::SETTLE for both waves, even on
    // a loaded host. Crossing it adds a metadata stamp table in a new
    // pack on the warm check, even when a single process runs both checks.
    let future = SystemTime::now() + Duration::from_hours(1);
    for name in ["main.hd", "cart.hd", "tax.hd"] {
        std::fs::File::options()
            .write(true)
            .open(pkg.join("src").join(name))
            .and_then(|file| file.set_modified(future))
            .expect("keep source stamps unsettled");
    }
    let alone = pkg.join("alone");
    crate::own_images(&alone);
    let r = hd(&pkg, &alone, None, &["check"]);
    assert_eq!(r.code, Some(0), "{}", r.err);
    let cache = pkg.join("shared");
    crate::own_images(&cache);
    for _ in 0..2 {
        // cost: eight processes, run together.
        exit_all(
            (0..8)
                .map(|_| {
                    let mut c = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
                    c.env("HD_CACHE", &cache)
                        .env_remove("HD_CACHE_MAX_SIZE")
                        .current_dir(&pkg)
                        .arg("check")
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null());
                    c.spawn().expect("spawn hd")
                })
                .collect(),
        );
    }
    let mut files = shape(&cache);
    if stalls(&cache).is_some() {
        files.retain(|name| !name.ends_with("stalls"));
    }
    // The first command starts a collection.
    files.retain(|name| name != "obj/gc");
    let mut want = shape(&alone);
    let packs = |files: &mut Vec<String>| {
        let all = files.len();
        files.retain(|name| !name.ends_with("*.pack"));
        all - files.len()
    };
    let (made, most) = (packs(&mut files), packs(&mut want));
    assert!((1..=most).contains(&made), "{made} packs, alone {most}");
    assert_eq!(files, want);
}

/// A hundred edits keep the cache under its cap (#2842). Each edit
/// rewrites the forty steps of `tax`, so the entries it leaves behind
/// would pass the cap many times over; each check that ends over the cap
/// evicts the least recently used entries before it exits, and no check
/// waits for a collection.
#[test]
fn a_hundred_edits_keep_the_cache_under_its_cap() {
    let pkg = package("growth");
    let cache = pkg.cache();
    // The cap is the compiled entries' (`cli.cache.obj.cap`). The parser's
    // image, one file beside them, is none.
    let obj = cache.join("obj");
    // Every step multiplies by the edit number, so each edit changes every
    // function's entry.
    let tax = |edit: usize| GROWTH_TAX.replace("x * 1000", &format!("x * {edit}"));
    let check = |edit: usize, cap: Option<&str>| {
        std::fs::write(pkg.join("src/tax.hd"), tax(edit)).expect("write");
        let r = hd(&pkg, &cache, cap, &["check"]);
        assert_eq!(r.code, Some(0), "{}", r.err);
        tree(&obj)
    };
    let first = check(0, None);
    let grown = check(1, None) - first;
    // One check's entries fit within 90% of the cap, with room for eight
    // edits' more; a hundred edits' entries are twice the cap.
    let cap = first * 10 / 9 + 8 * grown;
    assert!(first + 100 * grown > 2 * cap, "{first} {grown}");
    let cap = cap.to_string();
    let mut most = 0;
    for edit in 2..102 {
        most = most.max(check(edit, Some(&cap)));
    }
    let cap: u64 = cap.parse().expect("cap");
    assert!(most <= cap, "{most} bytes over the cap {cap}");
    assert!(
        DiskStore::new(obj).last_collection_cap().is_none(),
        "no check asked for a collection"
    );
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

/// `hd clean --cache` takes a cache that commands filled: the formatter's
/// image is there, which no build has as machine code of its own, and `hd doc --std` its pages
/// (`cli.clean.cache.owned-entries`).
#[test]
fn clean_takes_a_cache_that_commands_filled() {
    let pkg = package("clean-filled");
    let cache = pkg.cache();
    crate::own_images(&cache);
    let images = || std::fs::read_dir(cache.join("native/stages")).map_or(0, Iterator::count);
    let given = images();
    for command in ["check", "fmt"] {
        let done = hd(&pkg, &cache, None, &[command]);
        assert_eq!(done.code, Some(0), "{}", done.err);
    }
    assert!(images() > given, "the formatter leaves an image");
    std::fs::create_dir(cache.join("doc")).expect("pages");
    let cleaned = hd(&pkg, &cache, None, &["clean", "--cache"]);
    assert_eq!(cleaned.code, Some(0), "{}", cleaned.err);
    assert_eq!(std::fs::read_dir(&cache).expect("cache").count(), 0);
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

/// Runs of different programs wait for each other only on what they all
/// need (#1932): four programs that share only std check together over
/// one empty cache. Each checks its own file; std is checked once, as when
/// they run one after another.
#[test]
fn processes_checking_different_programs_together_check_std_once() {
    let dir = scratch("compute-once-programs");
    let files: Vec<String> = (0..4)
        .map(|i| {
            let file = format!("p{i}.hd");
            std::fs::write(dir.join(&file), format!("fn f{i}() -> i32:\n    {i}\n"))
                .expect("write");
            file
        })
        .collect();
    let mut apart = Vec::new();
    for file in &files {
        apart.extend(together(
            &dir,
            &dir.join("apart"),
            std::slice::from_ref(file),
        ));
    }
    let cache = dir.join("together");
    let runs = together(&dir, &cache, &files);
    // Std header checking can check generic default bodies. Count those once,
    // just as in the sequential baseline, rather than assuming none exist.
    // The first sequential run is cold: it checks std and its own file.
    assert_computed_once(&cache, &runs, &apart, apart[0]);
}

/// A rejected parse must not retain its claim across other queries, the
/// next command, or a source edit (#1981). Use the reported CLI fixture,
/// four actual processes and eight cold/warm/repaired batches.
#[test]
fn rejected_parses_then_warm_checks_release_claims_across_processes() {
    const BAD: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/cli/check-fix-elif-continuations/src/lib.hd"
    ));
    const GOOD: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/cli/check-fix-elif-continuations/want/lib.input"
    ));
    rejected_checks("parse", &[("lib.hd", BAD)], GOOD, 2);
}

#[test]
fn rejected_type_checks_then_warm_checks_release_claims_across_processes() {
    const LIB: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/cli/trait-reference-messages/src/lib.hd"
    ));
    const LEFT: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/cli/trait-reference-messages/src/left.hd"
    ));
    const RIGHT: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/cli/trait-reference-messages/src/right.hd"
    ));
    const GOOD: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/cli/trait-reference-messages/valid.hd"
    ));
    rejected_checks(
        "type",
        &[("lib.hd", LIB), ("left.hd", LEFT), ("right.hd", RIGHT)],
        GOOD,
        5,
    );
}

/// Exercise claim liveness across actual cold, warm and repaired commands.
/// Diagnostics themselves remain covered by the included CLI fixtures.
fn rejected_checks(label: &str, files: &[(&str, &str)], good: &str, errors: u64) {
    // The parser and the reporter are made here, outside the deadline, which
    // is for the waits between processes.
    let images = scratch(&format!("rejected-{label}-images"));
    std::fs::write(images.join("bad.hd"), "let").unwrap();
    let made = crate::hd_cached(&images, &images.join("cache"), &["check", "bad.hd"]);
    assert_eq!(made.status.code(), Some(101));
    for round in 0..8 {
        let dir = scratch(&format!("rejected-{label}-claim-{round}"));
        let cache = dir.join("cache");
        crate::shared_images(&cache);
        std::fs::write(dir.join("hd.toml"), "[package]\nname = \"rejectclaim\"\n").unwrap();
        std::fs::create_dir(dir.join("src")).unwrap();
        for &(name, source) in files {
            std::fs::write(dir.join("src").join(name), source).unwrap();
        }
        for (batch, expected) in [(0, 101), (1, 101), (2, 0)] {
            if batch == 2 {
                std::fs::write(dir.join("src/lib.hd"), good).unwrap();
            }
            // cost: four subprocesses per batch, all on one shared cache;
            // one deadline kills every unfinished child before failing.
            let mut children: Vec<_> = (0..4)
                .map(|n| {
                    hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"))
                        .current_dir(&dir)
                        .env("HD_CACHE", &cache)
                        .env("HD_JOBS", if round < 4 { "1" } else { "2" })
                        .env_remove("HD_CACHE_MAX_SIZE")
                        .args(["check", "--format", "json"])
                        .stdout(
                            std::fs::File::create(dir.join(format!("out-{batch}-{n}"))).unwrap(),
                        )
                        .stderr(
                            std::fs::File::create(dir.join(format!("err-{batch}-{n}"))).unwrap(),
                        )
                        .spawn()
                        .unwrap()
                })
                .collect();
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut statuses = [None; 4];
            while statuses.iter().any(Option::is_none) {
                for (n, child) in children.iter_mut().enumerate() {
                    if statuses[n].is_none() {
                        statuses[n] = child.try_wait().unwrap();
                    }
                }
                if std::time::Instant::now() > deadline {
                    for child in &mut children {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    panic!("rejected/warm check deadlocked in round{round}, batch{batch}");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            for (n, status) in statuses.into_iter().enumerate() {
                let out = std::fs::read_to_string(dir.join(format!("out-{batch}-{n}"))).unwrap();
                let err = std::fs::read_to_string(dir.join(format!("err-{batch}-{n}"))).unwrap();
                assert_eq!(status.unwrap().code(), Some(expected), "{out} {err}");
                assert!(!err.contains("panicked"), "{err}");
                let rows: Vec<serde_json::Value> = out
                    .lines()
                    .map(|line| serde_json::from_str(line).expect("diagnostics JSON"))
                    .collect();
                let summary = rows
                    .iter()
                    .find(|row| row["kind"] == "summary")
                    .expect("summary");
                assert_eq!(summary["errors"], if expected == 0 { 0 } else { errors });
            }
        }
    }
}
