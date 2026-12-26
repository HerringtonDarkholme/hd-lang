//! The jobs of the package stage and their answers, as
//! `selfhost/src/deps/serve.hd` names them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hd_diag::Code;
use hd_project::{Grant, HostDeclarations, HostPath, LintTable, Manifest};
use serde::{Deserialize, Deserializer, Serialize};

/// What holds for every job of an instance.
#[derive(Serialize)]
pub(crate) struct Settings<'a> {
    pub(crate) cache: &'a str,
    pub(crate) toolchain: &'a str,
    pub(crate) windows: bool,
    pub(crate) target: &'a str,
    pub(crate) fetches_assets: bool,
}

/// The package whose requirements a job changes: its canonical directory
/// and the text of its `hd.toml`.
#[derive(Clone, Copy, Serialize)]
pub struct Edits<'a> {
    pub directory: &'a str,
    pub text: &'a str,
}

/// What a missing `hd.sum` line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Mode {
    /// An error (`cli.dep.missing-sum`, `cli.dep.missing-sum.manifest`),
    /// as in `hd check`, `hd build`, `hd run` and `hd test`.
    Verify,
    /// A line to add, as in `hd fetch` (`cli.dep.fetch-assets`).
    Record,
}

#[derive(Serialize)]
pub(crate) enum Job<'a> {
    Manifest {
        text: &'a str,
    },
    GrantProblem {
        key: &'a str,
        grant: &'a Grant,
    },
    AddToWorkspace {
        text: &'a str,
        key: &'a str,
        entry: &'a str,
    },
    AddCapabilities {
        text: &'a str,
        names: &'a [String],
        development: bool,
    },
    ReadSum {
        text: &'a str,
    },
    WriteSum {
        entries: &'a BTreeMap<String, String>,
    },
    IsVersion {
        text: &'a str,
    },
    Select {
        members: &'a [String],
        edited: Option<Edits<'a>>,
        entries: &'a BTreeMap<String, String>,
        mode: Mode,
    },
    Targets {
        start: &'a str,
        names: &'a [String],
    },
    MemberToRun {
        start: &'a str,
        names: &'a [String],
        name: Option<&'a str>,
    },
    File {
        path: &'a str,
        written: &'a str,
    },
    Sources {
        directory: &'a str,
    },
    Load {
        directories: &'a [&'a str],
        edited: Option<Edits<'a>>,
        mode: Mode,
    },
    Libraries {
        wanted: &'a [Wanted<'a>],
        entries: &'a BTreeMap<String, String>,
    },
    FetchLibraries {
        wanted: &'a [Wanted<'a>],
        entries: &'a BTreeMap<String, String>,
    },
    Add {
        package: Edits<'a>,
        words: &'a [String],
        name: Option<&'a str>,
        dev: bool,
        from: &'a str,
    },
    Update {
        package: Edits<'a>,
        name: Option<&'a str>,
        query: Option<&'a str>,
    },
    Remove {
        package: Edits<'a>,
        name: &'a str,
    },
    Install {
        word: &'a str,
    },
    Template {
        word: &'a str,
        name: &'a str,
    },
    PackageVersion {
        directory: &'a str,
    },
    TagPackage {
        directory: &'a str,
        version: &'a str,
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

/// Why an `hd.sum` cannot be read, at a 1-based line.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SumError {
    pub line: u32,
    pub message: String,
}

/// The entries of an `hd.sum`, by key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sum {
    pub entries: BTreeMap<String, String>,
}

/// A line of the `hd.toml` in a directory.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Place {
    pub directory: PathBuf,
    pub line: u32,
}

/// A dependency problem: its code (`None` for one no rule names, as an
/// input/output error), where it is, and the message.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Problem {
    #[serde(deserialize_with = "maybe_code")]
    pub code: Option<Code>,
    pub place: Place,
    pub message: String,
}

/// A package of the selected graph.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Package {
    /// Its canonical directory: a local package's, or a version's in the
    /// cache.
    pub directory: PathBuf,
    pub manifest: Manifest,
    /// A fetched version's `HOST_PATH@VERSION`; `None` for a local
    /// package.
    pub fetched: Option<String>,
    /// Its identity (`module.dep.identity`): a fetched version's host path
    /// and compatibility line, as `github.com/acme/json@2`, or a local
    /// package's canonical directory.
    pub identity: String,
    /// Each requirement's key and the index of its package.
    pub requires: Vec<(String, usize)>,
    /// The dev requirements of a member (`module.select.dev-dependencies`).
    pub dev_requires: Vec<(String, usize)>,
}

/// The selected graph and its `hd.sum` lines.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Selection {
    /// The members first, in the order given, then the other local
    /// packages, then the selected versions.
    pub packages: Vec<Package>,
    /// The `hd.sum` lines of the whole selection: the existing entries, or
    /// the hashes of versions they lack.
    pub sums: BTreeMap<String, String>,
    pub problems: Vec<Problem>,
}

/// Why a command changes nothing.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Refused {
    /// The diagnostic's code, when a rule names it.
    #[serde(deserialize_with = "maybe_code")]
    pub code: Option<Code>,
    pub message: String,
    /// Whether the command itself was wrong, not what it named.
    pub usage: bool,
}

/// The manifest a dependency command is about to write.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Change {
    /// The text of `hd.toml`.
    pub edited: String,
    /// The lines of the requirements that only this text has.
    pub new_lines: Vec<u32>,
    /// What the command prints of what it did, once it is written.
    pub lines: Vec<String>,
    /// What it notes beside that.
    pub notes: Vec<String>,
}

/// The package that a target of `hd install` names, and its program.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Installed {
    pub directory: PathBuf,
    /// What a fetched package is a version of.
    pub fetched: Option<Fetched>,
    pub loaded: Loaded,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Fetched {
    pub host: String,
    pub version: String,
    /// Its `HOST_PATH@VERSION`.
    pub key: String,
}

/// A template of `hd new`, in the cache.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Template {
    /// Its `HOST_PATH@VERSION`.
    pub shown: String,
    /// The directory of its tree in the cache.
    pub directory: PathBuf,
    /// Each of its files, by its path with `/`, sorted.
    pub files: Vec<String>,
    /// The text of its `hd.toml`, with the new package's name
    /// (`cli.new.template.name`).
    pub manifest: String,
    /// Each symbolic link: its path, and the bytes of its target, which git
    /// stores as a blob's.
    pub links: Vec<(String, Vec<u8>)>,
    /// The directories in it that are other packages, which it leaves out.
    pub nested_packages: Vec<String>,
}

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

/// The files of a package.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Sources {
    /// The source root on disk, whose files are listed under `src/`.
    pub directory: String,
    pub files: Vec<String>,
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
    /// The `hd.sum` lines of release assets of the versions it reaches.
    pub pins: BTreeMap<String, String>,
    pub problems: Vec<Report>,
    /// Whether its manifest is no TOML, so nothing else of it is known.
    pub unread: bool,
    pub capabilities: Vec<(String, Grant)>,
    pub dev_capabilities: Vec<(String, Grant)>,
    pub lint: Option<LintTable>,
    /// `[build] target`, as written.
    pub target: Option<String>,
    /// Where its selection starts, when a C library that a package of it
    /// declares is still to be fetched.
    pub fetches: Option<Start>,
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

/// A C library that a `[host]` entry names (`cli.host.c.*`).
#[derive(Clone, Debug, Serialize)]
pub struct Wanted<'a> {
    /// The directory of the package that declares the trait.
    pub directory: &'a Path,
    /// Its `HOST_PATH@VERSION`, or `None` for a local package.
    pub source: Option<&'a str>,
    pub package: &'a str,
    pub library: &'a str,
    pub trait_path: &'a str,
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
