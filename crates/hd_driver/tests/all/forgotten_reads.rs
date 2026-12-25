//! Each kind of read a release build records with a reused form (#3303,
//! `testing::ReadKind`) has an edit that changes that kind's answer alone
//! for one reader, whose own body and key stay the same. A warm build
//! makes the reader again, and its module is a cold build's. With the kind
//! left out of every record (`testing::forget_reads`), the warm build
//! takes the reader's stale form: it is not made again, and a debug
//! build's recheck of each hit fails the build where the stale form
//! differs. So the test fails when a read is left out of the record, as
//! `gate_flip` fails when a gate is left out of the key.

use hd_cache::MemoryStore;
use hd_driver::testing::{ReadKind, forget_reads};
use hd_driver::{BuildProfile, EngineTarget, Goal, OptLevel, Output, Packages, build_packages};
use hd_project::MemorySources;

/// An edit and the reader it makes again: `before` then `after` as the
/// program's files, the reader's path, and whether the walk inlines it
/// again (else the passes own it again), and whether the reader is an
/// instance (else an item's own body).
struct Edit {
    before: Vec<(&'static str, &'static str)>,
    after: Vec<(&'static str, &'static str)>,
    reader: &'static str,
    inlined: bool,
    instance: bool,
    /// Built as the release profile for Wasmtime, which gives a sole
    /// caller its bonus.
    release: bool,
}

const MAIN: &str = "main.hd";
const M1: &str = "m1.hd";

/// The edit that changes `kind`'s answer alone for its reader; `None`
/// where no edit changes it apart from another kind's (the kind's reads
/// still go through the recording accessors).
fn edit(kind: ReadKind) -> Option<Edit> {
    let owned = |m1: [&'static str; 2], main: &'static str, reader| Edit {
        before: vec![(M1, m1[0]), (MAIN, main)],
        after: vec![(M1, m1[1]), (MAIN, main)],
        reader,
        inlined: false,
        instance: false,
        release: false,
    };
    let instance = |m1: [&'static str; 2], main: &'static str, reader| Edit {
        instance: true,
        ..owned(m1, main, reader)
    };
    let inlined = |m1: [&'static str; 2], main: &'static str, reader| Edit {
        inlined: true,
        ..owned(m1, main, reader)
    };
    Some(match kind {
        // `note` starts writing a global.
        ReadKind::Memory => owned(
            [
                include_str!("programs/forgotten_reads/memory_pure.hd"),
                include_str!("programs/forgotten_reads/memory_writes.hd"),
            ],
            include_str!("programs/forgotten_reads/memory_main.hd"),
            "own/main/main",
        ),
        // `poke` writes the field `around` holds over the call.
        ReadKind::Fields => owned(
            [
                include_str!("programs/forgotten_reads/fields_b.hd"),
                include_str!("programs/forgotten_reads/fields_a.hd"),
            ],
            include_str!("programs/forgotten_reads/fields_main.hd"),
            "own/main/around",
        ),
        // `touch` starts keeping its string.
        ReadKind::Lends => owned(
            [
                include_str!("programs/owned_release_edit/m1_reads.hd"),
                include_str!("programs/owned_release_edit/m1_keeps.hd"),
            ],
            include_str!("programs/forgotten_reads/lends_main.hd"),
            "own/main/main",
        ),
        // `pick` returns its other parameter.
        ReadKind::ReturnLoan => owned(
            [
                include_str!("programs/forgotten_reads/loan_first.hd"),
                include_str!("programs/forgotten_reads/loan_second.hd"),
            ],
            include_str!("programs/forgotten_reads/loan_main.hd"),
            "own/main/main",
        ),
        // `a` copies `scale`'s body, which changes.
        ReadKind::Body => inlined(
            [
                include_str!("programs/owned_release_edit/m1_scale3.hd"),
                include_str!("programs/owned_release_edit/m1_scale5.hd"),
            ],
            include_str!("programs/owned_release_edit/copies.hd"),
            "own/main/a",
        ),
        // `reset` starts reassigning the binding `first` folds through.
        ReadKind::Constants => inlined(
            [
                include_str!("programs/owned_release_edit/ops_plus.hd"),
                include_str!("programs/owned_release_edit/ops_swap.hd"),
            ],
            include_str!("programs/owned_release_edit/ops_main.hd"),
            "own/m1/first",
        ),
        // `score` gets a second caller.
        ReadKind::Caller => Edit {
            before: vec![(MAIN, include_str!("programs/forgotten_reads/caller_one.hd"))],
            after: vec![(MAIN, include_str!("programs/forgotten_reads/caller_two.hd"))],
            reader: "own/main/main",
            inlined: true,
            instance: false,
            release: true,
        },
        // `Outer`, which `keep[Outer]` gets as its type argument and its
        // generic body never names, gets a field with drop glue beside
        // the one `main` reads, so what the instance drops changes.
        ReadKind::Decl => instance(
            [
                include_str!("programs/forgotten_reads/decl_plain.hd"),
                include_str!("programs/forgotten_reads/decl_dropped.hd"),
            ],
            include_str!("programs/forgotten_reads/decl_main.hd"),
            "own/main/keep",
        ),
        // The same edit, which only the digest of the declarations `main`
        // names tells to `tag`'s instances, a lifted generic local
        // function's, made from `main`'s body: their forms name no
        // `Outer`, so they are in fact the same, as the left-out run shows.
        ReadKind::ThreadGuard => return None, // exercised by the reach pack test below
        ReadKind::BodyDecls => instance(
            [
                include_str!("programs/forgotten_reads/decl_plain.hd"),
                include_str!("programs/forgotten_reads/decl_dropped.hd"),
            ],
            include_str!("programs/forgotten_reads/body_decls_main.hd"),
            "own/main/main",
        ),
        // `at` starts to pass the loan of an element to its caller.
        ReadKind::LoanGuard => inlined(
            [
                include_str!("programs/forgotten_reads/guard_field.hd"),
                include_str!("programs/forgotten_reads/guard_element.hd"),
            ],
            include_str!("programs/forgotten_reads/guard_main.hd"),
            "own/main/main",
        ),
        // The exclusive copy's mask moves with the lent bit, the `lent`
        // entry is read with it, and a `read` entry is a recursive
        // component's own.
        ReadKind::Exclusive | ReadKind::Lent | ReadKind::Read => return None,
    })
}

fn build(store: &MemoryStore, files: &[(&str, &str)], release: bool) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    let host = hd_testkit::serial_host(&src, store);
    let mut packages = Packages {
        level: OptLevel::Optimized,
        ..Packages::default()
    };
    if release {
        packages.target = EngineTarget::Wasmtime;
        packages.build_profile = BuildProfile::Release;
    }
    let goal = Goal::Program {
        entry: "main".into(),
    };
    build_packages(&host, "own", &packages, &goal)
}

/// The warm build after `e`, on a store its `before` filled.
fn warm(e: &Edit) -> Output {
    let store = MemoryStore::default();
    let cold = build(&store, &e.before, e.release);
    assert!(cold.wasm.is_some(), "{}", cold.render());
    build(&store, &e.after, e.release)
}

fn made(out: &Output, e: &Edit) -> bool {
    let c = &out.counters;
    let made = if e.inlined {
        &c.bodies_inlined
    } else if e.instance {
        &c.instances_owned
    } else {
        &c.bodies_owned
    };
    made.iter().any(|b| b == e.reader)
}

#[test]
fn each_read_kind_left_out_of_the_record_reuses_a_stale_reader() {
    for kind in ReadKind::ALL {
        let Some(e) = edit(kind) else {
            continue;
        };
        forget_reads(&[]);
        let out = warm(&e);
        assert!(out.wasm.is_some(), "{kind:?}: {}", out.render());
        assert!(
            made(&out, &e),
            "{kind:?}: the edit does not make {} again",
            e.reader
        );
        let cold = build(&MemoryStore::default(), &e.after, e.release);
        assert!(out.wasm == cold.wasm, "{kind:?}: not a cold build's module");
        // A settled callee's answers go in one message, which reads what it
        // lends as its mask too: either record finds the edit.
        forget_reads(match kind {
            ReadKind::Lends => &[ReadKind::Lends, ReadKind::Lent],
            _ => std::slice::from_ref(&kind),
        });
        let stale = warm(&e);
        forget_reads(&[]);
        assert!(
            stale.wasm.is_none() || !made(&stale, &e),
            "{kind:?}: left out of the record, yet {} is made again",
            e.reader
        );
    }
}

fn reach(store: &MemoryStore, n: usize, note: &str, checked: bool) -> Output {
    // A checked build here audits every hit, as `hd`'s do.
    let audit = if checked {
        hd_driver::CacheVerification::Always
    } else {
        hd_driver::CacheVerification::TrustValidated
    };
    reach_with(store, n, note, checked, audit)
}

fn reach_with(
    store: &MemoryStore,
    n: usize,
    note: &str,
    checked: bool,
    cache_verification: hd_driver::CacheVerification,
) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in super::emitted_unit_edit::program(n, note, "x + 1") {
        src.insert(&path, &text);
    }
    let host = hd_testkit::serial_host(&src, store);
    let packages = Packages {
        checked,
        cache_verification,
        ..Packages::default()
    };
    build_packages(
        &host,
        "own",
        &packages,
        &Goal::Program {
            entry: "main".into(),
        },
    )
}

#[test]
fn one_body_edit_scans_one_reachable_instance() {
    for width in [8, 64] {
        let store = MemoryStore::default();
        let initial = reach(&store, width, "\"a\"", false);
        assert!(initial.wasm.is_some(), "{}", initial.render());
        assert!(initial.counters.effects_scanned > width);
        for text in ["\"b\"", "\"c\""] {
            let warm = reach(&store, width, text, false);
            assert!(warm.wasm.is_some(), "{}", warm.render());
            assert_eq!(warm.counters.effects_scanned, 1);
            assert_eq!(warm.counters.effects_verified, 0);
            assert_eq!(
                warm.counters.effects_reused + 1,
                initial.counters.effects_scanned
            );
            let cold = reach(&MemoryStore::default(), width, text, false);
            assert!(warm.wasm == cold.wasm, "stale effects changed the module");
        }
    }
}

/// A checked build that trusts validated hits, as the conformance
/// harness's outside its determinism quarter, reuses stored effects
/// unscanned; one that audits scans each again (#3130, amended).
#[cfg(feature = "checked-builds")]
#[test]
fn a_trusting_checked_build_reuses_effects_unverified() {
    use hd_driver::CacheVerification::{Always, TrustValidated};
    let store = MemoryStore::default();
    let initial = reach_with(&store, 8, "\"a\"", true, TrustValidated);
    assert!(initial.wasm.is_some(), "{}", initial.render());
    let trusted = reach_with(&store, 8, "\"b\"", true, TrustValidated);
    assert!(trusted.wasm.is_some(), "{}", trusted.render());
    assert!(trusted.counters.effects_reused > 0);
    assert_eq!(trusted.counters.effects_verified, 0);
    let audited = reach_with(&store, 8, "\"c\"", true, Always);
    assert!(audited.counters.effects_reused > 0);
    assert_eq!(
        audited.counters.effects_verified,
        audited.counters.effects_reused
    );
    let cold = reach_with(&MemoryStore::default(), 8, "\"b\"", true, Always);
    assert!(
        trusted.wasm == cold.wasm,
        "trusted effects changed the module"
    );
}

#[cfg(feature = "checked-builds")]
#[test]
fn forgotten_thread_guard_reuses_stale_effects() {
    use hd_driver::testing::hide_thread_guards;
    // Only the intrinsic flag changes for the runtime callers. Editing
    // note forces a collection instead of a whole-program cache hit.
    let edited = |forget| {
        let store = MemoryStore::default();
        let initial = reach(&store, 2, "\"a\"", true);
        assert!(initial.wasm.is_some(), "{}", initial.render());
        hide_thread_guards(true);
        forget_reads(forget);
        let out = reach(&store, 2, "\"b\"", true);
        forget_reads(&[]);
        hide_thread_guards(false);
        out
    };
    let warm = edited(&[]);
    assert!(warm.wasm.is_some(), "{}", warm.render());
    assert!(warm.counters.effects_scanned > 1);
    assert!(warm.counters.effects_verified > 0);
    assert_eq!(warm.counters.effects_verified, warm.counters.effects_reused);
    hide_thread_guards(true);
    let cold = reach(&MemoryStore::default(), 2, "\"b\"", true);
    hide_thread_guards(false);
    assert!(warm.wasm == cold.wasm, "stale effects changed the module");
    let stale = edited(&[ReadKind::ThreadGuard]);
    assert!(stale.wasm.is_none());
    assert!(
        stale.render().contains("stored reachability effects"),
        "{}",
        stale.render()
    );
}
