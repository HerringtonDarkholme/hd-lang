//! What each kind of entry is keyed by, one stage changed at a time
//! (`src/toolchains.rs`).

use std::collections::{BTreeMap, BTreeSet};

use hd_base::Hash128;
use hd_cache::{EntryKind, MemoryStore};
use hd_driver::testing::{KeyedStage, edit_stage};
use hd_driver::{
    BuildProfile, CacheVerification, Goal, OptLevel, Output, Packages, build_packages,
};
use hd_project::MemorySources;
use hd_testkit::OverlayStore;

type Keys = BTreeMap<EntryKind, BTreeSet<Hash128>>;

/// Two modules, with a generic body that a caller's unit inlines, and std's
/// maps and text.
const FILES: [(&str, &str); 2] = [
    (
        "counts.hd",
        "pub fn add[K < Hash & Eq](counts: &mut Map[K, i64], key: K) -> void:
    *counts.get_or_insert(key, 0) += 1
",
    ),
    (
        "main.hd",
        "use pkg.counts.add

type Four[T] = List[List[List[List[T]]]]

fn deep(rows: &Four[Four[Four[i64]]]) -> usize:
    rows.len()

pub fn main() -> void $ Console:
    println(\"${deep(&[])}\")
    let mut words: Map[string, i64] = {}
    for word in \"a b a\".split(\" \"):
        add(&mut words, word)
    println(\"${words.len()}\")
",
    ),
];

/// Builds [`FILES`] over `store` with a compiler whose stage `edited` is of
/// another build, and gives the keys of the entries that the build wrote.
fn built(store: &OverlayStore<'_>, level: OptLevel, edited: Option<KeyedStage>) -> (Output, Keys) {
    let mut sources = MemorySources::default();
    for (path, text) in FILES {
        sources.insert(path, text);
    }
    let packages = Packages {
        level,
        build_profile: match level {
            OptLevel::Optimized => BuildProfile::Release,
            OptLevel::Dev => BuildProfile::Checked,
        },
        // The audit of a hit makes it again, which this counts as work.
        cache_verification: CacheVerification::TrustValidated,
        ..Packages::default()
    };
    let goal = Goal::Program {
        entry: "main".into(),
    };
    edit_stage(edited);
    let out = build_packages(
        &hd_testkit::serial_host(&sources, store),
        "demo",
        &packages,
        &goal,
    );
    edit_stage(None);
    assert!(out.diags.is_empty(), "{}", out.render());
    let mut wrote = Keys::new();
    for (kind, key) in store.memory().drain_new() {
        wrote.entry(kind).or_default().insert(key);
    }
    (out, wrote)
}

/// The kinds that a stage and those after it make, in the order of the stages.
const MADE: [(KeyedStage, &[EntryKind]); 3] = [
    (
        KeyedStage::Front,
        &[
            EntryKind::Iface,
            EntryKind::Check,
            EntryKind::Graph,
            EntryKind::Depfiles,
            EntryKind::Parse,
            EntryKind::Lint,
            EntryKind::Uses,
        ],
    ),
    (
        KeyedStage::Opt,
        &[
            EntryKind::Owned,
            EntryKind::Decls,
            EntryKind::Effects,
            EntryKind::Deep,
            EntryKind::Collected,
        ],
    ),
    (
        KeyedStage::Code,
        &[
            EntryKind::Unit,
            EntryKind::Linked,
            EntryKind::Link,
            EntryKind::Clpack,
        ],
    ),
];

/// An edit of a stage makes again, under other keys, all that this stage and
/// those after it made, and nothing of the stages before it. An entry that it
/// wrote under an old key would be one whose key misses the stage.
///
/// cost: five builds of a small program at each of two levels, three of which
/// make all or most of it.
#[test]
fn an_edit_of_a_stage_keeps_what_the_stages_before_it_made() {
    let mut seen = BTreeSet::new();
    for level in OptLevel::ALL {
        let empty = MemoryStore::default();
        let store = OverlayStore::new(&empty);
        let (cold, first) = built(&store, level, None);
        seen.extend(first.keys().copied());
        let (again, none) = built(&store, level, None);
        assert_eq!(none, Keys::new(), "{level:?}: nothing changed");
        assert!(again.wasm == cold.wasm, "{level:?}: another program");
        for (at, (stage, _)) in MADE.iter().enumerate() {
            let what = format!("{level:?}, {stage:?} edited");
            // Each edit is of the first compiler.
            let (out, wrote) = built(&OverlayStore::new(&store), level, Some(*stage));
            assert!(out.wasm == cold.wasm, "{what}: another program");
            for (of, kinds) in MADE.iter().enumerate() {
                for kind in kinds.1 {
                    let old = first.get(kind).map_or(0, BTreeSet::len);
                    let new = wrote.get(kind).map_or(0, BTreeSet::len);
                    assert_eq!(new, if of < at { 0 } else { old }, "{what}: {kind:?}");
                    // A deep type's row is keyed by its content; its header
                    // tells who wrote it.
                    if *kind == EntryKind::Deep {
                        continue;
                    }
                    if let (Some(old), Some(new)) = (first.get(kind), wrote.get(kind)) {
                        assert!(old.is_disjoint(new), "{what}: {kind:?} keeps a key");
                    }
                }
            }
            let checked = out.counters.modules_checked.len();
            let owned = out.counters.bodies_owned.len();
            let all = &cold.counters;
            let want = match stage {
                KeyedStage::Front => (all.modules_checked.len(), all.bodies_owned.len()),
                KeyedStage::Opt => (0, all.bodies_owned.len()),
                KeyedStage::Code => (0, 0),
            };
            assert_eq!(
                (checked, owned),
                want,
                "{what}: modules checked, bodies owned"
            );
        }
    }
    // A run without a query or lints writes no `Uses` and no `Lint`, whose keys
    // are made of the module's `Check` key. The engine keys `Clpack`, and
    // nothing writes `Iface`.
    let unseen = [
        EntryKind::Iface,
        EntryKind::Clpack,
        EntryKind::Lint,
        EntryKind::Uses,
    ];
    let mut kinds: BTreeSet<EntryKind> = EntryKind::ALL.into();
    kinds.retain(|kind| !unseen.contains(kind));
    assert_eq!(seen, kinds, "the program no longer makes each kind");
}

/// Each kind stands in one row of [`MADE`], so a new one gets its row here too.
#[test]
fn every_kind_has_its_stage() {
    let rows: Vec<EntryKind> = MADE.iter().flat_map(|(_, kinds)| *kinds).copied().collect();
    assert_eq!(rows.len(), EntryKind::ALL.len());
    let rows: BTreeSet<EntryKind> = rows.into_iter().collect();
    assert_eq!(rows, EntryKind::ALL.into());
}
