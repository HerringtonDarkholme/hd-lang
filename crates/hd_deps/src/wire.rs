//! The jobs of the package stage and their answers, as
//! `selfhost/src/deps/serve.hd` names them.

use std::collections::BTreeMap;
use std::path::PathBuf;

use hd_diag::Code;
use hd_project::{Grant, HostPath, Manifest};
use serde::{Deserialize, Deserializer, Serialize};

/// What holds for every job of an instance.
#[derive(Serialize)]
pub(crate) struct Settings<'a> {
    pub(crate) cache: &'a str,
    pub(crate) toolchain: &'a str,
    pub(crate) windows: bool,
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
    Release {
        key: &'a str,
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

/// The package that a target of `hd install` names.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum Source {
    /// The package in a directory, as the target wrote it.
    Path { directory: String },
    /// A fetched version, and the selection of its dependencies.
    Fetched { source: FetchedSource },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FetchedSource {
    pub host: String,
    pub version: String,
    /// Its `HOST_PATH@VERSION`.
    pub key: String,
    /// The index of its package in `selection`.
    pub first: usize,
    pub selection: Selection,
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

/// The release that the assets of a version come from.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Release {
    /// The repository part of its host path.
    pub repository: String,
    /// The tag of its version.
    pub tag: String,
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
