#![forbid(unsafe_code)]
//! `hd_project`: the `SourceSet` trait, sources in memory, and std on disk or in
//! a bundle (`docs/compiler/design-overview.md` §2.1). hd finds a build's
//! modules and units in them (`selfhost/src/modules`).
//!
//! No file system access here (§2.2 rule 3): sources come through
//! `SourceSet`, which the CLI implements over the disk and `hd_web` over JS.

pub mod deps;
mod overlay;
pub mod std_bundle;

use std::collections::BTreeMap;
use std::sync::Arc;

use hd_base::Hash128;

pub use overlay::Overlay;

/// One file of a source set: its package-relative path with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEntry {
    pub path: String,
    /// The hash of its bytes ([`content_stamp`],
    /// `crates/hd_cache/DESIGN.md` §5.5): what the driver recorded of a file
    /// with this stamp holds, so it does not read the file.
    pub stamp: Hash128,
}

/// Where sources come from (§2.2 rule 3).
pub trait SourceSet: Sync {
    /// A requested source failed to load or attest its identity. This is a
    /// monotone, constant-time flag; consumers must stop dependent work.
    fn has_read_errors(&self) -> bool {
        false
    }
    /// The first failed load, retained by the provider. Only called after
    /// `has_read_errors`, once per run when reporting the failure.
    fn read_error(&self) -> Option<String> {
        None
    }
    /// Every `.hd` file of the package, sorted by path bytes.
    fn list(&self) -> Vec<SourceEntry>;
    fn read(&self, path: &str) -> Option<Arc<[u8]>>;
    /// Build-generated file facts for immutable source distributions.
    fn precomputed_skim(&self, _path: &str) -> Option<&[u8]> {
        None
    }
    /// UTF-8 text, cached by source providers that already own decoded text.
    fn text(&self, path: &str) -> Option<Arc<str>> {
        self.read(path)
            .map(|bytes| Arc::from(String::from_utf8_lossy(&bytes).as_ref()))
    }
    /// The name of this set across runs, which the driver keeps the set's
    /// last-run record under (`crates/hd_cache/DESIGN.md` §5.5): its
    /// files' stamps and skims. `None` keeps no record, so every run reads
    /// every file.
    fn identity(&self) -> Option<Hash128> {
        None
    }
    /// Whether this listing is part of its identity's files, as one test
    /// program's: the record then keeps the files it does not list,
    /// instead of taking them for deleted.
    fn partial(&self) -> bool {
        false
    }
}

/// The stamp of a file whose bytes are known: their hash. A set that holds
/// its files' bytes in memory hashes each file once, when it is added.
#[must_use]
pub fn content_stamp(bytes: &[u8]) -> Hash128 {
    let mut h = hd_base::StableHasher::new("source-content-stamp");
    h.bytes(bytes);
    h.finish()
}

/// An in-memory source set: tests, the playground, the REPL. Each file's
/// stamp is its content's hash, taken when it is added.
#[derive(Default, Clone)]
pub struct MemorySources {
    files: BTreeMap<String, (Arc<[u8]>, Hash128)>,
    identity: Option<Hash128>,
}

impl MemorySources {
    /// An empty set that the driver keeps a last-run record of under
    /// `name` (`SourceSet::identity`), as a long-lived editor or test
    /// session holds one set across runs.
    #[must_use]
    pub fn named(name: &str) -> Self {
        let mut h = hd_base::StableHasher::new("memory-sources");
        h.str(name);
        MemorySources {
            files: BTreeMap::new(),
            identity: Some(h.finish()),
        }
    }

    pub fn insert(&mut self, path: &str, text: &str) {
        let stamp = content_stamp(text.as_bytes());
        self.files
            .insert(path.to_owned(), (Arc::from(text.as_bytes()), stamp));
    }

    /// Keeps the files whose path `keep` accepts.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.files.retain(|p, _| keep(p));
    }
}

impl SourceSet for MemorySources {
    fn list(&self) -> Vec<SourceEntry> {
        self.files
            .iter()
            .map(|(p, (_, stamp))| SourceEntry {
                path: p.clone(),
                stamp: *stamp,
            })
            .collect()
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.files.get(path).map(|(b, _)| Arc::clone(b))
    }
    fn identity(&self) -> Option<Hash128> {
        self.identity
    }
}

/// The role a file plays (`crates/hd_cache/DESIGN.md` §5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Lib,
    Exe,
    Test,
    Task,
}

/// The synthetic file of a session's `n`th input, as diagnostics name it
/// (`repl#3:1:5`).
#[must_use]
pub fn repl_file(n: u32) -> String {
    format!("repl#{n}")
}

/// The role of a package-relative file: an entry, test code (a test
/// module or an integration test file), a task, or library code.
#[must_use]
pub fn role_of(file: &str) -> Role {
    if file == "src/main.hd" {
        Role::Exe
    } else if file.starts_with("tests/") {
        Role::Test
    } else if file.starts_with("tasks/") {
        Role::Task
    } else if file.ends_with("_test.hd") {
        Role::Test
    } else {
        Role::Lib
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The program `hd` hashes the files on a disk, and what is read here is
    /// compared with it: `selfhost/src/command/contents.hd` has the same pair.
    #[test]
    fn the_hash_of_a_file_is_the_one_that_hd_finds() {
        assert_eq!(
            content_stamp(b"contents"),
            Hash128(0x7871_e9eb_9c8a_0df7_24a3_4f6b_82b4_fa53)
        );
    }
}
