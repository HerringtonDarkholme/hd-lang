//! `HeaderCheck(F)` asks its goals through the solver (`docs/compiler/type-checking.md` (trait solver)
//! §1.1, §3.7; `docs/compiler/resolution.md` §4.10.1): a supertrait that
//! holds through a bounded blanket impl, one whose blanket impl's bound
//! fails, and answers that depend on the unit's closure (§3.2).

use hd_cache::CacheStore;
use hd_driver::sched::SerialOrder;
use hd_driver::{Executor, Goal, Host, build};
use hd_project::MemorySources;

/// The rendered diagnostics of one analysis, the lines of `file` only.
fn analyze(files: &[(&str, &str)], executor: Executor, file: &str) -> Vec<String> {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    crate::add_facades(&mut src);
    let store = hd_testkit::warm_std_store();
    let host = Host {
        executor,
        ..hd_testkit::serial_host(&src, &store)
    };
    build(&host, "app", &Goal::Analyze)
        .render()
        .lines()
        .filter(|l| l.contains(&format!(" {file}:")))
        .map(str::to_owned)
        .collect()
}

const LIB: &str = include_str!("programs/header_goals/lib.hd");

/// Owns `Product`, and so `impl Pick[Product] for Receiver` through the
/// trait argument and `impl Tag for Product` through the target.
const PROD: &str = include_str!("programs/header_goals/prod.hd");

/// Sees `prod`: both impls answer its header goals.
const WITH: &str = include_str!("programs/header_goals/with.hd");

/// Does not see `prod`, and `string: Tag` fails in every closure.
const WITHOUT: &str = include_str!("programs/header_goals/without.hd");

#[test]
fn header_answers_follow_the_unit_closure_on_any_executor() {
    let files = [
        ("lib/defs.hd", LIB),
        ("prod/defs.hd", PROD),
        ("with/main.hd", WITH),
        ("without/main.hd", WITHOUT),
    ];
    let reference = Executor::Serial(SerialOrder::Priority);
    let with = analyze(&files, reference, "with/main.hd");
    assert!(with.is_empty(), "{with:#?}");
    let without = analyze(&files, reference, "without/main.hd");
    assert_eq!(without.len(), 1, "{without:#?}");
    assert!(
        without[0].contains("unsatisfied-trait-bound: string does not implement Tag"),
        "{without:#?}"
    );
    for executor in [
        Executor::Serial(SerialOrder::Fifo),
        Executor::Serial(SerialOrder::Shuffled(5)),
        Executor::Pool(4),
    ] {
        assert_eq!(
            analyze(&files, executor, "with/main.hd"),
            with,
            "{executor:?}"
        );
        assert_eq!(
            analyze(&files, executor, "without/main.hd"),
            without,
            "{executor:?}"
        );
    }
}

/// One analysis over a shared store: the file's lines and how many
/// units' header findings it computed instead of reading their rows.
fn analyze_in(store: &dyn CacheStore, files: &[(&str, &str)], file: &str) -> (Vec<String>, usize) {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    crate::add_facades(&mut src);
    let host = hd_testkit::serial_host(&src, store);
    let out = build(&host, "app", &Goal::Analyze);
    let lines = out
        .render()
        .lines()
        .filter(|l| l.contains(&format!(" {file}:")))
        .map(str::to_owned)
        .collect();
    let computed = out.counters.parts_computed.get("HeaderCheck");
    (lines, computed.copied().unwrap_or(0))
}

#[test]
fn a_dependency_impl_head_edit_invalidates_the_cached_header_findings() {
    let store = hd_testkit::warm_std_store();
    let files = [
        ("lib/defs.hd", LIB),
        ("prod/defs.hd", PROD),
        ("with/main.hd", WITH),
        ("without/main.hd", WITHOUT),
    ];
    let (cold, computed) = analyze_in(&store, &files, "with/main.hd");
    assert!(cold.is_empty(), "{cold:#?}");
    assert!(computed >= 4, "every unit's findings computed: {computed}");
    let (warm, computed) = analyze_in(&store, &files, "with/main.hd");
    assert_eq!(warm, cold);
    assert_eq!(computed, 0, "every unit's findings hit");
    // `prod` no longer owns `Pick[Product] for Receiver`: its impl head
    // changes, and so does the answer for `with`.
    let edited = PROD.replace(
        "impl Pick[Product] for Receiver",
        "impl Pick[i32] for Receiver",
    );
    let edited = edited.replace(
        "-> Product:\n        Product { id: self.n }",
        "-> i32:\n        self.n",
    );
    let files = [
        ("lib/defs.hd", LIB),
        ("prod/defs.hd", edited.as_str()),
        ("with/main.hd", WITH),
        ("without/main.hd", WITHOUT),
    ];
    let (after, _) = analyze_in(&store, &files, "with/main.hd");
    let (fresh, _) = analyze_in(&hd_testkit::warm_std_store(), &files, "with/main.hd");
    assert_eq!(after, fresh, "warm and fresh agree");
    assert_eq!(after.len(), 1, "{after:#?}");
    assert!(after[0].contains("unsatisfied-trait-bound"), "{after:#?}");
}

#[test]
fn a_comment_edit_keeps_the_cached_findings_and_moves_their_positions() {
    let store = hd_testkit::warm_std_store();
    let files = [("lib/defs.hd", LIB), ("without/main.hd", WITHOUT)];
    let (cold, _) = analyze_in(&store, &files, "without/main.hd");
    assert_eq!(cold.len(), 1, "{cold:#?}");
    let (warm, computed) = analyze_in(&store, &files, "without/main.hd");
    assert_eq!(warm, cold);
    assert_eq!(computed, 0);
    let commented = format!("# note\n{WITHOUT}");
    let files = [
        ("lib/defs.hd", LIB),
        ("without/main.hd", commented.as_str()),
    ];
    let (after, computed) = analyze_in(&store, &files, "without/main.hd");
    let (fresh, _) = analyze_in(&hd_testkit::warm_std_store(), &files, "without/main.hd");
    assert_eq!(after, fresh, "the position follows the edit");
    assert_ne!(after, cold, "the finding moved down a line");
    assert_eq!(computed, 0, "the interface key ignores comments");
}

/// A module that does not parse is checked with its broken items left
/// out, and its entries are neither read nor stored, so a warm run
/// reports what a clean one does (#310, `grammar.recovery.item`): a
/// broken `second` hides its header finding, and a broken line beside it
/// does not.
#[test]
fn a_parse_error_hides_only_its_own_items_cached_header_findings() {
    let store = hd_testkit::warm_std_store();
    let files = [("lib/defs.hd", LIB), ("without/main.hd", WITHOUT)];
    let (cold, _) = analyze_in(&store, &files, "without/main.hd");
    assert_eq!(cold.len(), 1, "{cold:#?}");
    for (broken, codes) in [
        (
            WITHOUT.replace("    1\n", "    1 +\n"),
            &["syntax-error"][..],
        ),
        (
            format!("// note\n{WITHOUT}"),
            &["syntax-error", "unsatisfied-trait-bound"][..],
        ),
    ] {
        let files = [("lib/defs.hd", LIB), ("without/main.hd", broken.as_str())];
        let (warm, _) = analyze_in(&store, &files, "without/main.hd");
        let (fresh, _) = analyze_in(&hd_testkit::warm_std_store(), &files, "without/main.hd");
        assert_eq!(warm, fresh, "{broken:?}");
        assert_eq!(warm.len(), codes.len(), "{warm:#?}");
        for (d, code) in warm.iter().zip(codes) {
            assert!(d.contains(code), "{warm:#?}");
            // At its declaration, not the file's start.
            assert!(!d.contains(":0..0:"), "{warm:#?}");
        }
    }
}
