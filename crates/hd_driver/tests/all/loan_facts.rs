//! A link takes each instance's loan facts from the store while their
//! key and every program-wide answer they read are unchanged (#3342):
//! the instance's own input, whether each binding a place roots at is an
//! object, the payload types of each trait it receives through, and what
//! each callee's key resolves to. A warm build derives only the facts an
//! edit reaches, and its module is a cold build's. Each input has an edit
//! that changes it alone for one reader: left out
//! (`work::forget_loan_reads`), the warm build takes the reader's stale
//! facts, and a build that verifies its hits derives them again and fails,
//! as `object_cache` does for the objects.

use std::fmt::Write as _;

use hd_cache::CacheStore;
use hd_driver::{CacheVerification, Goal, Output, Packages, build_packages};
use hd_project::MemorySources;
use hd_wasm::work::{LoanRead, forget_loan_reads};

fn build(store: &dyn CacheStore, files: &[(&str, &str)], verify: bool) -> Output {
    let mut src = MemorySources::default();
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

/// `n` functions `f0` .. that `main` calls, none inlined, each taking
/// and writing a counted cell; `f0` adds `first`.
fn cells(n: usize, first: usize) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "use std.meta.inline");
    let _ = writeln!(s);
    let _ = writeln!(s, "struct Cell:");
    let _ = writeln!(s, "    n: i64");
    for i in 0..n {
        let add = if i == 0 { first } else { i };
        let _ = writeln!(s);
        let _ = writeln!(s, "@inline(.Never)");
        let _ = writeln!(s, "fn f{i}(c: *mut Cell) -> i64:");
        let _ = writeln!(s, "    c.n = c.n + {add}");
        let _ = writeln!(s, "    c.n");
    }
    let _ = writeln!(s);
    let _ = writeln!(s, "pub fn main() -> void $ Console:");
    let _ = writeln!(s, "    c := box(Cell {{ n: 0 }})");
    let _ = writeln!(s, "    let t: i64 = 0");
    for i in 0..n {
        let _ = writeln!(s, "    t = t + f{i}(c)");
    }
    let _ = writeln!(s, "    println(\"$t\")");
    s
}

/// #3342: a cold build derives every instance's loan facts; an edit to
/// `f0`'s body derives `f0`'s alone, at 8 and at 32 functions: its
/// caller's key holds `f0`'s key, not its body, and what the caller
/// reads of `f0` (its parameters) is unchanged. The warm module is a
/// cold build's, and a build that verifies its hits derives each
/// instance again and finds each stored entry the same.
#[test]
fn an_edit_derives_only_the_loan_facts_it_changes() {
    for n in [8, 32] {
        let store = hd_testkit::warm_std_store();
        let cold = build(&store, &[("main.hd", &cells(n, 100))], false);
        assert!(cold.wasm.is_some(), "{}", cold.render());
        assert_eq!(cold.counters.loans_reused, 0, "n = {n}");
        let after = cells(n, 200);
        let warm = build(&store, &[("main.hd", &after)], false);
        assert!(warm.wasm.is_some(), "{}", warm.render());
        assert_eq!(warm.counters.loans_derived, ["own/main/f0"], "n = {n}");
        assert_eq!(
            warm.counters.loans_reused + warm.counters.loans_derived.len(),
            cold.counters.loans_derived.len(),
            "n = {n}"
        );
        let fresh = build(&hd_testkit::warm_std_store(), &[("main.hd", &after)], false);
        assert!(
            warm.wasm == fresh.wasm,
            "n = {n}: not a cold build's module"
        );
        let checked = build(&store, &[("main.hd", &after)], true);
        assert!(checked.wasm == fresh.wasm, "n = {n}: {}", checked.render());
        assert_eq!(checked.counters.loans_reused, 0, "n = {n}");
    }
}

/// An edit and the instance whose loan facts it changes: `before` then
/// `after` as the program's one file, and the reader's item path.
struct Edit {
    before: &'static str,
    after: &'static str,
    reader: &'static str,
}

/// The edit that changes `read`'s input alone for its reader; `None`
/// where no edit changes it apart from another input.
fn edit(read: LoanRead) -> Option<Edit> {
    Some(match read {
        // `touch` starts writing its cell.
        LoanRead::Instance => Edit {
            before: include_str!("programs/loan_facts/instance_read.hd"),
            after: include_str!("programs/loan_facts/instance_write.hd"),
            reader: "own/main/touch",
        },
        // `bump` starts writing `ORIGIN`, which `peek` refers to: the
        // binding becomes an object, which `peek`'s reference crosses.
        LoanRead::Objects => Edit {
            before: include_str!("programs/loan_facts/object_read.hd"),
            after: include_str!("programs/loan_facts/object_write.hd"),
            reader: "own/main/peek",
        },
        // `main` converts a second type to `*mut dyn Bump`, which `poke`'s
        // receiver may then hold.
        LoanRead::DynTypes => Edit {
            before: include_str!("programs/loan_facts/dyn_one.hd"),
            after: include_str!("programs/loan_facts/dyn_two.hd"),
            reader: "own/main/poke",
        },
        // No edit changes what a callee's key resolves to apart from the
        // caller's own input: the call target names the key, which the
        // caller's base holds, and the callee's parameter types are its
        // declaration's, which the caller's base holds too.
        LoanRead::Callees => return None,
    })
}

/// Whether `out` derived the loan facts of instance `path`.
fn derived(out: &Output, path: &str) -> bool {
    out.counters.loans_derived.iter().any(|p| p == path)
}

/// The warm build after `e`, on a store its `before` filled.
fn warm(e: &Edit, verify: bool) -> Output {
    let store = hd_testkit::warm_std_store();
    let cold = build(&store, &[("main.hd", e.before)], verify);
    assert!(cold.wasm.is_some(), "{}", cold.render());
    build(&store, &[("main.hd", e.after)], verify)
}

#[test]
fn each_loan_read_left_out_reuses_stale_facts() {
    for read in LoanRead::ALL {
        let Some(e) = edit(read) else {
            continue;
        };
        forget_loan_reads(None);
        let out = warm(&e, false);
        assert!(out.wasm.is_some(), "{read:?}: {}", out.render());
        assert!(
            derived(&out, e.reader),
            "{read:?}: the edit does not derive {}'s facts again: {:?}",
            e.reader,
            out.counters.loans_derived
        );
        let cold = build(
            &hd_testkit::warm_std_store(),
            &[("main.hd", e.after)],
            false,
        );
        assert!(out.wasm == cold.wasm, "{read:?}: not a cold build's module");
        forget_loan_reads(Some(read));
        let stale = warm(&e, false);
        let checked = warm(&e, true);
        forget_loan_reads(None);
        assert!(
            !derived(&stale, e.reader),
            "{read:?}: left out, yet {}'s facts are derived again",
            e.reader
        );
        assert!(
            checked.wasm.is_none() && checked.render().contains("stored loan facts"),
            "{read:?}: left out, yet the checked build passes: {}",
            checked.render()
        );
    }
}
