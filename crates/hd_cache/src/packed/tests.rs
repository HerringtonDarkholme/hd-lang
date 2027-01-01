//! What this side of the cache adds to the stage: bytes in memory and in
//! packs, jobs that wait, and threads. The rest is tested where it is, in
//! `selfhost/src/cache/`.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hd_base::Hash128;

use super::{LOOKUPS_PER_READER, Settings, Store, WAITING_BYTES, locked, read_locked};
use crate::{CacheStore, EntryKind, encode_entry};

fn scratch(name: &str) -> hd_testkit::Scratch {
    let target = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/kept-tests");
    hd_testkit::Scratch::new(target, name)
}

fn settings(root: &Path) -> Settings {
    Settings {
        root: root.join("obj"),
        cap: String::new(),
        record: Some(Hash128(1)),
        maker: None,
        files: 64,
        start: hd_stages::testing::cache,
        valid: || true,
        warn: |root, why| panic!("{}: {why}", root.display()),
        collect: |_| (),
    }
}

fn store(root: &Path) -> Store {
    Store::new(settings(root))
}

/// The key of entry `n`, in any of the shards.
fn key(n: usize) -> Hash128 {
    let mut hash = hd_base::StableHasher::new("kept-test");
    hash.u64(n as u64);
    hash.finish()
}

fn bytes(n: usize) -> Vec<u8> {
    let body = vec![u8::try_from(n % 251).expect("a byte"); 100 + n % 7 * 500];
    encode_entry(EntryKind::Check, 1, key(n), Hash128(7), 0, &[(1, 1, &body)])
}

/// Entries of a command are there for it at once and for the next command on
/// the disk, and a large one too. Threads read and write together.
#[test]
fn the_next_command_reads_what_one_put() {
    let dir = scratch("the_next_command_reads_what_one_put");
    let large = encode_entry(
        EntryKind::Linked,
        1,
        key(999),
        Hash128(7),
        0,
        &[(1, 1, &vec![3; 3 << 20])],
    );
    {
        let store = store(&dir);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let store = &store;
                // cost: a fixed number of threads, for this test.
                scope.spawn(move || {
                    for n in (thread..400).step_by(4) {
                        assert!(store.get(EntryKind::Check, &key(n)).is_none());
                        store.put(EntryKind::Check, &key(n), &bytes(n));
                        let read = store.get(EntryKind::Check, &key(n));
                        assert_eq!(read.as_deref(), Some(&bytes(n)[..]));
                    }
                });
            }
        });
        store.put(EntryKind::Linked, &key(999), &large);
        assert!(!dir.join("obj").join("pack-v3/index").exists());
    }
    let store = store(&dir);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            // cost: a fixed number of threads, for this test.
            scope.spawn(|| {
                for n in 0..400 {
                    let read = store.get(EntryKind::Check, &key(n));
                    assert_eq!(read.as_deref(), Some(&bytes(n)[..]), "{n}");
                }
            });
        }
    });
    let read = store.get(EntryKind::Linked, &key(999));
    assert_eq!(read.as_deref(), Some(&large[..]));
    assert!(
        store.get(EntryKind::Parse, &key(1)).is_none(),
        "another kind"
    );
}

/// A command that makes much holds no more than a batch of it in memory.
#[test]
fn a_full_batch_goes_to_the_disk() {
    let dir = scratch("a_full_batch_goes_to_the_disk");
    let store = store(&dir);
    let body = [(1, 1, &vec![5; 1 << 20][..])];
    let body = encode_entry(EntryKind::Unit, 1, key(0), Hash128(7), 0, &body);
    let count = 3 * WAITING_BYTES / body.len();
    for n in 0..count {
        store.put(EntryKind::Unit, &key(n), &body);
        let waiting = read_locked(&store.waiting);
        let held: usize = waiting.entries.values().map(|p| p.bytes.len()).sum();
        assert!(held <= WAITING_BYTES + body.len(), "{held}");
    }
    for n in 0..count {
        let read = store.get(EntryKind::Unit, &key(n));
        assert_eq!(read.as_deref(), Some(&body[..]), "{n}");
    }
}

/// While one thread waits for another command's entry, the others go on, and
/// it reads the entry as soon as that command has it.
#[test]
fn a_wait_for_another_command_holds_up_one_thread() {
    let dir = scratch("a_wait_for_another_command_holds_up_one_thread");
    let (one, two) = (store(&dir), store(&dir));
    // The first one is alone and claims nothing. The second waits until that
    // one looks for others again, as it does at each miss. That miss is of one
    // key: the first claims all it missed by then, and the second waits for a
    // second at most.
    assert!(one.get(EntryKind::Check, &key(1)).is_none());
    std::thread::scope(|scope| {
        // cost: a fixed number of threads, for this test.
        let joins = scope.spawn(|| two.get(EntryKind::Check, &key(2)));
        while !joins.is_finished() {
            assert!(one.get(EntryKind::Check, &key(1)).is_none());
        }
    });
    assert!(one.get(EntryKind::Check, &key(3)).is_none());
    assert!(one.claims(EntryKind::Check, &key(3)));
    let went_on = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        // cost: a fixed number of threads, for this test.
        let waits = scope.spawn(|| two.get(EntryKind::Check, &key(3)));
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(30));
            for n in 100..200 {
                assert!(two.get(EntryKind::Unit, &key(n)).is_none());
                went_on.fetch_add(1, Ordering::Relaxed);
            }
        });
        let start = Instant::now();
        while went_on.load(Ordering::Relaxed) < 100 {
            assert!(start.elapsed() < Duration::from_secs(20), "held up");
            std::thread::sleep(Duration::from_millis(1));
        }
        one.put(EntryKind::Check, &key(3), &bytes(3));
        let went_on = start.elapsed();
        let read = waits.join().expect("the wait");
        let waited = start.elapsed();
        let whole = read.as_deref() == Some(&bytes(3)[..]);
        assert!(whole, "went on by {went_on:?}, waited {waited:?}");
    });
}

/// What a command made of a wrong input is no entry for the next one.
#[test]
fn a_command_with_a_wrong_input_leaves_nothing() {
    static VALID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    let dir = scratch("a_command_with_a_wrong_input_leaves_nothing");
    {
        let valid = || VALID.load(Ordering::Relaxed);
        let store = Store::new(Settings {
            valid,
            ..settings(&dir)
        });
        store.put(EntryKind::Check, &key(1), &bytes(1));
        VALID.store(false, Ordering::Relaxed);
        store.put(EntryKind::Check, &key(2), &bytes(2));
        assert!(store.get(EntryKind::Check, &key(2)).is_some());
    }
    let store = store(&dir);
    assert!(store.get(EntryKind::Check, &key(1)).is_none());
    assert!(store.get(EntryKind::Check, &key(2)).is_none());
}

/// A cache that takes no file warns once, and the command goes on.
#[test]
fn a_cache_that_cannot_be_written_warns_once() {
    static WARNED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let dir = scratch("a_cache_that_cannot_be_written_warns_once");
    std::fs::write(dir.join("obj"), "no folder").expect("a file");
    {
        let store = Store::new(Settings {
            warn: |_, why| locked(&WARNED).push(why.to_owned()),
            ..settings(&dir)
        });
        store.put(EntryKind::Check, &key(1), &bytes(1));
        store.publish();
        store.put(EntryKind::Check, &key(2), &bytes(2));
        store.publish();
        for n in [1, 2] {
            let read = store.get(EntryKind::Check, &key(n));
            assert_eq!(read.as_deref(), Some(&bytes(n)[..]));
        }
    }
    assert_eq!(locked(&WARNED).len(), 1, "{:?}", locked(&WARNED));
}

/// The stage knows every kind of entry, and `hd cache gc` with it: they share
/// the list of kinds.
#[test]
fn every_kind_of_entry_is_kept() {
    let dir = scratch("every_kind");
    let kinds = EntryKind::ALL.into_iter();
    let kinds: Vec<_> = kinds.filter(|&kind| kind != EntryKind::Clpack).collect();
    let entry = |kind| encode_entry(kind, 1, key(1), Hash128(7), 0, &[(1, 1, b"it")]);
    {
        let store = store(&dir);
        for &kind in &kinds {
            store.put(kind, &key(1), &entry(kind));
        }
    }
    let store = store(&dir);
    for kind in kinds {
        let read = store.get(kind, &key(1));
        assert_eq!(read.as_deref(), Some(&entry(kind)[..]), "{kind:?}");
    }
}

/// Each command that links leaves the programs of its last two links.
#[test]
fn a_command_keeps_the_programs_of_two_links() {
    let dir = scratch("two_links");
    let linked = |n| encode_entry(EntryKind::Link, 1, key(n), Hash128(7), 0, &[(1, 1, b"it")]);
    for n in 0..4 {
        store(&dir).put(EntryKind::Link, &key(n), &linked(n));
    }
    let store = store(&dir);
    let there = |n| store.get(EntryKind::Link, &key(n)).is_some();
    assert_eq!([0, 1, 2, 3].map(there), [false, false, true, true]);
}

/// A program of 100 KB, in which nothing repeats, whose last bytes say `edit`.
/// The rest is the same in all below 100, and in all from there on.
fn program(edit: usize) -> Vec<u8> {
    let words = (0..6_000)
        .map(|n| n + edit / 100 * 6_000)
        .chain([1_000_000 + edit])
        .map(key);
    let body: Vec<u8> = words.flat_map(|word| word.0.to_le_bytes()).collect();
    encode_entry(
        EntryKind::Link,
        1,
        key(edit),
        Hash128(7),
        0,
        &[(1, 1, &body)],
    )
}

/// A program takes the bytes that it does not share with the last one, and a
/// command that lets go of its old programs leaves those of another command,
/// whose bytes are mostly the same.
#[test]
fn a_command_keeps_the_parts_of_another_ones_program() {
    let dir = scratch("a_command_keeps_the_parts_of_another_ones_program");
    let by = |command: u128| {
        Store::new(Settings {
            record: Some(Hash128(command)),
            ..settings(&dir)
        })
    };
    let size = || -> u64 {
        // cost: the packs of one test's store.
        let packs = std::fs::read_dir(dir.join("obj/pack-v3")).expect("packs");
        let packs = packs.filter_map(|file| file.expect("a file").metadata().ok());
        packs
            .filter(std::fs::Metadata::is_file)
            .map(|file| file.len())
            .sum()
    };
    by(1).put(EntryKind::Link, &key(0), &program(0));
    let first = size();
    by(2).put(EntryKind::Link, &key(1), &program(1));
    let second = size();
    assert!(first > 96_000 && second - first > 96_000);
    for edit in 2..7 {
        by(1).put(EntryKind::Link, &key(edit), &program(edit));
    }
    assert!(size() - second < 5 * 40_000, "{} after {second}", size());
    // Now the first command has another program.
    for edit in 100..103 {
        by(1).put(EntryKind::Link, &key(edit), &program(edit));
    }
    for (edit, there) in [(1, true), (6, false), (101, true), (102, true)] {
        let read = by(3).get(EntryKind::Link, &key(edit));
        assert_eq!(read, there.then(|| program(edit).into()), "{edit}");
    }
}

/// The third build of a compiler lets go of what the first one made, but not of
/// the entries of a stage that all three share, though the first one wrote them.
#[test]
fn a_build_keeps_the_entries_of_the_stages_it_shares() {
    let dir = scratch("a_build_keeps_the_entries_of_the_stages_it_shares");
    let shared = Hash128(100);
    let own = |build: usize| Hash128(build as u128);
    let entry = |n, by| {
        encode_entry(
            EntryKind::Check,
            1,
            key(n),
            by,
            0,
            &[(1, 1, &[7u8; 100][..])],
        )
    };
    let run = |build: usize| {
        let path = dir.to_str().expect("a path in UTF-8").to_owned();
        let store = Store::new(Settings {
            maker: Some((path, own(build))),
            ..settings(&dir)
        });
        store.runs(&[shared, own(build)]);
        if build == 1 {
            store.put(EntryKind::Check, &key(0), &entry(0, shared));
        }
        store.put(EntryKind::Check, &key(build), &entry(build, own(build)));
    };
    for build in 1..=3 {
        run(build);
    }
    let store = store(&dir);
    let held: Vec<bool> = (0..=3)
        .map(|n| store.get(EntryKind::Check, &key(n)).is_some())
        .collect();
    assert_eq!(held, [true, false, true, true]);
}

/// Threads put entries while others publish: the stage writes none that
/// memory has let go, and the next command finds each.
#[test]
fn a_put_beside_a_publication_is_not_lost() {
    let dir = scratch("a_put_beside_a_publication_is_not_lost");
    let (threads, each) = (4, 400);
    {
        let store = store(&dir);
        let putting = AtomicUsize::new(threads);
        std::thread::scope(|scope| {
            for thread in 0..threads {
                let (store, putting) = (&store, &putting);
                // cost: a fixed number of threads, for this test.
                scope.spawn(move || {
                    for n in 0..each {
                        let n = n * threads + thread;
                        store.put(EntryKind::Unit, &key(n), &bytes(n));
                    }
                    putting.fetch_sub(1, Ordering::Relaxed);
                });
            }
            while putting.load(Ordering::Relaxed) > 0 {
                store.publish();
            }
        });
    }
    let store = store(&dir);
    for n in 0..threads * each {
        let read = store.get(EntryKind::Unit, &key(n));
        assert_eq!(read.as_deref(), Some(&bytes(n)[..]), "{n}");
    }
}

/// What the last run found is read where that one found it, by many threads
/// at once; when the packs are gone it is a miss.
#[test]
fn a_run_reads_where_the_last_one_did() {
    let dir = scratch("a_run_reads_where_the_last_one_did");
    {
        let store = store(&dir);
        for n in 0..400 {
            store.put(EntryKind::Unit, &key(n), &bytes(n));
        }
    }
    {
        let store = store(&dir);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let store = &store;
                // cost: a fixed number of threads, for this test.
                scope.spawn(move || {
                    for n in 0..400 - thread {
                        let read = store.places().read(store, (EntryKind::Unit, key(n)));
                        assert_eq!(read.as_deref(), Some(&bytes(n)[..]), "{n}");
                    }
                });
            }
        });
        let other = (EntryKind::Unit, key(400));
        assert!(store.places().read(&store, other).is_none());
    }
    // cost: the packs of this test alone.
    for file in std::fs::read_dir(dir.join("obj/pack-v3")).expect("the cache") {
        let path = file.expect("a file").path();
        if path.extension().is_some_and(|e| e == "pack") {
            std::fs::remove_file(path).expect("a pack that goes");
        }
    }
    let store = store(&dir);
    assert!(
        store
            .places()
            .read(&store, (EntryKind::Unit, key(1)))
            .is_none()
    );
    assert!(store.get(EntryKind::Unit, &key(1)).is_none());
}

/// Few misses start no extra reader instances; once lookups cross the
/// allowance (`1 + lookups / LOOKUPS_PER_READER`), concurrent multi-threaded
/// hits (with and without a run record, including folded pages and segments)
/// and unclaimed misses run through pooled reader stages without acquiring the
/// writer `Store.stage` mutex, and entries published mid-run invalidate reader
/// views via generation bumps so concurrent readers see them at once.
#[test]
fn concurrent_hits_and_unclaimed_misses_bypass_the_stage() {
    let dir = scratch("concurrent_hits_and_unclaimed_misses_bypass_the_stage");
    // 0. Few misses (< LOOKUPS_PER_READER) start no extra reader instances,
    // asking the writer instead; crossing the threshold starts one.
    {
        let store = Store::new(Settings {
            record: None,
            ..settings(&dir)
        });
        for n in 0..9 {
            assert!(store.get(EntryKind::Unit, &key(n)).is_none());
        }
        assert_eq!(store.readers_started.load(Ordering::Relaxed), 0);
        store.lookups.store(LOOKUPS_PER_READER, Ordering::Relaxed);
        assert!(store.get(EntryKind::Unit, &key(9)).is_none());
        assert_eq!(store.readers_started.load(Ordering::Relaxed), 1);
    }
    // 1. Cold unclaimed misses run while the writer stage mutex is held once
    // the lookup allowance permits all 4 reader instances.
    {
        let store = Store::new(Settings {
            record: None,
            ..settings(&dir)
        });
        store
            .lookups
            .store(4 * LOOKUPS_PER_READER, Ordering::Relaxed);
        let _writer_busy = locked(&store.stage);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let store = &store;
                // cost: a fixed number of threads, for this test.
                scope.spawn(move || {
                    for n in (thread..400).step_by(4) {
                        assert!(store.get(EntryKind::Unit, &key(n)).is_none());
                        assert!(store.get(EntryKind::Owned, &key(n)).is_none());
                    }
                });
            }
        });
        assert!(locked(&store.readers).len() <= 4);
    }
    // 2. Populate entries across multiple batches to exercise logs, segments,
    // and folded pages across shards; verify mid-run publish generation bumps
    // make every published entry visible while the writer mutex is held.
    let total = 1500;
    {
        let store = store(&dir);
        // Load empty places once before holding the writer mutex during reads.
        let _ = store.places();
        store
            .lookups
            .store(4 * LOOKUPS_PER_READER, Ordering::Relaxed);
        for batch in 0..3 {
            let start = batch * 500;
            for n in start..start + 500 {
                store.put(EntryKind::Unit, &key(n), &bytes(n));
            }
            store.publish();
            let _writer_busy = locked(&store.stage);
            std::thread::scope(|scope| {
                for thread in 0..4 {
                    let store = &store;
                    // cost: a fixed number of threads, for this test.
                    scope.spawn(move || {
                        for n in (thread..start + 500).step_by(4) {
                            let read = store.get(EntryKind::Unit, &key(n));
                            assert_eq!(read.as_deref(), Some(&bytes(n)[..]), "{batch}:{n}");
                        }
                    });
                }
            });
        }
    }
    // 3. Warm hits WITH NO run record (`record: None`) and warm unclaimed
    // misses read every entry through the reader pool while the writer mutex
    // is held.
    {
        let store = Store::new(Settings {
            record: None,
            ..settings(&dir)
        });
        store
            .lookups
            .store(4 * LOOKUPS_PER_READER, Ordering::Relaxed);
        let _writer_busy = locked(&store.stage);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let store = &store;
                // cost: a fixed number of threads, for this test.
                scope.spawn(move || {
                    for n in (thread..total).step_by(4) {
                        let read = store.get(EntryKind::Unit, &key(n));
                        assert_eq!(read.as_deref(), Some(&bytes(n)[..]), "index hit {n}");
                    }
                    for n in (total + thread..total + 200).step_by(4) {
                        assert!(store.get(EntryKind::Unit, &key(n)).is_none(), "miss {n}");
                    }
                });
            }
        });
    }
    // 4. Warm hits WITH run record (`Places`) also never touch the writer mutex
    // once the record is loaded.
    {
        let store = store(&dir);
        let _ = store.places();
        let _writer_busy = locked(&store.stage);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let store = &store;
                // cost: a fixed number of threads, for this test.
                scope.spawn(move || {
                    for n in (thread..total).step_by(4) {
                        let read = store.get(EntryKind::Unit, &key(n));
                        assert_eq!(read.as_deref(), Some(&bytes(n)[..]), "places hit {n}");
                    }
                });
            }
        });
    }
}
