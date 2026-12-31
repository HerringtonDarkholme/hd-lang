//! The store that the builds of a suite of cases share, and what a later run
//! of a few cases finds of an earlier one ([`Entries::keep`]).
//!
//! Checking std is most of what a run of one case does. So a run that names its
//! cases starts from what the last ones stored, as a second `hd check` does. A
//! run of a whole suite starts empty, so CI makes every entry again.

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock, Weak};

use hd_base::Hash128;
use hd_cache::packed::{self, Running, Settings};
use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_project::SourceSet as _;

use crate::SingleFlight;

/// The store of a suite, whose threads start together on a cold std. So their
/// builds share their misses of the kinds that a build writes soon after it
/// misses them: one makes such an entry while the others wait for it. A
/// `depfiles` entry is written when its build ends, so it stays out.
pub type SuiteStore = SingleFlight<Entries>;

/// A suite's store, empty.
#[must_use]
pub fn suite_store() -> SuiteStore {
    SingleFlight::new(
        Entries::default(),
        &[
            EntryKind::Check,
            EntryKind::Graph,
            EntryKind::Parse,
            EntryKind::Link,
        ],
    )
}

/// Whether a run that names its cases keeps what it makes: CI starts from
/// nothing.
#[must_use]
pub fn may_keep() -> bool {
    std::env::var_os("CI").is_none()
}

/// The kinds of entry that no later run finds: what a link makes of a whole
/// program. So each run links its programs, whatever it found of their parts.
const OF_A_PROGRAM: [EntryKind; 3] = [EntryKind::Link, EntryKind::Linked, EntryKind::Collected];

/// The entries of a suite in memory, over those of earlier runs while a run
/// [keeps](Self::keep) its own.
#[derive(Default)]
pub struct Entries {
    memory: MemoryStore,
    kept: RwLock<Weak<packed::Store>>,
}

impl Entries {
    /// Until what it gives drops, reads what earlier runs kept and keeps what
    /// this one adds, in `target/tests-kept`.
    ///
    /// The store is the one `hd` has (`hd_cache::packed`), so runs beside each
    /// other share it, and a run finds an entry only by its key. A key holds
    /// the compiler up to the stage that made the entry (`toolchains.rs` of
    /// `hd_driver`): the sources of its crates, its stages and std; then the
    /// package, the module's text and the settings of the build. The engine that runs the stages is in no key, as the results
    /// are the same on each, unless an edit of it breaks a stage. So
    /// each engine has a folder ([`Embedded::engine`]).
    ///
    /// [`Embedded::engine`]: hd_stages::testing::Embedded
    ///
    /// cost: a run reads what its cases ask for, and writes what it made. The
    /// store lets go of the entries of all but the last two builds of a test
    /// binary.
    #[must_use]
    pub fn keep(&self) -> Arc<packed::Store> {
        let engine = hd_driver::selfhost::embedded().engine;
        let root = folder(Path::new(crate::kept::FOLDER), engine);
        self.keep_in(&root, hd_driver::build_identity())
    }

    /// As [`Self::keep`], in `root`, for the compiler `build`.
    fn keep_in(&self, root: &Path, build: Hash128) -> Arc<packed::Store> {
        let mut kept = self.kept.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = kept.upgrade() {
            return open;
        }
        let binary = std::env::current_exe().unwrap_or_default();
        let binary = binary.to_string_lossy().into_owned();
        let open = Arc::new(packed::Store::new(Settings {
            root: root.to_owned(),
            cap: "1G".to_owned(),
            record: Some(hd_base::hash128(binary.as_bytes())),
            maker: Some((binary, build)),
            files: 64,
            start,
            valid: || !crate::std_library().has_read_errors(),
            warn: |root, why| eprintln!("{} keeps nothing: {why}", root.display()),
            // What it holds can be made again.
            collect: |root| drop(std::fs::remove_dir_all(root)),
        }));
        *kept = Arc::downgrade(&open);
        open
    }

    fn kept(&self) -> Option<Arc<packed::Store>> {
        let kept = self.kept.read().unwrap_or_else(PoisonError::into_inner);
        kept.upgrade()
    }
}

fn start() -> Result<Running, String> {
    let stages = &hd_driver::selfhost::embedded().runner;
    let stage = stages.tool(hd_stages::Program::Cache)?;
    Ok(hd_stages::answering(stage))
}

/// The folder below `all` of the runs whose stages run on `engine`. The first
/// run on another engine removes that of the one before.
///
/// cost: one look at the folder, and one listing of a few files when it is new.
fn folder(all: &Path, engine: Hash128) -> PathBuf {
    let own = all.join(format!("suites-{:032x}", engine.0));
    if !own.is_dir() {
        // cost: one listing of a few files, only when the engine is a new one.
        for old in std::fs::read_dir(all).into_iter().flatten().flatten() {
            if old.file_name().to_string_lossy().starts_with("suites-") && old.path() != own {
                let _ = std::fs::remove_dir_all(old.path());
            }
        }
    }
    own
}

impl CacheStore for Entries {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        if let Some(found) = self.memory.get(kind, key) {
            return Some(found);
        }
        if OF_A_PROGRAM.contains(&kind) {
            return None;
        }
        let found = self.kept()?.get(kind, key)?;
        self.memory.put(kind, key, &found);
        Some(found)
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        self.memory.put(kind, key, bytes);
        if !OF_A_PROGRAM.contains(&kind)
            && let Some(kept) = self.kept()
        {
            kept.put(kind, key, bytes);
        }
    }
    fn touch(&self, _: EntryKind, _: &Hash128) {}
    fn abandon(&self, kind: EntryKind, key: &Hash128) {
        if !OF_A_PROGRAM.contains(&kind)
            && let Some(kept) = self.kept()
        {
            kept.abandon(kind, key);
        }
    }
    fn runs(&self, toolchains: &[Hash128]) {
        if let Some(kept) = self.kept() {
            kept.runs(toolchains);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Entries, folder, suite_store};
    use crate::{Scratch, std_library, std_sources};
    use hd_base::Hash128;
    use hd_cache::packed::Store;
    use hd_driver::testing::{KeyedStage, edit_stage};
    use hd_driver::{Goal, Host, Output, StandardLibrary};
    use std::sync::Arc;

    fn scratch(name: &str) -> Scratch {
        let target = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/suite-tests");
        Scratch::new(target, name)
    }

    /// The build of a program in a run of its own, as in a process of its own.
    fn run(std: &StandardLibrary, kept: &Scratch, printed: &str) -> Output {
        run_by(std.hash, std, kept, printed)
    }

    /// The same by the compiler `build`.
    fn run_by(build: Hash128, std: &StandardLibrary, kept: &Scratch, printed: &str) -> Output {
        let store = suite_store();
        let _kept = store.inner().keep_in(&kept.join("store"), build);
        let mut sources = hd_project::MemorySources::default();
        let main = format!("pub fn main() -> void $ Console:\n    println(\"{printed}\")\n");
        sources.insert("main.hd", &main);
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let out = hd_driver::build(&Host::serial(std, &sources, &store.run()), "app", &goal);
        assert!(out.diags.is_empty(), "{}", out.render());
        out
    }

    /// A later run checks no module again and takes the bodies from the store,
    /// and still links its program. Another program checks its own module. One
    /// with another std finds nothing of it, though the module that it uses
    /// reads the same: a check's key holds the hash of all of std, as it does
    /// the compiler's.
    #[test]
    fn a_later_run_finds_std_until_std_changes() {
        let kept = scratch("a_later_run_finds_std");
        let first = run(std_library(), &kept, "one");
        assert!(first.counters.modules_checked.len() > 50);

        let again = run(std_library(), &kept, "one");
        assert_eq!(again.wasm, first.wasm);
        assert!(again.counters.modules_checked.is_empty());
        assert!(again.counters.bodies_owned.is_empty());
        assert_eq!(again.counters.hit("link"), 0);
        assert!(again.counters.units_emitted.is_empty());

        let other = run(std_library(), &kept, "two");
        assert_eq!(other.counters.modules_checked, ["app.main"]);
        assert!(other.wasm.is_some() && other.wasm != first.wasm);

        let mut edited = std_sources();
        let file = "num.hd";
        let text = hd_project::SourceSet::text(&edited, file).expect("std's module");
        edited.insert(file, &format!("{text}\nfn added() -> i32: 1\n"));
        let edited = StandardLibrary::new(Arc::new(edited), Hash128(1));
        let changed = run(&edited, &kept, "one");
        assert_eq!(
            changed.counters.modules_checked,
            first.counters.modules_checked
        );
        assert_eq!(changed.counters.hit("check"), 0);
        assert_eq!(changed.counters.hit("owned"), 0);
        // It leaves the entries of the std before.
        let back = run(std_library(), &kept, "one");
        assert!(back.counters.modules_checked.is_empty());
    }

    /// The first run after an edit of the optimizer or the emitter checks no
    /// module, in each build of the compiler after the one that checked them:
    /// the store lets go of a replaced build's entries, and these are the new
    /// one's too. After an edit of the front stage it checks them all.
    #[test]
    fn a_run_after_an_edit_of_a_later_stage_checks_nothing() {
        let kept = scratch("a_run_after_an_edit_of_a_later_stage");
        let by = |build, stage| {
            edit_stage(stage);
            let out = run_by(Hash128(build), std_library(), &kept, "one");
            edit_stage(None);
            (
                out.counters.modules_checked.len(),
                out.counters.bodies_owned.len(),
            )
        };
        let (modules, bodies) = by(1, None);
        assert!(modules > 50 && bodies > 10);
        assert_eq!(by(2, Some(KeyedStage::Opt)), (0, bodies));
        assert_eq!(by(3, Some(KeyedStage::Code)), (0, 0));
        assert_eq!(by(4, Some(KeyedStage::Opt)), (0, 0));
        assert_eq!(by(5, Some(KeyedStage::Front)), (modules, bodies));
    }

    /// An engine that is built again has a folder of its own, so a broken one
    /// takes nothing that the last one made, and hides nothing.
    #[test]
    fn another_engine_finds_nothing() {
        let all = scratch("another_engine");
        let one = folder(&all, Hash128(1));
        std::fs::create_dir_all(one.join("pack-v3")).expect("a folder");
        assert_eq!(folder(&all, Hash128(1)), one);
        assert!(one.is_dir());
        let two = folder(&all, Hash128(2));
        assert!(two != one && !one.exists());
    }

    /// Two suites of a process share a store until the last of them ends.
    #[test]
    fn a_store_stays_open_while_a_suite_uses_it() {
        let kept = scratch("a_store_stays_open");
        let entries = Entries::default();
        let keep = || entries.keep_in(&kept.join("store"), Hash128(1));
        let (one, two): (Arc<Store>, Arc<Store>) = (keep(), keep());
        assert!(Arc::ptr_eq(&one, &two));
        drop(one);
        assert!(entries.kept().is_some());
        drop(two);
        assert!(entries.kept().is_none());
    }
}
