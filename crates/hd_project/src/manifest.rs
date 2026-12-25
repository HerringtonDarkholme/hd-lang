//! What `hd.toml` says, as `selfhost/src/project` reads it: the package
//! stage (`hd_deps::stage`) gives these facts as JSON. The rules a manifest
//! can break are there too.

use serde::{Deserialize, Serialize};

/// A parsed `hd.toml`. Every line is 1-based.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    /// Whether it declares a package: it has a `[package]` table
    /// (`cli.mode.package.nearest`).
    pub declares_package: bool,
    pub name: String,
    pub name_line: u32,
    /// `[package] hd`, the minimum toolchain version
    /// (`cli.manifest.toolchain-keys`).
    pub hd: Option<Located>,
    /// `[toolchain] pin` (`module.toolchain.pin`).
    pub pin: Option<Located>,
    /// `[package] repository`, the package's host path
    /// (`cli.manifest.repository`).
    pub repository: Option<Located>,
    /// The `[[doc.link]]` tables, in order (`cli.manifest.doc-link`).
    pub doc_links: Vec<DocLink>,
    /// `[source] root`, the source root when it is not `src`
    /// (`module.manifest.source-root`).
    pub source_root: Option<Located>,
    /// `[build] target`, the Wasm target its builds are for
    /// (`cli.target.manifest`).
    pub build_target: Option<Located>,
    pub dependencies: Vec<Requirement>,
    pub dev_dependencies: Vec<Requirement>,
    /// Package-owned host traits and their provider files. The root app's
    /// explicit capability grant authorizes loading; a declaration alone does not.
    pub host: Option<HostDeclarations>,
    /// `[capabilities]` (`cli.cap.table`).
    pub capabilities: Vec<GrantEntry>,
    /// `[dev-capabilities]`, added to the root grant for tests and tasks.
    pub dev_capabilities: Vec<GrantEntry>,
    /// The `[[executable]]` tables, in order (`cli.exe.table`).
    pub executables: Vec<Executable>,
    /// `[workspace]` (`cli.mode.workspace`).
    pub workspace: Option<Workspace>,
    /// The package's `[lint]` table. Policy names stay uninterpreted here;
    /// the linter owns the registry and validates them for `hd lint`.
    pub lint: Option<LintTable>,
    /// Each table or key that no rule gives a meaning
    /// (`cli.manifest.unknown-key.error`).
    pub unknown: Vec<Unknown>,
}

/// A value that should be a string, `None` when it is not, and its key's
/// line.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Located {
    pub value: Option<String>,
    pub line: u32,
}

/// A table or key by its dotted path.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Unknown {
    pub path: String,
    pub line: u32,
}

/// One entry of a grant table: `None` when the value is neither a boolean
/// nor a list of strings.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct GrantEntry {
    pub key: String,
    pub grant: Option<Grant>,
    pub line: u32,
}

/// One `[[doc.link]]` table: the label and target of a link in the
/// documentation's top bar (`cli.manifest.doc-link`), and its line.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct DocLink {
    pub name: Option<String>,
    pub url: Option<String>,
    pub line: u32,
}

/// The syntactic contents of a `[lint]` table.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LintTable {
    /// `false` preserves a non-table value for a located configuration error.
    pub table: bool,
    pub line: u32,
    pub allow: Option<LintNames>,
    pub warn: Option<LintNames>,
    pub deny: Option<LintNames>,
}

/// One policy level as written in `[lint]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LintNames {
    /// `None` means the value was not a list containing only strings.
    pub names: Option<Vec<String>>,
    pub line: u32,
}

/// The package's trait-to-provider map and its manifest location.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HostDeclarations {
    /// `None` preserves a non-table value for a located diagnostic.
    pub providers: Option<Vec<HostProvider>>,
    pub line: u32,
}

/// One `[host]` entry: a JavaScript provider file, a C library, or both
/// (`cli.host.declaration.kinds`). The file is relative to the declaring
/// package.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HostProvider {
    pub trait_path: String,
    /// The JavaScript provider file: the string value, or a table's `js`.
    pub path: Option<String>,
    /// A table's `c` library name (`cli.host.c.name`, `cli.host.c.file`).
    pub c: Option<String>,
    /// Why the value is neither a string nor a `{ c, js }` table, kept for
    /// a located diagnostic.
    pub malformed: Option<String>,
    pub line: u32,
}

impl HostProvider {
    /// Whether the entry names a C provider, which holds the trait's
    /// methods to the C value table (`module.host.package.c-types`).
    #[must_use]
    pub fn binds_c(&self) -> bool {
        self.c.is_some()
    }
}

impl HostDeclarations {
    pub fn trait_paths(&self) -> impl Iterator<Item = &str> {
        self.providers
            .iter()
            .flatten()
            .map(|entry| entry.trait_path.as_str())
    }
}

/// One `[[executable]]` table: `name`, `module`, and the line of its
/// header. A missing or non-string field is `None`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Executable {
    pub name: Option<String>,
    pub module: Option<String>,
    pub line: u32,
}

/// A `[workspace]` table: its members and excluded directories, relative
/// to the workspace root.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Workspace {
    pub members: Vec<String>,
    pub exclude: Vec<String>,
    /// The 1-based line of its `members` key, or of the `[workspace]`
    /// table when there is none.
    pub line: u32,
}

/// What a capability grant gives one host capability trait
/// (`cli.cap.value.*`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Wire", into = "Wire")]
pub enum Grant {
    /// `true`: no limit.
    All,
    /// `false`: a total deny.
    Deny,
    /// A list of scope entries.
    Scopes(Vec<String>),
}

/// A [`Grant`] as the stage writes it.
#[derive(Serialize, Deserialize)]
#[serde(rename = "Grant")]
enum Wire {
    All,
    Deny,
    Scopes { entries: Vec<String> },
}

impl From<Wire> for Grant {
    fn from(grant: Wire) -> Grant {
        match grant {
            Wire::All => Grant::All,
            Wire::Deny => Grant::Deny,
            Wire::Scopes { entries } => Grant::Scopes(entries),
        }
    }
}

impl From<Grant> for Wire {
    fn from(grant: Grant) -> Wire {
        match grant {
            Grant::All => Wire::All,
            Grant::Deny => Wire::Deny,
            Grant::Scopes(entries) => Wire::Scopes { entries },
        }
    }
}

/// The host capability traits a grant may name
/// (`cli.cap.table.keys.with-package-host`). `selfhost/src/project/problems.hd`
/// says which take scope entries.
pub const CAPABILITY_KEYS: &[&str] = &[
    "Console",
    "ConsoleInput",
    "Args",
    "Env",
    "Clock",
    "Random",
    "FsRead",
    "FsWrite",
    "Process",
    "Http",
    "HttpServer",
    "Net",
    "Sys",
    "Signals",
    "Workers",
];

/// One dependency requirement of a manifest (`module.dep.*`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Requirement {
    /// The manifest key, as written.
    pub key: String,
    /// The directory of a path requirement, relative to the requiring
    /// manifest's directory (`module.path-dep.form`).
    pub path: Option<String>,
    /// The requirement as written: `PATH@VERSION`, or the inline table.
    pub text: String,
    /// Whether the value is a table, as a path requirement is.
    pub table: bool,
    /// A path requirement's `version` (`module.workspace.path-version`).
    pub version: Option<String>,
    /// The 1-based line of its key in `hd.toml`.
    pub line: u32,
}

impl Requirement {
    /// The name source writes after `dep.`: the key with each `-` as `_`
    /// (`module.dep.key-name`).
    #[must_use]
    pub fn name(&self) -> String {
        self.key.replace('-', "_")
    }
}

/// The host path of a package (`module.repo.*`): a repository, and a
/// directory inside it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HostPath {
    /// As written, as `github.com/acme/tools/lint`.
    pub path: String,
    /// The repository part, as `github.com/acme/tools`.
    pub repository: String,
    /// The package's directory in the repository, as `lint`; empty at its
    /// root.
    pub subdirectory: String,
}
