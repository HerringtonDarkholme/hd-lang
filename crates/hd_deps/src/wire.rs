//! What the program `hd` says of the packages that it loaded
//! (`selfhost/src/deps`), and the jobs of the packages stage, whose answers
//! are the same (`selfhost/src/deps/serve.hd`).

use std::path::PathBuf;

use hd_diag::Code;
use hd_project::{Grant, HostDeclarations, HostPath, LintTable, Manifest};
use serde::{Deserialize, Deserializer};

#[cfg(feature = "testing")]
#[derive(serde::Serialize)]
pub(crate) enum Job<'a> {
    Manifest {
        text: &'a str,
        toolchain: &'a str,
    },
    Targets {
        start: &'a str,
        names: &'a [String],
    },
    File {
        path: &'a str,
        written: &'a str,
    },
    Load {
        directories: &'a [&'a str],
        toolchain: &'a str,
    },
}

/// What an `hd.toml` says, and which of its rules it breaks.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Read {
    pub manifest: Manifest,
    pub problems: Vec<ManifestProblem>,
    /// The one of them that is about the package's name.
    pub name_problem: Option<ManifestProblem>,
    /// The valid grants of `[capabilities]`.
    pub capabilities: Vec<(String, Grant)>,
    /// The valid grants of `[dev-capabilities]`.
    pub dev_capabilities: Vec<(String, Grant)>,
    /// The host path that `[package] repository` names, if it is one.
    pub repository: Option<HostPath>,
}

/// A rule a manifest breaks, and the 1-based line it is at.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ManifestProblem {
    #[serde(deserialize_with = "code")]
    pub code: Code,
    pub line: u32,
    pub message: String,
}

/// Why an `hd.toml` does not parse, at a 1-based line and column.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ManifestError {
    pub message: String,
    pub line: u32,
    pub column: u32,
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ManifestError {}

/// A member of a workspace.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Member {
    pub directory: PathBuf,
    /// Its directory below the workspace's, with `/`.
    pub shown: String,
}

/// The packages selection starts at, and the directory of their `hd.sum`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Start {
    pub sum_directory: PathBuf,
    pub members: Vec<PathBuf>,
}

/// What a command that starts in a directory works on.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Targets {
    /// The package of package mode (`cli.mode.package.nearest`), and where
    /// its selection starts.
    pub package: Option<PathBuf>,
    pub start: Option<Start>,
    /// The workspace at whose root the command starts
    /// (`cli.mode.workspace`).
    pub workspace: Option<PathBuf>,
    /// The members it works on: those that `-p` names, or in workspace mode
    /// every one.
    pub members: Option<Vec<Member>>,
}

/// A FILE that a command names.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FileIn {
    /// The package around it, and its path there as discovery lists it.
    pub package: Option<PathBuf>,
    pub listed: String,
    /// Whether it is a single-file program for `hd check` and `hd test`
    /// (`cli.file.check-test`, `cli.package.no-root`).
    pub alone: bool,
    /// What it is as a single-file program, or why a manifest that says so
    /// cannot be read.
    pub single: Result<Single, String>,
}

/// A FILE as a single-file program.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Single {
    /// The name of its package.
    pub name: String,
    pub problems: Vec<Report>,
    /// The grants of the package around it.
    pub capabilities: Vec<(String, Grant)>,
}

/// A diagnostic, always an error.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Report {
    #[serde(deserialize_with = "maybe_code")]
    pub code: Option<Code>,
    pub message: String,
    pub place: Spot,
    pub fixes: Vec<Fix>,
}

/// Where a diagnostic points, 1-based.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Spot {
    pub file: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Fix {
    pub message: String,
    /// Whether it is certain, so that `hd check --fix` tries it.
    pub exact: bool,
    pub edits: Vec<Edit>,
}

/// Bytes `start..end` of `file` become `text`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Edit {
    pub file: String,
    pub start: u32,
    pub end: u32,
    pub text: String,
}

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

/// What `hd run NAME` can run, and the file of its entry module.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Runnable {
    pub name: String,
    pub file: String,
}

/// A package that a command works on.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Program {
    /// Its files, by their place in [`Loaded::files`].
    pub files: usize,
    pub executables: Vec<Runnable>,
    pub tasks: Vec<Runnable>,
    /// Each requirement's key, and its package: 0 for this one, and `i + 1`
    /// for `dependencies[i]`.
    pub requires: Vec<(String, u16)>,
    pub dev_requires: Vec<(String, u16)>,
    pub dependencies: Vec<Dependency>,
    /// This one and then each dependency.
    pub host_packages: Vec<HostPackage>,
    pub problems: Vec<Report>,
    pub capabilities: Vec<(String, Grant)>,
    pub dev_capabilities: Vec<(String, Grant)>,
    pub lint: Option<LintTable>,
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
    /// The file of each C library that its `[host]` entries name.
    pub libraries: Vec<(String, Result<PathBuf, Refusal>)>,
}

/// Why a C library cannot be used.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Refusal {
    #[serde(deserialize_with = "maybe_code")]
    pub code: Option<Code>,
    pub message: String,
}

fn code<'de, D: Deserializer<'de>>(from: D) -> Result<Code, D::Error> {
    let name = String::deserialize(from)?;
    Code::from_name(&name)
        .ok_or_else(|| serde::de::Error::custom(format!("`{name}` is no diagnostic code")))
}

fn maybe_code<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Code>, D::Error> {
    #[derive(Deserialize)]
    struct Named(#[serde(deserialize_with = "code")] Code);
    Ok(Option::<Named>::deserialize(from)?.map(|named| named.0))
}
