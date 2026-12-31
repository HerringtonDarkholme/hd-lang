//! What the keys of a run's entries hold of the compiler.
//!
//! The stages run one after another, and each reads what those before it made:
//!
//! | Entries | Made by |
//! | --- | --- |
//! | parses, interfaces, checks, records of a source set | `driver`, `front` |
//! | bodies after the ownership passes, their effects and declarations, collections | the same and `opt` |
//! | units, what a link keeps, programs | the same and `code`: the whole compiler |
//!
//! So an entry's key names the stages of its row, and an edit of a stage keeps
//! what the stages before it made. A key never leaves out a stage whose answer
//! it does not hold by its content: a body reads std's declarations by their
//! names alone, so its key holds the stage that checked std.
//!
//! rustc and GHC put one version of the whole compiler in every key. They serve
//! people who get a new compiler every few weeks. This one is edited all day,
//! and the test after an edit of an ownership pass spent most of its time on
//! checking std again. A released `hd` has all its stages from one build, so
//! its keys change together, as one would.
//!
//! The Rust part is the same in each row but the last. The first two hold the
//! sources of this crate and of what it depends on, the engine that runs the
//! stages among them. A program's key holds every crate's, since the command
//! keeps what it makes of a program under it.

use hd_base::{Hash128, WasmTarget};
use hd_cache::{EntryKind, toolchain_key};

use crate::selfhost::{self, Until};

/// The toolchain key of each row of the table above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Toolchains {
    pub(crate) front: Hash128,
    pub(crate) bodies: Hash128,
    pub(crate) program: Hash128,
}

impl Toolchains {
    /// Those of a run for Wasm target `target` with `options`. The target's
    /// name is in each, as rustc puts the target triple in every crate's hash,
    /// so no stage's output is shared between targets.
    ///
    /// cost: three hashes of a line, for each run.
    pub(crate) fn of(target: WasmTarget, options: &str) -> Toolchains {
        let key = |compiler: &str| toolchain_key(compiler, target.name(), options);
        let runs = |until| key(&named(RUNS_STAGES, until));
        Toolchains {
            front: runs(Until::Front),
            bodies: runs(Until::Opt),
            program: key(&compiler()),
        }
    }

    /// The one that the entries of `kind` are made under, which their headers
    /// repeat.
    pub(crate) fn makes(&self, kind: EntryKind) -> Hash128 {
        match kind {
            EntryKind::Iface
            | EntryKind::Check
            | EntryKind::Graph
            | EntryKind::Depfiles
            | EntryKind::Parse
            | EntryKind::Lint
            | EntryKind::Uses => self.front,
            EntryKind::Owned
            | EntryKind::Decls
            | EntryKind::Effects
            | EntryKind::Deep
            | EntryKind::Collected => self.bodies,
            EntryKind::Unit | EntryKind::Linked | EntryKind::Link | EntryKind::Clpack => {
                self.program
            }
        }
    }

    /// The same key for all, for a test of the host alone.
    #[cfg(feature = "testing")]
    pub(crate) fn one(key: Hash128) -> Toolchains {
        Toolchains {
            front: key,
            bodies: key,
            program: key,
        }
    }

    pub(crate) fn all(&self) -> [Hash128; 3] {
        [self.front, self.bodies, self.program]
    }
}

/// `build.rs`'s hash of the sources of this crate and of the crates it depends
/// on, with the workspace's lockfile and the build's configuration.
const RUNS_STAGES: &str = concat!("hd 0 ", env!("HD_STAGES_BUILD_ID"));

/// The same hash of the sources of every compiler crate.
const WHOLE: &str = concat!("hd 0 ", env!("HD_BUILD_ID"));

fn named(rust: &str, until: Until) -> String {
    let mut name = rust.to_owned();
    if let Some(stages) = selfhost::identity(until) {
        name.push(' ');
        name.push_str(stages);
    }
    #[cfg(feature = "testing")]
    if let Some(edited) = crate::testing::edited_stage()
        && edited as usize <= until as usize
    {
        name += [" front edited", " opt edited", " code edited"][edited as usize];
    }
    name
}

/// What names this compiler among those that share a cache: its version, and
/// the stages that are written in hd.
#[must_use]
pub fn compiler() -> String {
    named(WHOLE, Until::Code)
}
