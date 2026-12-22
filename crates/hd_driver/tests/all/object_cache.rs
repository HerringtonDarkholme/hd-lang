//! A dev link takes each function's object from the program's pack while
//! the function's key is unchanged (#3342): what its unit's emission
//! read or its code, the data it names, its callees' keys and the link's
//! settings. A warm
//! build makes only the objects an edit reaches, and its module is a cold
//! build's. Each input of the key has an edit that changes it alone for
//! one reader: left out of the key (`work::forget_object_reads`), the
//! warm build takes the reader's stale object, and a build that verifies
//! its hits fails, as `forgotten_reads` does for the release records.

use std::fmt::Write as _;

use hd_cache::MemoryStore;
use hd_driver::{CacheVerification, Goal, Output, Packages, build_packages};
use hd_project::MemorySources;
use hd_wasm::work::{ObjectRead, count_object_keys, forget_object_reads};

fn build(store: &MemoryStore, files: &[(&str, &str)], verify: bool) -> Output {
    build_in(store, MemorySources::default(), files, verify)
}

/// [`build`] of the files in `src`, a set named or not.
fn build_in(
    store: &MemoryStore,
    mut src: MemorySources,
    files: &[(&str, &str)],
    verify: bool,
) -> Output {
    for (path, text) in files {
        src.insert(path, text);
    }
    let host = hd_testkit::serial_host(&src, store);
    // A verifying build checks its cache hits in a compiler built with or
    // without debug assertions, as CI's release-built checked conformance
    // run does (`Packages::verify_own`).
    let packages = Packages {
        cache_verification: if verify {
            CacheVerification::Always
        } else {
            CacheVerification::TrustValidated
        },
        verify_own: verify,
        ..Packages::default()
    };
    let goal = Goal::Program {
        entry: "main".into(),
    };
    build_packages(&host, "own", &packages, &goal)
}

/// `n` functions `f0` .. that `main` calls, none inlined; `f0` adds
/// `first`.
fn calls(n: usize, first: usize) -> String {
    calls_by(n, first, "+")
}

/// [`calls`] whose functions apply `op`.
fn calls_by(n: usize, first: usize, op: &str) -> String {
    let mut s = String::from("use std.meta.inline\n");
    for i in 0..n {
        let add = if i == 0 { first } else { i };
        let _ = write!(
            s,
            "\n@inline(.Never)\nfn f{i}(x: i64) -> i64:\n    x {op} {add}\n"
        );
    }
    s.push_str("\npub fn main() -> void $ Console:\n    let t: i64 = 0\n");
    for i in 0..n {
        let _ = writeln!(s, "    t = f{i}(t)");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// The objects of the program's own functions a build made.
fn own_made(out: &Output) -> Vec<&str> {
    let made = &out.counters.objects_made;
    made.iter()
        .map(String::as_str)
        .filter(|p| p.starts_with("own/"))
        .collect()
}

/// #3342: two programs whose exports agree (`main` each), every function
/// of one unlike the other's, alternate in one store, as two projects do
/// in the default cache. Each keeps a pack of its own: a warm build after
/// an edit to `f0` makes `f0`'s and `main`'s objects and reuses the rest,
/// at 8 and at 32 functions. One pack for both was replaced by the other
/// program's at each build, and each warm build reused none of its own.
#[test]
fn two_programs_with_one_entry_keep_their_objects_apart_in_one_store() {
    for n in [8, 32] {
        let store = MemoryStore::default();
        let named = |name: &str, text: &str| {
            build_in(
                &store,
                MemorySources::named(name),
                &[("main.hd", text)],
                false,
            )
        };
        let cold = [
            named("a", &calls_by(n, 100, "+")),
            named("b", &calls_by(n, 100, "-")),
        ];
        let warm = [
            named("a", &calls_by(n, 200, "+")),
            named("b", &calls_by(n, 200, "-")),
        ];
        for (which, (cold, warm)) in ["a", "b"].iter().zip(cold.iter().zip(&warm)) {
            assert!(warm.wasm.is_some(), "{which}: {}", warm.render());
            // The caller's own TIR stays unchanged. Only the edited
            // callee needs another reachability scan in its program.
            assert_eq!(warm.counters.effects_scanned, 1, "{which}, n = {n}");
            assert_eq!(
                warm.counters.effects_reused + 1,
                cold.counters.effects_scanned
            );
            assert_eq!(
                own_made(warm),
                ["own/main/f0#0", "own/main/main#0"],
                "{which}, n = {n}"
            );
            assert_eq!(
                warm.counters.objects_reused + warm.counters.objects_made.len(),
                cold.counters.objects_made.len(),
                "{which}, n = {n}"
            );
        }
    }
}

/// Even when clients omit a source identity (as in-memory programs can),
/// a new collection replaces the previous lists. Alternating large and
/// small programs detects keeping an older program's unreachable entries.
/// Named programs in the same store see only their own previous lists.
#[test]
fn reach_pack_reads_only_one_previous_program() {
    for count in [4, 16] {
        let store = MemoryStore::default();
        let mut previous = 0;
        let mut named = Vec::new();
        for round in 0..2 {
            for i in 0..count {
                let width = if i % 2 == 0 { 16 } else { 2 };
                let text = calls_by(width, 100 + count * round + i, "+");
                let name = format!("program-{i}");
                let files = [("main.hd", text.as_str())];
                let out = build_in(&store, MemorySources::named(&name), &files, true);
                assert!(out.wasm.is_some(), "{}", out.render());
                let c = &out.counters;
                assert!(c.effects_bytes_built > 0);
                if round == 0 {
                    assert_eq!(c.effects_bytes_read, 0);
                    named.push(c.effects_bytes_built);
                } else {
                    assert_eq!(c.effects_bytes_read, named[i]);
                    assert!(c.effects_verified > 0);
                }
                let other = calls_by(width, 500 + count * round + i, "-");
                let shared = build(&store, &[("main.hd", &other)], true);
                assert!(shared.wasm.is_some(), "{}", shared.render());
                assert_eq!(shared.counters.effects_bytes_read, previous);
                assert_eq!(shared.counters.effects_bytes_built, c.effects_bytes_built);
                previous = c.effects_bytes_built;
            }
        }
    }
}

/// A cold build makes every object; an edit to `f0`'s body makes `f0`'s
/// and its caller's, whose key holds `f0`'s, and reuses the rest, at 8 and at 32 functions, and the warm
/// module is a cold build's. The keys take work linear in the program.
#[test]
fn an_edit_makes_only_the_objects_it_reaches() {
    let run = |n: usize| {
        let store = MemoryStore::default();
        let before = calls(n, 100);
        let (cold, work) = count_object_keys(|| build(&store, &[("main.hd", &before)], false));
        assert!(cold.wasm.is_some(), "{}", cold.render());
        assert_eq!(cold.counters.objects_reused, 0, "n = {n}");
        let after = calls(n, 200);
        let warm = build(&store, &[("main.hd", &after)], false);
        assert_eq!(
            own_made(&warm),
            ["own/main/f0#0", "own/main/main#0"],
            "n = {n}"
        );
        assert_eq!(
            warm.counters.objects_reused + warm.counters.objects_made.len(),
            cold.counters.objects_made.len(),
            "n = {n}"
        );
        let fresh = build(&MemoryStore::default(), &[("main.hd", &after)], false);
        assert!(
            warm.wasm == fresh.wasm,
            "n = {n}: not a cold build's module"
        );
        // A build that verifies its hits makes each object again and
        // finds each stored one the same.
        let checked = build(&store, &[("main.hd", &after)], true);
        assert!(checked.wasm == fresh.wasm, "n = {n}: {}", checked.render());
        (cold.counters.objects_made.len(), work)
    };
    let base = run(2);
    let (small, large) = (run(8), run(32));
    // 30 functions over the base against 6: 5x when each key is linear.
    let (objects, work) = (
        (small.0 - base.0, large.0 - base.0),
        (small.1 - base.1, large.1 - base.1),
    );
    assert!(
        objects.0 > 0 && objects.1 == 5 * objects.0,
        "objects at 8 and 32 functions over 2: {objects:?}"
    );
    assert!(
        work.0 > 0 && work.1 <= 6 * work.0,
        "key work at 8 and 32 functions over 2: {work:?}"
    );
}

/// An edit and the function whose object it changes: `before` then
/// `after` as the program's files.
struct Edit {
    before: Vec<(&'static str, &'static str)>,
    after: Vec<(&'static str, &'static str)>,
    reader: &'static str,
}

const MAIN: &str = "main.hd";
const M1: &str = "m1.hd";

/// The edit that changes `read`'s input alone for its reader's key;
/// `None` where no edit changes it apart from another input.
fn edit(read: ObjectRead) -> Option<Edit> {
    let other = |m1: [&'static str; 2], main: &'static str, reader| Edit {
        before: vec![(M1, m1[0]), (MAIN, main)],
        after: vec![(M1, m1[1]), (MAIN, main)],
        reader,
    };
    Some(match read {
        // `c`'s own body.
        ObjectRead::Unit => Edit {
            before: vec![(MAIN, include_str!("programs/object_cache/unit_7.hd"))],
            after: vec![(MAIN, include_str!("programs/object_cache/unit_8.hd"))],
            reader: "own/main/c#0",
        },
        // The constant the link folds into `read_k` for the binding.
        ObjectRead::Rewritten => other(
            [
                include_str!("programs/object_cache/fold_3.hd"),
                include_str!("programs/object_cache/fold_4.hd"),
            ],
            include_str!("programs/object_cache/fold_main.hd"),
            "own/main/read_k#0",
        ),
        // No edit changes what a caller's steps read of a callee (its
        // leaf, its forward, its signature) apart from the caller's own
        // input: a unit's emission reads each instance it calls, and the
        // link builds its own callers (the program's init) with their
        // callees.
        ObjectRead::Callees => return None,
        // No edit renames the data a reader names apart from its own
        // input: a literal is named by its bytes, which its unit holds,
        // and a binding's slot moves with the address its unit's
        // emission reads.
        ObjectRead::Data => return None,
        // A setting follows the whole program: an edit that flips one
        // (a reference ring links the cycle collector) changes the
        // runtime's helpers too, and a reader's code calls them by name.
        ObjectRead::Settings => return None,
    })
}

/// Whether `out` made the object of function `name`.
fn made(out: &Output, name: &str) -> bool {
    out.counters.objects_made.iter().any(|m| m == name)
}

/// The warm build after `e`, on a store its `before` filled.
fn warm(e: &Edit, verify: bool) -> Output {
    let store = MemoryStore::default();
    let cold = build(&store, &e.before, verify);
    assert!(cold.wasm.is_some(), "{}", cold.render());
    build(&store, &e.after, verify)
}

#[test]
fn each_object_read_left_out_of_the_key_reuses_a_stale_object() {
    for read in ObjectRead::ALL {
        let Some(e) = edit(read) else {
            continue;
        };
        forget_object_reads(None);
        let out = warm(&e, false);
        assert!(out.wasm.is_some(), "{read:?}: {}", out.render());
        assert!(
            made(&out, e.reader),
            "{read:?}: the edit does not make {} again: {:?}",
            e.reader,
            out.counters.objects_made
        );
        let cold = build(&MemoryStore::default(), &e.after, false);
        assert!(out.wasm == cold.wasm, "{read:?}: not a cold build's module");
        forget_object_reads(Some(read));
        let stale = warm(&e, false);
        let checked = warm(&e, true);
        forget_object_reads(None);
        assert!(
            !made(&stale, e.reader),
            "{read:?}: left out of the key, yet {} is made again",
            e.reader
        );
        assert!(
            checked.wasm.is_none(),
            "{read:?}: left out of the key, yet the checked build passes"
        );
    }
}
