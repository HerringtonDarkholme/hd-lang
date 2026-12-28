//! What the program `hd` says of the packages that it loaded
//! (`selfhost/src/deps/program.hd`). The packages stage gives the same.

use std::path::PathBuf;

use crate::{Grant, HostDeclarations};
use serde::Deserialize;

/// The packages that a command works on, and what they reach
/// (`selfhost/src/deps/program.hd`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Loaded {
    pub files: Vec<Files>,
    /// The program of each directory, in the order given.
    pub programs: Vec<Result<Program, String>>,
}

/// A package's files, which each program that reaches it shares.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Files {
    pub directory: PathBuf,
    pub name: String,
    /// The source root on disk, whose files are listed under `src/`.
    pub source_directory: String,
    pub files: Vec<String>,
}

/// A package that a command works on.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Program {
    /// Its files, by their place in [`Loaded::files`].
    pub files: usize,
    /// The modules of its executables below the source root.
    pub entries: Vec<String>,
    /// Each requirement's key, and its package: 0 for this one, and `i + 1`
    /// for `dependencies[i]`.
    pub requires: Vec<(String, u16)>,
    pub dev_requires: Vec<(String, u16)>,
    pub dependencies: Vec<Dependency>,
    /// This one and then each dependency.
    pub host_packages: Vec<HostPackage>,
    pub capabilities: Vec<(String, Grant)>,
    pub dev_capabilities: Vec<(String, Grant)>,
    /// `[build] target`, as written.
    pub target: Option<String>,
}

/// A package that a program reaches.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Dependency {
    /// Its library's files, by their place in [`Loaded::files`].
    pub files: usize,
    pub identity: String,
    pub fetched: bool,
    pub requires: Vec<(String, u16)>,
}

/// What a package of a program says of the host traits it declares.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HostPackage {
    pub identity: String,
    pub versioned_source: Option<String>,
    pub declarations: Option<HostDeclarations>,
    pub manifest: String,
}
