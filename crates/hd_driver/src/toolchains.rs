//! What the keys of a run's entries hold of the compiler.
//!
//! The rule: a key leaves out a stage only where all that the entry took from
//! it is in the key by its content. The stages run one after another, and each
//! reads what those before it made, so an entry has the toolchain key of the
//! stage that made it and of all before it, and an edit of a stage keeps what
//! those before it made. The keys, and the kinds of entry that have them:
//!
//! | Key | Kinds | Made by | What the entry's own key holds of the stages before |
//! | --- | --- | --- | --- |
//! | `front` | `parse`, `check`, `lint`, `uses`, `graph`, `depfiles` | `front` | nothing is before; `driver` says what is asked |
//! | `bodies` | `owned`, `effects` | `opt` | the hash of the checked body; std's declarations by name alone, so `front` |
//! | | `decls` | `opt` | the hash of the modules' items |
//! | | `deep` | `opt` | the row itself |
//! | | `collected` | `opt` | a hash of each answer that it had, checked at each use |
//! | `program` | `unit`, `linked` | `code` | the hash of each instance; what `opt` found of std by name alone, so `opt` |
//! | | `link` | `code` | the hash of each module outside std, and none of std's |
//!
//! - `driver` is in each key: it decides which job a function is in and what
//!   each stage is asked.
//! - A stage's identity is the hash of its module's bytes. So an edit of a file
//!   that several stages have, such as `tir/wire.hd`, changes each of them, and
//!   an edit that gives the same module changes none. The forms that Rust reads
//!   have the layout's number too (`hd_cache::LAYOUT_VERSION`).
//! - `tir_view` stores nothing. `clpack` has the engine's own key
//!   (`hd_host::code_cache`), and nothing writes `iface`.
//!
//! rustc and GHC put one version of the whole compiler in every key. They serve
//! people who get a new compiler every few weeks. This one is edited all day,
//! and the first test after an edit of an ownership pass checked std again. A
//! released `hd` has all its stages from one build, so its keys change
//! together, as one would.
//!
//! The Rust part of `front` and `bodies` is the sources of this crate and of
//! what it depends on, the engine that runs the stages among them. That of
//! `program` is every crate's, since the command keeps what it makes of a
//! program under it.

use hd_base::{Hash128, WasmTarget};
use hd_cache::{EntryKind, toolchain_key};

use crate::selfhost::{self, Until};

/// The keys of the table above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Toolchains {
    pub front: Hash128,
    pub bodies: Hash128,
    pub program: Hash128,
}

impl Toolchains {
    /// Those of a run for `target` with `options`. The target's name is in those
    /// of the stages that lay out values. `front` reads one thing of a target,
    /// how wide `usize` is, and the few entries that this decides hold it in
    /// their own keys (`selfhost/src/graph/keys.hd`). So a build for one target
    /// takes the checks that `hd check` made for another. rustc puts the target
    /// triple in every crate's hash, so there `cargo check` and a build for
    /// another target check the program twice.
    ///
    /// cost: three hashes of a line, for each run.
    pub(crate) fn of(target: WasmTarget, options: &str) -> Toolchains {
        let key = |compiler: &str, target: &str| toolchain_key(compiler, target, options);
        Toolchains {
            front: key(&named(RUNS_STAGES, Until::Front), ""),
            bodies: key(&named(RUNS_STAGES, Until::Opt), target.name()),
            program: key(&compiler(), target.name()),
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

/// The standard compilation toolchain keys for `target` and `std_hash`.
#[must_use]
pub fn toolchains_for(target: WasmTarget, std_hash: Hash128) -> Toolchains {
    Toolchains::of(target, &format!("a1=bounded;std={:032x}", std_hash.0))
}
