#![forbid(unsafe_code)]
//! `hd_project`: manifests, module discovery and identity, units, the
//! unit graph and the `SourceSet` trait (`docs/compiler/design-overview.md` §2.1,
//! `crates/hd_resolve/DESIGN.md` §4.7 and §4.8).
//!
//! No file system access here (§2.2 rule 3): sources come through
//! `SourceSet`, which the CLI implements over the disk and `hd_web` over JS.

mod doctest;
pub mod edit;
pub mod file_skim;
mod manifest;
pub mod std_bundle;

use hd_base::SliceSort as _;
use std::collections::BTreeMap;
use std::sync::Arc;

use hd_base::{FileId, Hash128, HashMap, ModuleId, Span, UnitId};
use hd_diag::Code;

pub use doctest::{BODY_INDENT, DocTest, doc_tests};
pub use manifest::{
    CAPABILITY_KEYS, Executable, Grant, HostDeclarations, HostPath, HostProvider, LintNames,
    LintTable, Manifest, ManifestError, Problem, Requirement, STD_NAME, Version, Workspace,
    capability_insertion, capability_insertion_for, compatibility_line, grant_problem, host_path,
    is_capability_selector, key_problem, package_name_problem, parse_manifest, problems,
    requirement_problem,
};

/// One file of a source set: its package-relative path with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEntry {
    pub path: String,
    pub size: u64,
    /// The file's change stamp (`crates/hd_cache/DESIGN.md` §5.5): two
    /// listings of one set that give a file the same stamp give it the
    /// same bytes, so the driver reuses what it recorded of the file
    /// without reading it. `None` when the set cannot promise that, as for
    /// a file written too recently to tell an edit within the same clock
    /// tick (the racy-clean rule).
    pub stamp: Option<Hash128>,
}

/// Where sources come from (§2.2 rule 3).
pub trait SourceSet: Sync {
    /// Every `.hd` file of the package, sorted by path bytes.
    fn list(&self) -> Vec<SourceEntry>;
    fn read(&self, path: &str) -> Option<Arc<[u8]>>;
    /// Build-generated file facts for immutable source distributions.
    fn precomputed_skim(&self, _path: &str) -> Option<Arc<file_skim::FileSkim>> {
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
    /// Whether the stamps are the files' metadata, not their contents: the
    /// driver then keys the files by their texts' hashes, read once per
    /// metadata change (`crates/hd_cache/DESIGN.md` §5.5).
    fn metadata_stamps(&self) -> bool {
        false
    }
    /// A handle that reads this set after the run, for the texts a run's
    /// output holds but the run never read. `None`: the output holds only
    /// the texts the run read.
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        None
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

    /// Removes the file at `path`.
    pub fn remove(&mut self, path: &str) {
        self.files.remove(path);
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
            .map(|(p, (b, stamp))| SourceEntry {
                path: p.clone(),
                size: b.len() as u64,
                stamp: Some(*stamp),
            })
            .collect()
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.files.get(path).map(|(b, _)| Arc::clone(b))
    }
    fn identity(&self) -> Option<Hash128> {
        self.identity
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        Some(Arc::new(self.clone()))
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

/// A written top-level `main` and its module's discovered source role.
/// Tools decide whether it needs advice; no diagnostic or policy is stored here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MainSite {
    pub span: Span,
    pub public: bool,
    pub entry_module: bool,
    pub make_public_exact: bool,
    pub role: Role,
    pub entry: bool,
    pub source_root: bool,
}

/// The root a file's module path and its relative uses start from (§4.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Root {
    /// `src`, the source root: the package root module that `pkg` names
    /// (`module.manifest.source-root`).
    Source,
    /// `tests`, the test root (`module.test.integration`).
    Test,
    /// `tasks` (`cli.task.file`).
    Task,
    /// A REPL input (`docs/compiler/live-execution.md` "REPL Decisions"): the synthetic
    /// file `repl#N` of
    /// the session's `N`th input, outside every package unit. It is its
    /// own module and its own unit, and its relative lookup starts at
    /// the package root module, as `src/lib.hd`'s does (`cli.repl.package.lib`).
    Repl,
    /// A package without that layout, as std or a single-file program:
    /// its files sit directly under the package directory.
    Flat,
}

impl Root {
    /// The root of a package-relative file, and the file's path below it.
    #[must_use]
    pub fn of(file: &str) -> (Root, &str) {
        if repl_input(file).is_some() {
            (Root::Repl, file)
        } else if let Some(rest) = file.strip_prefix("src/") {
            (Root::Source, rest)
        } else if let Some(rest) = file.strip_prefix("tests/") {
            (Root::Test, rest)
        } else if let Some(rest) = file.strip_prefix("tasks/") {
            (Root::Task, rest)
        } else {
            (Root::Flat, file)
        }
    }

    /// This root's namespace below the package root module. The test and
    /// task roots get a segment no source path spells, so `pkg` never
    /// reaches them (`module.test.no-tests-root`) and a module under
    /// `src/tests/` stays a different module.
    fn segment(self) -> Option<&'static str> {
        match self {
            Root::Test => Some("$tests"),
            Root::Task => Some("$tasks"),
            Root::Source | Root::Flat | Root::Repl => None,
        }
    }
}

/// The number `N` of a REPL input's synthetic file `repl#N`
/// ([`Root::Repl`]), counted from 1. No file on disk has this name: a
/// source file's name ends in `.hd`.
#[must_use]
pub fn repl_input(file: &str) -> Option<u32> {
    let n = file.strip_prefix("repl#")?;
    if n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok().filter(|n| *n > 0)
}

/// The synthetic file of a session's `n`th input, as diagnostics name it
/// (`repl#3:1:5`).
#[must_use]
pub fn repl_file(n: u32) -> String {
    format!("repl#{n}")
}

/// The identifier form of a package name, which module paths start with:
/// each `-` written `_` (`trait.typeid.name.package`).
#[must_use]
pub fn package_ident(name: &str) -> String {
    name.replace('-', "_")
}

/// User text with each internal module path of test or task code named
/// by its file instead (`module.test.integration.no-path`,
/// `cli.task.no-path`). Such a path has a `$tests` or `$tasks` segment,
/// which no source spells, after a `.` (or a `/` in an item path such as
/// `shop/$tests/flow/main`); `file_of` gives the file of a module that
/// exists, and any other path is named by its directory under the root, as
/// `tests/common`.
#[must_use]
pub fn user_text(text: &str, file_of: &dyn Fn(&str) -> Option<String>) -> String {
    let word = |c: char| matches!(c, '.' | '/' | '$' | '_') || c.is_alphanumeric();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = [".$tests", ".$tasks", "/$tests", "/$tasks"]
        .iter()
        .filter_map(|seg| rest.find(seg))
        .min()
    {
        let start = rest[..at]
            .char_indices()
            .rev()
            .find(|&(_, c)| !word(c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let end = rest[at + 1..]
            .char_indices()
            .find(|&(_, c)| !word(c))
            .map_or(rest.len(), |(i, _)| at + 1 + i);
        let path = rest[start..end].trim_end_matches(['.', '/']);
        let end = start + path.len();
        out.push_str(&rest[..start]);
        out.push_str(&file_of(path).unwrap_or_else(|| {
            let below = path.split_once('$').map_or(path, |(_, b)| b);
            below.replace('.', "/")
        }));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// How user text shows one module root (`ModuleTable::shown_roots`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownRoot {
    /// The internal module root, as `money$2`.
    pub root: String,
    /// Its package's identifier, which user text shows for it.
    pub ident: String,
    /// The dependency key a manifest names the package by, shown after
    /// each type the package declares when another package shares its name
    /// (`module.dep.key-name`): `money.Coin (wallet)`.
    pub key: Option<String>,
}

/// `text` with each module root of `shown` (sorted by root) written as its
/// package's identifier, and each type path from a package whose name
/// another shares followed by its dependency key: `expected money.Coin
/// (wallet), found money.Coin (bank)`. A root is a whole word, `$` and
/// digits included, with no identifier character or `$` before it; a key
/// follows only a root that starts a path (no `.` before it) whose last
/// segment names a type (an uppercase first letter), so a local or a field
/// spelled like the package is left alone. Cost: one pass over `text`, a
/// binary search of `shown` per word.
#[must_use]
pub fn show_roots(text: &str, shown: &[ShownRoot]) -> String {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let word_end = |from: usize, dollar: bool| {
        text[from..]
            .find(|c: char| !(ident(c) || (dollar && c == '$')))
            .map_or(text.len(), |n| from + n)
    };
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut at, mut before) = (0, 0, None::<char>);
    while let Some(c) = text[at..].chars().next() {
        if !ident(c) || before.is_some_and(|b| ident(b) || b == '$') {
            before = Some(c);
            at += c.len_utf8();
            continue;
        }
        let end = word_end(at, true);
        let found = shown
            .binary_search_by(|s| s.root.as_str().cmp(&text[at..end]))
            .ok()
            .map(|i| &shown[i]);
        let Some(root) = found else {
            before = text[..end].chars().next_back();
            at = end;
            continue;
        };
        out.push_str(&text[copied..at]);
        out.push_str(&root.ident);
        let mut path_end = end;
        let mut type_named = false;
        if root.key.is_some() && before != Some('.') {
            while text[path_end..].starts_with('.')
                && text[path_end + 1..].starts_with(|c: char| ident(c))
            {
                let segment = &text[path_end + 1..word_end(path_end + 1, false)];
                type_named = segment.starts_with(|c: char| c.is_uppercase());
                path_end += 1 + segment.len();
            }
        }
        out.push_str(&text[end..path_end]);
        if let (true, Some(key)) = (type_named, &root.key) {
            out.push_str(" (");
            out.push_str(key);
            out.push(')');
        }
        copied = path_end;
        before = text[..path_end].chars().next_back();
        at = path_end;
    }
    out.push_str(&text[copied..]);
    out
}

/// A package-relative file's module path below its package root module
/// (`module.path.*`): `src/user/types.hd` is `user.types`,
/// `src/user/mod.hd` is `user`, `src/lib.hd` is the root itself (empty),
/// `tests/checkout.hd` is `$tests.checkout`, and a flat `main.hd` is
/// `main`.
#[must_use]
pub fn module_below(file: &str) -> String {
    // A REPL input's segment is the compiler's own, which no source spells.
    if let Some(n) = repl_input(file) {
        return format!("$repl{n}");
    }
    let (root, rest) = Root::of(file);
    let stem = rest.strip_suffix(".hd").unwrap_or(rest);
    let mut segs: Vec<&str> = root.segment().into_iter().collect();
    if !(root == Root::Source && stem == "lib") {
        segs.extend(stem.split('/'));
        if segs.last() == Some(&"mod") {
            segs.pop();
        }
    }
    segs.join(".")
}

/// Whether a file is a root file (`module.relative.root-file`,
/// `cli.task.root-file`): `src/lib.hd`, `src/main.hd`, or a file directly
/// under the test root or `tasks`. Its relative lookup starts at its root.
fn is_root_file(file: &str) -> bool {
    match Root::of(file) {
        (Root::Source, rest) => rest == "lib.hd" || rest == "main.hd",
        (Root::Test | Root::Task, rest) => !rest.contains('/'),
        (Root::Repl, _) => true,
        (Root::Flat, _) => false,
    }
}

/// Whether a file is its own program, which no other module may use
/// (`module.path.main-no-use`, `module.test.integration.program-use`).
fn is_entry(file: &str) -> bool {
    is_root_file(file) && file != "src/lib.hd"
}

/// The role of a package-relative file: an entry, test code (a test
/// module or an integration test file), a task, or library code.
#[must_use]
pub fn role_of(file: &str) -> Role {
    match Root::of(file) {
        (Root::Source, "main.hd") => Role::Exe,
        (Root::Test, _) => Role::Test,
        (Root::Task, _) => Role::Task,
        _ if file.ends_with("_test.hd") => Role::Test,
        _ => Role::Lib,
    }
}

/// Whether a package-relative file belongs to the program whose entry is
/// `entry_file`: the library, the executables and `entry_file`
/// (`cli.check.default`, `module.test.code`). Test code and the other
/// tasks are no part of a program that `hd run` or `hd build` builds. A
/// task's program also has the shared task modules, its own copy of them
/// (`cli.task.shared-copy`); no other program does (`cli.task.not-shipped`).
#[must_use]
pub fn in_program(entry_file: &str, file: &str) -> bool {
    file == entry_file
        || matches!(role_of(file), Role::Lib | Role::Exe)
        || (role_of(entry_file) == Role::Task && shared_task_module(file))
}

/// Whether a package-relative file is a shared task module: below a
/// subdirectory of `tasks` (`cli.task.shared`).
fn shared_task_module(file: &str) -> bool {
    matches!(Root::of(file), (Root::Task, rest) if rest.contains('/'))
}

/// Which files of a package are its modules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every file: the package being built, std, a single file.
    All,
    /// Only its library under the source root: a dependency, whose test
    /// code and executables are never built (`module.test.code`,
    /// `module.path.main-file`).
    Library,
}

/// One package as discovery reads it.
pub struct PackageIn<'a> {
    /// The manifest name; module paths start with its `package_ident`,
    /// unless an earlier package holds it (`ModuleTable::roots`).
    pub name: &'a str,
    /// What tells it from another package of the same name
    /// (`module.dep.identity`): a fetched version's host path and
    /// compatibility line, a local dependency's canonical directory, or
    /// the name of the root package and of std. It keys the package's
    /// cached outputs, and names its files when its name is shared.
    pub identity: &'a str,
    pub sources: &'a dyn SourceSet,
    pub scope: Scope,
    /// Each dependency, by its key as `hd.toml` spells it (source writes
    /// it after `dep.` with each `-` as `_`, `package_ident`), and the
    /// index of its package in the discovery list.
    pub requires: Vec<(String, u16)>,
    /// The entry modules its `[[executable]]` tables name, by their path
    /// below the source root (`cli.exe.entry-program`); `src/main.hd` is
    /// one whatever they say (`module.path.main-file`).
    pub entries: Vec<String>,
    /// Its dev dependencies, as `requires` (`module.test.dev-dependency`):
    /// only the root's are read (`module.select.dev-dependencies`).
    pub dev_requires: Vec<(String, u16)>,
}

/// One module: a file. Dense IDs; stable form is the module path.
#[derive(Clone, Debug)]
pub struct Module {
    pub id: ModuleId,
    pub file: FileId,
    pub path: String,
    /// Its compile unit (`crates/hd_resolve/DESIGN.md` §4.8): a strongly
    /// connected group of the module graph, once [`ModuleGraph::build`]
    /// has grouped the table; until then the module alone, or its
    /// package's test unit.
    pub unit: UnitId,
    pub role: Role,
    /// Index into `ModuleTable::packages`: 0 is the root package.
    pub package: u16,
    /// The module path relative lookup starts at, which `self` names: the
    /// module itself, or for a root file its root.
    pub base: String,
    /// The root `super` must not move above: the package root module, or
    /// the test or task root.
    pub floor: String,
    /// Its own program, which no `use` reaches.
    pub entry: bool,
    /// Its parent re-exports it with `pub use PARENT.{name}`
    /// (`module.use.facade.module`), so it is visible wherever its parent
    /// is; set by [`ModuleGraph::build`].
    pub published: bool,
}

/// Whether module path `parent` is a root, whose children are top-level
/// modules: a package root module, or the test, task or REPL root below
/// one, whose last segment is the compiler's own `$` segment.
#[must_use]
pub fn is_root_path(parent: &str) -> bool {
    parent
        .rsplit_once('.')
        .is_none_or(|(_, last)| last.starts_with('$'))
}

/// Whether module `importer` is `parent` or one of its descendants.
#[must_use]
pub fn within(importer: &str, parent: &str) -> bool {
    importer
        .strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The subtree a child of module path `parent` is visible in without a
/// re-export (`module.vis.parent`, `module.vis.parent.root`): the parent's
/// own, or for a child of a root, its whole package, whose root module is
/// the path's first segment.
#[must_use]
pub fn private_scope(parent: &str) -> &str {
    if is_root_path(parent) {
        parent.split('.').next().unwrap_or(parent)
    } else {
        parent
    }
}

/// The number of segments of the shortest prefix of `path` that names a
/// module `importer` may not name: a module outside whose
/// [`private_scope`] `importer` is, and which its parent does not
/// re-export (`module.vis.parent`, `module.vis.parent.root`). `published`
/// answers `None` for a path that names no module, else whether its parent
/// re-exports it. A prefix that names no module, such as a directory
/// without `mod.hd`, is skipped; its children's parent is still that path,
/// so no module can re-export them. Cost: one `published` lookup per
/// segment past the first.
pub fn hidden_prefix<S: AsRef<str>>(
    importer: &str,
    path: &[S],
    published: impl Fn(&str) -> Option<bool>,
) -> Option<usize> {
    let mut prefix = String::new();
    for (k, seg) in path.iter().enumerate() {
        let parent_len = prefix.len();
        if k > 0 {
            prefix.push('.');
        }
        prefix.push_str(seg.as_ref());
        if k == 0 || within(importer, private_scope(&prefix[..parent_len])) {
            continue;
        }
        if published(&prefix) == Some(false) {
            return Some(k + 1);
        }
    }
    None
}

/// What the roots of one module's use paths name (`module.root.*`,
/// `module.relative.*`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UseRoots {
    /// The package root module, which `pkg` names.
    pub pkg: String,
    /// Where relative lookup starts, which `self` names.
    pub base: String,
    /// The root `super` must not move above.
    pub floor: String,
    /// Each dependency name and its package root module (`dep.NAME`).
    pub deps: Vec<(String, String)>,
    /// Each dev dependency name, its package root module, and whether it
    /// depends back on the package (`module.test.dev-dependency`).
    pub dev: Vec<(String, String, bool)>,
    /// What the module's own uses may name of the dev dependencies.
    pub access: DevAccess,
    /// A synthetic doc test uses the integration-test library view
    /// (`module.test.doc.view`), even when its source is an executable.
    pub doc_test: bool,
}

/// Which dev dependencies a use may name (`module.test.non-test-use.*`,
/// `module.test.cyclic-dev-unit`, `cli.task.dev-dependencies`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum DevAccess {
    /// None: code that is not test code.
    #[default]
    None,
    /// Those that do not depend back on the package: a unit test module,
    /// or a `tests:` block (`module.test.dev-dependency.in-tests`).
    Unit,
    /// All: an integration test, a shared test module or a task.
    All,
}

/// Why a use path names no module path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseRootError {
    /// Its first segment is no use root (`module.root.absolute`).
    UnknownRoot,
    /// `dep.NAME` names no dependency of the package.
    UnknownDependency,
    /// A `super` moves above the root (`module.relative.above-root`,
    /// `module.relative.root-file.super`).
    AboveRoot,
    /// `dep.NAME` is a dev dependency, and the use is not in test code
    /// (`module.test.non-test-use.dev-dependency`).
    TestOnly,
    /// `dep.NAME` is a dev dependency that depends back on the package,
    /// and the use is in a unit test (`module.test.cyclic-dev-unit`).
    CyclicTest,
    /// The path names a runtime module, `std.rt` or one under it, and the
    /// use is not in std (`module.rt.std-only`).
    StdOnly,
}

impl UseRoots {
    /// A use path with its root replaced by the module path it names, for
    /// a use at the module's top level.
    pub fn absolute<S: AsRef<str>>(&self, path: &[S]) -> Result<Vec<String>, UseRootError> {
        self.absolute_with(path, self.access)
    }

    /// `absolute`, for a use inside a `tests:` block: test code, so it may
    /// name a dev dependency that does not depend back on the package
    /// (`module.test.dev-dependency.in-tests`).
    pub fn absolute_in_tests<S: AsRef<str>>(
        &self,
        path: &[S],
    ) -> Result<Vec<String>, UseRootError> {
        self.absolute_with(path, self.access.max(DevAccess::Unit))
    }

    fn absolute_with<S: AsRef<str>>(
        &self,
        path: &[S],
        access: DevAccess,
    ) -> Result<Vec<String>, UseRootError> {
        let segs = |p: &str| -> Vec<String> { p.split('.').map(str::to_owned).collect() };
        let Some((first, mut rest)) = path.split_first() else {
            return Err(UseRootError::UnknownRoot);
        };
        let mut out = match first.as_ref() {
            "std" => vec!["std".to_owned()],
            "pkg" => segs(&self.pkg),
            "self" => segs(&self.base),
            "dep" => {
                let (name, after) = rest.split_first().ok_or(UseRootError::UnknownDependency)?;
                rest = after;
                let root =
                    if let Some((_, root)) = self.deps.iter().find(|(n, _)| n == name.as_ref()) {
                        root
                    } else {
                        let (_, root, cyclic) = self
                            .dev
                            .iter()
                            .find(|(n, _, _)| n == name.as_ref())
                            .ok_or(UseRootError::UnknownDependency)?;
                        match access {
                            DevAccess::None => return Err(UseRootError::TestOnly),
                            DevAccess::Unit if *cyclic => return Err(UseRootError::CyclicTest),
                            _ => root,
                        }
                    };
                segs(root)
            }
            "super" => {
                let mut out = segs(&self.base);
                out.pop();
                while rest.first().is_some_and(|s| s.as_ref() == "super") {
                    rest = &rest[1..];
                    out.pop();
                }
                if out.len() < self.floor.split('.').count() {
                    return Err(UseRootError::AboveRoot);
                }
                out
            }
            _ => return Err(UseRootError::UnknownRoot),
        };
        out.extend(rest.iter().map(|s| s.as_ref().to_owned()));
        if out.first().is_some_and(|s| s == "std")
            && out.get(1).is_some_and(|s| s == "rt")
            && self.pkg != "std"
        {
            return Err(UseRootError::StdOnly);
        }
        Ok(out)
    }
}

/// One compile unit: a strongly connected group of the module graph, its
/// modules in path order (`crates/hd_resolve/DESIGN.md` §4.8).
#[derive(Clone, Debug)]
pub struct Unit {
    pub id: UnitId,
    pub path: String,
    pub modules: Vec<ModuleId>,
    pub package: u16,
}

/// Modules and units of the root package and the packages it reaches
/// (std among them), in path order (§4.7).
#[derive(Clone, Debug, Default)]
pub struct ModuleTable {
    pub package: String,
    /// Package names: the root, then each dependency.
    pub packages: Vec<String>,
    /// Per package: its identity, as `PackageIn::identity`.
    pub identities: Vec<String>,
    /// Per package: its module root, which its module paths start with,
    /// unique in the table (`module_roots`).
    pub roots: Vec<String>,
    /// Per package: each dependency key, as `PackageIn::requires`, and its
    /// package index.
    pub requires: Vec<Vec<(String, u16)>>,
    /// Per package: its dev dependencies, in the same form; only the root
    /// has any.
    pub dev_requires: Vec<Vec<(String, u16)>>,
    /// Display paths by `FileId`: package-relative for the root package,
    /// `<pkg>/path` for a dependency.
    pub files: Vec<String>,
    /// Where each file's text comes from: (package index, relative path).
    pub sources: Vec<(u16, String)>,
    /// Per file, its stamp as its source set listed it
    /// (`SourceEntry::stamp`).
    pub stamps: Vec<Option<Hash128>>,
    pub modules: Vec<Module>,
    pub units: Vec<Unit>,
    /// Identity errors of discovery (§4.7 step 3): each module's file, the
    /// code and the message, in path order.
    pub problems: Vec<(FileId, Code, String)>,
    by_path: BTreeMap<String, ModuleId>,
}

/// The first path component of `file` that its module identity uses but
/// that is no identifier (`module.path.identifier`): `mod.hd` is special,
/// `src/lib.hd` is the root itself, and the `$tests`/`$tasks` segments are
/// the compiler's own. A flat file is no module, so it has none.
fn invalid_module_component(file: &str) -> Option<String> {
    let (root, rest) = Root::of(file);
    if matches!(root, Root::Flat | Root::Repl) {
        return None;
    }
    let stem = rest.strip_suffix(".hd").unwrap_or(rest);
    if root == Root::Source && stem == "lib" {
        return None;
    }
    let mut segs: Vec<&str> = stem.split('/').collect();
    if segs.last() == Some(&"mod") {
        segs.pop();
    }
    segs.into_iter()
        .find(|s| !is_module_ident(s))
        .map(str::to_owned)
}

/// Whether `comp` is an NFC identifier under the source identifier rules.
/// A `$` names the compiler's own segments (`$tests`, `$tasks`, doc-test
/// files), which no source spells, so they are exempt.
fn is_module_ident(comp: &str) -> bool {
    use unicode_ident::{is_xid_continue, is_xid_start};
    if comp.contains('$') {
        return true;
    }
    if comp.is_empty() || !hd_syntax::is_nfc(comp) {
        return false;
    }
    let mut chars = comp.chars();
    let first = chars.next().expect("nonempty");
    if first != '_' && !is_xid_start(first) {
        return false;
    }
    chars.all(|c| c == '_' || is_xid_continue(c))
}

/// A package-relative file's module path: its package's identifier, then
/// `module_below`.
#[must_use]
pub fn module_path(package: &str, file: &str) -> String {
    rooted_path(&package_ident(package), file)
}

/// A package-relative file's module path below the module root `root`.
// Generated from Unicode 17.0.0 CaseFolding.txt, statuses C and F only.
// https://www.unicode.org/Public/17.0.0/ucd/CaseFolding.txt
// SHA-256: ff8d8fefbf123574205085d6714c36149eb946d717a0c585c27f0f4ef58c4183
// Single-scalar mappings with equal deltas are coalesced at stride 1 or 2;
// other mappings are stored as expansions. Unlisted scalars map to themselves.
// Unicode 17 matches the locked unicode-normalization tables.
/*
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2026 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
*/
const CASE_FOLD_RANGES: &[(u32, u32, u32, i32)] = &[
    (0x41, 0x5a, 1, 32),
    (0xb5, 0xb5, 1, 775),
    (0xc0, 0xd6, 1, 32),
    (0xd8, 0xde, 1, 32),
    (0x100, 0x12e, 2, 1),
    (0x132, 0x136, 2, 1),
    (0x139, 0x147, 2, 1),
    (0x14a, 0x176, 2, 1),
    (0x178, 0x178, 1, -121),
    (0x179, 0x17d, 2, 1),
    (0x17f, 0x17f, 1, -268),
    (0x181, 0x181, 1, 210),
    (0x182, 0x184, 2, 1),
    (0x186, 0x186, 1, 206),
    (0x187, 0x187, 1, 1),
    (0x189, 0x18a, 1, 205),
    (0x18b, 0x18b, 1, 1),
    (0x18e, 0x18e, 1, 79),
    (0x18f, 0x18f, 1, 202),
    (0x190, 0x190, 1, 203),
    (0x191, 0x191, 1, 1),
    (0x193, 0x193, 1, 205),
    (0x194, 0x194, 1, 207),
    (0x196, 0x196, 1, 211),
    (0x197, 0x197, 1, 209),
    (0x198, 0x198, 1, 1),
    (0x19c, 0x19c, 1, 211),
    (0x19d, 0x19d, 1, 213),
    (0x19f, 0x19f, 1, 214),
    (0x1a0, 0x1a4, 2, 1),
    (0x1a6, 0x1a6, 1, 218),
    (0x1a7, 0x1a7, 1, 1),
    (0x1a9, 0x1a9, 1, 218),
    (0x1ac, 0x1ac, 1, 1),
    (0x1ae, 0x1ae, 1, 218),
    (0x1af, 0x1af, 1, 1),
    (0x1b1, 0x1b2, 1, 217),
    (0x1b3, 0x1b5, 2, 1),
    (0x1b7, 0x1b7, 1, 219),
    (0x1b8, 0x1b8, 1, 1),
    (0x1bc, 0x1bc, 1, 1),
    (0x1c4, 0x1c4, 1, 2),
    (0x1c5, 0x1c5, 1, 1),
    (0x1c7, 0x1c7, 1, 2),
    (0x1c8, 0x1c8, 1, 1),
    (0x1ca, 0x1ca, 1, 2),
    (0x1cb, 0x1db, 2, 1),
    (0x1de, 0x1ee, 2, 1),
    (0x1f1, 0x1f1, 1, 2),
    (0x1f2, 0x1f4, 2, 1),
    (0x1f6, 0x1f6, 1, -97),
    (0x1f7, 0x1f7, 1, -56),
    (0x1f8, 0x21e, 2, 1),
    (0x220, 0x220, 1, -130),
    (0x222, 0x232, 2, 1),
    (0x23a, 0x23a, 1, 10795),
    (0x23b, 0x23b, 1, 1),
    (0x23d, 0x23d, 1, -163),
    (0x23e, 0x23e, 1, 10792),
    (0x241, 0x241, 1, 1),
    (0x243, 0x243, 1, -195),
    (0x244, 0x244, 1, 69),
    (0x245, 0x245, 1, 71),
    (0x246, 0x24e, 2, 1),
    (0x345, 0x345, 1, 116),
    (0x370, 0x372, 2, 1),
    (0x376, 0x376, 1, 1),
    (0x37f, 0x37f, 1, 116),
    (0x386, 0x386, 1, 38),
    (0x388, 0x38a, 1, 37),
    (0x38c, 0x38c, 1, 64),
    (0x38e, 0x38f, 1, 63),
    (0x391, 0x3a1, 1, 32),
    (0x3a3, 0x3ab, 1, 32),
    (0x3c2, 0x3c2, 1, 1),
    (0x3cf, 0x3cf, 1, 8),
    (0x3d0, 0x3d0, 1, -30),
    (0x3d1, 0x3d1, 1, -25),
    (0x3d5, 0x3d5, 1, -15),
    (0x3d6, 0x3d6, 1, -22),
    (0x3d8, 0x3ee, 2, 1),
    (0x3f0, 0x3f0, 1, -54),
    (0x3f1, 0x3f1, 1, -48),
    (0x3f4, 0x3f4, 1, -60),
    (0x3f5, 0x3f5, 1, -64),
    (0x3f7, 0x3f7, 1, 1),
    (0x3f9, 0x3f9, 1, -7),
    (0x3fa, 0x3fa, 1, 1),
    (0x3fd, 0x3ff, 1, -130),
    (0x400, 0x40f, 1, 80),
    (0x410, 0x42f, 1, 32),
    (0x460, 0x480, 2, 1),
    (0x48a, 0x4be, 2, 1),
    (0x4c0, 0x4c0, 1, 15),
    (0x4c1, 0x4cd, 2, 1),
    (0x4d0, 0x52e, 2, 1),
    (0x531, 0x556, 1, 48),
    (0x10a0, 0x10c5, 1, 7264),
    (0x10c7, 0x10c7, 1, 7264),
    (0x10cd, 0x10cd, 1, 7264),
    (0x13f8, 0x13fd, 1, -8),
    (0x1c80, 0x1c80, 1, -6222),
    (0x1c81, 0x1c81, 1, -6221),
    (0x1c82, 0x1c82, 1, -6212),
    (0x1c83, 0x1c84, 1, -6210),
    (0x1c85, 0x1c85, 1, -6211),
    (0x1c86, 0x1c86, 1, -6204),
    (0x1c87, 0x1c87, 1, -6180),
    (0x1c88, 0x1c88, 1, 35267),
    (0x1c89, 0x1c89, 1, 1),
    (0x1c90, 0x1cba, 1, -3008),
    (0x1cbd, 0x1cbf, 1, -3008),
    (0x1e00, 0x1e94, 2, 1),
    (0x1e9b, 0x1e9b, 1, -58),
    (0x1ea0, 0x1efe, 2, 1),
    (0x1f08, 0x1f0f, 1, -8),
    (0x1f18, 0x1f1d, 1, -8),
    (0x1f28, 0x1f2f, 1, -8),
    (0x1f38, 0x1f3f, 1, -8),
    (0x1f48, 0x1f4d, 1, -8),
    (0x1f59, 0x1f5f, 2, -8),
    (0x1f68, 0x1f6f, 1, -8),
    (0x1fb8, 0x1fb9, 1, -8),
    (0x1fba, 0x1fbb, 1, -74),
    (0x1fbe, 0x1fbe, 1, -7173),
    (0x1fc8, 0x1fcb, 1, -86),
    (0x1fd8, 0x1fd9, 1, -8),
    (0x1fda, 0x1fdb, 1, -100),
    (0x1fe8, 0x1fe9, 1, -8),
    (0x1fea, 0x1feb, 1, -112),
    (0x1fec, 0x1fec, 1, -7),
    (0x1ff8, 0x1ff9, 1, -128),
    (0x1ffa, 0x1ffb, 1, -126),
    (0x2126, 0x2126, 1, -7517),
    (0x212a, 0x212a, 1, -8383),
    (0x212b, 0x212b, 1, -8262),
    (0x2132, 0x2132, 1, 28),
    (0x2160, 0x216f, 1, 16),
    (0x2183, 0x2183, 1, 1),
    (0x24b6, 0x24cf, 1, 26),
    (0x2c00, 0x2c2f, 1, 48),
    (0x2c60, 0x2c60, 1, 1),
    (0x2c62, 0x2c62, 1, -10743),
    (0x2c63, 0x2c63, 1, -3814),
    (0x2c64, 0x2c64, 1, -10727),
    (0x2c67, 0x2c6b, 2, 1),
    (0x2c6d, 0x2c6d, 1, -10780),
    (0x2c6e, 0x2c6e, 1, -10749),
    (0x2c6f, 0x2c6f, 1, -10783),
    (0x2c70, 0x2c70, 1, -10782),
    (0x2c72, 0x2c72, 1, 1),
    (0x2c75, 0x2c75, 1, 1),
    (0x2c7e, 0x2c7f, 1, -10815),
    (0x2c80, 0x2ce2, 2, 1),
    (0x2ceb, 0x2ced, 2, 1),
    (0x2cf2, 0x2cf2, 1, 1),
    (0xa640, 0xa66c, 2, 1),
    (0xa680, 0xa69a, 2, 1),
    (0xa722, 0xa72e, 2, 1),
    (0xa732, 0xa76e, 2, 1),
    (0xa779, 0xa77b, 2, 1),
    (0xa77d, 0xa77d, 1, -35332),
    (0xa77e, 0xa786, 2, 1),
    (0xa78b, 0xa78b, 1, 1),
    (0xa78d, 0xa78d, 1, -42280),
    (0xa790, 0xa792, 2, 1),
    (0xa796, 0xa7a8, 2, 1),
    (0xa7aa, 0xa7aa, 1, -42308),
    (0xa7ab, 0xa7ab, 1, -42319),
    (0xa7ac, 0xa7ac, 1, -42315),
    (0xa7ad, 0xa7ad, 1, -42305),
    (0xa7ae, 0xa7ae, 1, -42308),
    (0xa7b0, 0xa7b0, 1, -42258),
    (0xa7b1, 0xa7b1, 1, -42282),
    (0xa7b2, 0xa7b2, 1, -42261),
    (0xa7b3, 0xa7b3, 1, 928),
    (0xa7b4, 0xa7c2, 2, 1),
    (0xa7c4, 0xa7c4, 1, -48),
    (0xa7c5, 0xa7c5, 1, -42307),
    (0xa7c6, 0xa7c6, 1, -35384),
    (0xa7c7, 0xa7c9, 2, 1),
    (0xa7cb, 0xa7cb, 1, -42343),
    (0xa7cc, 0xa7da, 2, 1),
    (0xa7dc, 0xa7dc, 1, -42561),
    (0xa7f5, 0xa7f5, 1, 1),
    (0xab70, 0xabbf, 1, -38864),
    (0xff21, 0xff3a, 1, 32),
    (0x10400, 0x10427, 1, 40),
    (0x104b0, 0x104d3, 1, 40),
    (0x10570, 0x1057a, 1, 39),
    (0x1057c, 0x1058a, 1, 39),
    (0x1058c, 0x10592, 1, 39),
    (0x10594, 0x10595, 1, 39),
    (0x10c80, 0x10cb2, 1, 64),
    (0x10d50, 0x10d65, 1, 32),
    (0x118a0, 0x118bf, 1, 32),
    (0x16e40, 0x16e5f, 1, 32),
    (0x16ea0, 0x16eb8, 1, 27),
    (0x1e900, 0x1e921, 1, 34),
];

const CASE_FOLD_EXPANSIONS: &[(char, &str)] = &[
    ('\u{df}', "\u{73}\u{73}"),
    ('\u{130}', "\u{69}\u{307}"),
    ('\u{149}', "\u{2bc}\u{6e}"),
    ('\u{1f0}', "\u{6a}\u{30c}"),
    ('\u{390}', "\u{3b9}\u{308}\u{301}"),
    ('\u{3b0}', "\u{3c5}\u{308}\u{301}"),
    ('\u{587}', "\u{565}\u{582}"),
    ('\u{1e96}', "\u{68}\u{331}"),
    ('\u{1e97}', "\u{74}\u{308}"),
    ('\u{1e98}', "\u{77}\u{30a}"),
    ('\u{1e99}', "\u{79}\u{30a}"),
    ('\u{1e9a}', "\u{61}\u{2be}"),
    ('\u{1e9e}', "\u{73}\u{73}"),
    ('\u{1f50}', "\u{3c5}\u{313}"),
    ('\u{1f52}', "\u{3c5}\u{313}\u{300}"),
    ('\u{1f54}', "\u{3c5}\u{313}\u{301}"),
    ('\u{1f56}', "\u{3c5}\u{313}\u{342}"),
    ('\u{1f80}', "\u{1f00}\u{3b9}"),
    ('\u{1f81}', "\u{1f01}\u{3b9}"),
    ('\u{1f82}', "\u{1f02}\u{3b9}"),
    ('\u{1f83}', "\u{1f03}\u{3b9}"),
    ('\u{1f84}', "\u{1f04}\u{3b9}"),
    ('\u{1f85}', "\u{1f05}\u{3b9}"),
    ('\u{1f86}', "\u{1f06}\u{3b9}"),
    ('\u{1f87}', "\u{1f07}\u{3b9}"),
    ('\u{1f88}', "\u{1f00}\u{3b9}"),
    ('\u{1f89}', "\u{1f01}\u{3b9}"),
    ('\u{1f8a}', "\u{1f02}\u{3b9}"),
    ('\u{1f8b}', "\u{1f03}\u{3b9}"),
    ('\u{1f8c}', "\u{1f04}\u{3b9}"),
    ('\u{1f8d}', "\u{1f05}\u{3b9}"),
    ('\u{1f8e}', "\u{1f06}\u{3b9}"),
    ('\u{1f8f}', "\u{1f07}\u{3b9}"),
    ('\u{1f90}', "\u{1f20}\u{3b9}"),
    ('\u{1f91}', "\u{1f21}\u{3b9}"),
    ('\u{1f92}', "\u{1f22}\u{3b9}"),
    ('\u{1f93}', "\u{1f23}\u{3b9}"),
    ('\u{1f94}', "\u{1f24}\u{3b9}"),
    ('\u{1f95}', "\u{1f25}\u{3b9}"),
    ('\u{1f96}', "\u{1f26}\u{3b9}"),
    ('\u{1f97}', "\u{1f27}\u{3b9}"),
    ('\u{1f98}', "\u{1f20}\u{3b9}"),
    ('\u{1f99}', "\u{1f21}\u{3b9}"),
    ('\u{1f9a}', "\u{1f22}\u{3b9}"),
    ('\u{1f9b}', "\u{1f23}\u{3b9}"),
    ('\u{1f9c}', "\u{1f24}\u{3b9}"),
    ('\u{1f9d}', "\u{1f25}\u{3b9}"),
    ('\u{1f9e}', "\u{1f26}\u{3b9}"),
    ('\u{1f9f}', "\u{1f27}\u{3b9}"),
    ('\u{1fa0}', "\u{1f60}\u{3b9}"),
    ('\u{1fa1}', "\u{1f61}\u{3b9}"),
    ('\u{1fa2}', "\u{1f62}\u{3b9}"),
    ('\u{1fa3}', "\u{1f63}\u{3b9}"),
    ('\u{1fa4}', "\u{1f64}\u{3b9}"),
    ('\u{1fa5}', "\u{1f65}\u{3b9}"),
    ('\u{1fa6}', "\u{1f66}\u{3b9}"),
    ('\u{1fa7}', "\u{1f67}\u{3b9}"),
    ('\u{1fa8}', "\u{1f60}\u{3b9}"),
    ('\u{1fa9}', "\u{1f61}\u{3b9}"),
    ('\u{1faa}', "\u{1f62}\u{3b9}"),
    ('\u{1fab}', "\u{1f63}\u{3b9}"),
    ('\u{1fac}', "\u{1f64}\u{3b9}"),
    ('\u{1fad}', "\u{1f65}\u{3b9}"),
    ('\u{1fae}', "\u{1f66}\u{3b9}"),
    ('\u{1faf}', "\u{1f67}\u{3b9}"),
    ('\u{1fb2}', "\u{1f70}\u{3b9}"),
    ('\u{1fb3}', "\u{3b1}\u{3b9}"),
    ('\u{1fb4}', "\u{3ac}\u{3b9}"),
    ('\u{1fb6}', "\u{3b1}\u{342}"),
    ('\u{1fb7}', "\u{3b1}\u{342}\u{3b9}"),
    ('\u{1fbc}', "\u{3b1}\u{3b9}"),
    ('\u{1fc2}', "\u{1f74}\u{3b9}"),
    ('\u{1fc3}', "\u{3b7}\u{3b9}"),
    ('\u{1fc4}', "\u{3ae}\u{3b9}"),
    ('\u{1fc6}', "\u{3b7}\u{342}"),
    ('\u{1fc7}', "\u{3b7}\u{342}\u{3b9}"),
    ('\u{1fcc}', "\u{3b7}\u{3b9}"),
    ('\u{1fd2}', "\u{3b9}\u{308}\u{300}"),
    ('\u{1fd3}', "\u{3b9}\u{308}\u{301}"),
    ('\u{1fd6}', "\u{3b9}\u{342}"),
    ('\u{1fd7}', "\u{3b9}\u{308}\u{342}"),
    ('\u{1fe2}', "\u{3c5}\u{308}\u{300}"),
    ('\u{1fe3}', "\u{3c5}\u{308}\u{301}"),
    ('\u{1fe4}', "\u{3c1}\u{313}"),
    ('\u{1fe6}', "\u{3c5}\u{342}"),
    ('\u{1fe7}', "\u{3c5}\u{308}\u{342}"),
    ('\u{1ff2}', "\u{1f7c}\u{3b9}"),
    ('\u{1ff3}', "\u{3c9}\u{3b9}"),
    ('\u{1ff4}', "\u{3ce}\u{3b9}"),
    ('\u{1ff6}', "\u{3c9}\u{342}"),
    ('\u{1ff7}', "\u{3c9}\u{342}\u{3b9}"),
    ('\u{1ffc}', "\u{3c9}\u{3b9}"),
    ('\u{fb00}', "\u{66}\u{66}"),
    ('\u{fb01}', "\u{66}\u{69}"),
    ('\u{fb02}', "\u{66}\u{6c}"),
    ('\u{fb03}', "\u{66}\u{66}\u{69}"),
    ('\u{fb04}', "\u{66}\u{66}\u{6c}"),
    ('\u{fb05}', "\u{73}\u{74}"),
    ('\u{fb06}', "\u{73}\u{74}"),
    ('\u{fb13}', "\u{574}\u{576}"),
    ('\u{fb14}', "\u{574}\u{565}"),
    ('\u{fb15}', "\u{574}\u{56b}"),
    ('\u{fb16}', "\u{57e}\u{576}"),
    ('\u{fb17}', "\u{574}\u{56d}"),
];

fn fold_case(c: char, out: &mut String) {
    if let Ok(i) = CASE_FOLD_EXPANSIONS.binary_search_by_key(&c, |&(c, _)| c) {
        out.push_str(CASE_FOLD_EXPANSIONS[i].1);
        return;
    }
    let scalar = u32::from(c);
    let at = CASE_FOLD_RANGES.partition_point(|&(start, _, _, _)| start <= scalar);
    if let Some(i) = at.checked_sub(1) {
        let (start, end, stride, delta) = CASE_FOLD_RANGES[i];
        if scalar <= end && (scalar - start).is_multiple_of(stride) {
            out.push(
                char::from_u32(scalar.wrapping_add_signed(delta))
                    .expect("case folding maps to Unicode scalars"),
            );
            return;
        }
    }
    out.push(c);
}

/// Full default Unicode case folding followed by NFC per component
/// (`module.path.case-collision`). Turkic-only mappings are excluded.
fn folded_path(path: &str) -> String {
    path.split('.')
        .map(|part| {
            let mut folded = String::new();
            for c in part.chars() {
                fold_case(c, &mut folded);
            }
            if folded.is_ascii() {
                folded
            } else {
                hd_syntax::normalize_nfc(&folded)
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn rooted_path(root: &str, file: &str) -> String {
    let below = module_below(file);
    if below.is_empty() {
        root.to_owned()
    } else {
        format!("{root}.{below}")
    }
}

/// Each package's module root: the identifier form of its name, unique
/// among the packages. Packages are told apart by identity, not by name
/// (`module.dep.identity`, `module.package.no-sharing`), so the second and
/// later packages of one identifier get `IDENT$N`, the `N`th of them, a
/// segment no source spells. The root package claims its identifier
/// first, then the last package (std, in a build), then the others in
/// order.
fn module_roots(packages: &[PackageIn<'_>]) -> Vec<String> {
    let n = packages.len();
    let mut roots = vec![String::new(); n];
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let claims = (0..n.min(1))
        .chain((1..n).rev().take(1))
        .chain(1..n.saturating_sub(1));
    for i in claims {
        let ident = package_ident(packages[i].name);
        let count = seen.entry(ident.clone()).or_insert(0);
        *count += 1;
        roots[i] = if *count == 1 {
            ident
        } else {
            format!("{ident}${count}")
        };
    }
    roots
}

impl ModuleTable {
    /// Discovery (§4.7) of one package.
    #[must_use]
    pub fn discover(package: &str, sources: &dyn SourceSet) -> Self {
        Self::discover_all(&[PackageIn {
            name: package,
            identity: package,
            sources,
            scope: Scope::All,
            requires: Vec::new(),
            entries: Vec::new(),
            dev_requires: Vec::new(),
        }])
    }

    /// Discovery (§4.7) of the root package (first) and the packages it
    /// reaches: every file in a package's scope is a module, its path from
    /// `module_path`, where `x/mod.hd` is module `x`. Each module starts as
    /// its own unit, each package's test modules as one; the module graph
    /// groups them ([`ModuleGraph::build`]).
    #[must_use]
    pub fn discover_all(packages: &[PackageIn<'_>]) -> Self {
        let roots = module_roots(packages);
        let mut t = ModuleTable {
            package: packages.first().map_or("", |p| p.name).to_owned(),
            packages: packages.iter().map(|p| p.name.to_owned()).collect(),
            identities: packages.iter().map(|p| p.identity.to_owned()).collect(),
            requires: packages.iter().map(|p| p.requires.clone()).collect(),
            dev_requires: packages.iter().map(|p| p.dev_requires.clone()).collect(),
            ..Self::default()
        };
        let mut units: BTreeMap<String, (u16, Vec<ModuleId>)> = BTreeMap::new();
        let mut folded_seen: BTreeMap<String, usize> = BTreeMap::new();
        for (pi, p) in packages.iter().enumerate() {
            let pi = u16::try_from(pi).expect("packages");
            let mut entries = p.sources.list();
            entries.sort_stable_by(|a, b| a.path.cmp(&b.path));
            if p.scope == Scope::Library {
                entries.retain(|e| {
                    matches!(Root::of(&e.path), (Root::Source, rest) if rest != "main.hd")
                        && !e.path.ends_with("_test.hd")
                });
            }
            let found = u64::try_from(entries.len()).unwrap_or(u64::MAX);
            hd_base::work::add(hd_base::work::Counter::DiscoveredFiles, found);
            let mut dirs = std::collections::BTreeSet::new();
            for e in &entries {
                let mut d = e.path.as_str();
                while let Some((parent, _)) = d.rsplit_once('/') {
                    dirs.insert(parent.to_owned());
                    d = parent;
                }
            }
            let root = roots[usize::from(pi)].clone();
            // A file of a package whose name another package shares is
            // named by the package's identity.
            let ident = package_ident(p.name);
            let shown = if packages
                .iter()
                .enumerate()
                .any(|(j, o)| j != usize::from(pi) && package_ident(o.name) == ident)
            {
                p.identity
            } else {
                p.name
            };
            for e in &entries {
                let path = rooted_path(&root, &e.path);
                let executable = Root::of(&e.path).0 == Root::Source
                    && p.entries.contains(&module_below(&e.path));
                let id = ModuleId::from_raw(u32::try_from(t.modules.len()).expect("modules"));
                let stem = e.path.trim_end_matches(".hd");
                // The test unit (`crates/hd_resolve/DESIGN.md` §4.8): every
                // test module of a package, wherever its file lies, is one
                // unit, after the units its uses reach; so no library unit
                // holds test code (`module.cycle.test-code`). Any other
                // module starts as its own unit.
                let unit = if !executable && role_of(&e.path) == Role::Test {
                    format!("{root}.$tests")
                } else {
                    path.clone()
                };
                units.entry(unit).or_insert((pi, Vec::new())).1.push(id);
                let file = FileId::from_raw(id.raw());
                let beside = match Root::of(&e.path) {
                    (Root::Test | Root::Task, rest) => !rest.contains('/') && dirs.contains(stem),
                    _ => false,
                };
                if pi == 0 && e.path == "src/mod.hd" {
                    // `module.path.no-root-mod`.
                    t.problems.push((
                        file,
                        Code::ReservedModuleName,
                        "`src/mod.hd` is reserved: the package root module is `src/lib.hd`; rename it `src/lib.hd`"
                            .to_owned(),
                    ));
                } else if pi == 0 && (e.path == "src/pkg.hd" || e.path == "src/pkg/mod.hd") {
                    // `module.path.reserved-pkg`.
                    t.problems.push((
                        file,
                        Code::ReservedModuleName,
                        format!(
                            "`{}` is reserved: `pkg` names the package root module `src/lib.hd`",
                            e.path
                        ),
                    ));
                } else if beside {
                    // `module.test.integration.beside-directory`, `cli.task.beside-directory`.
                    t.problems.push((
                        file,
                        Code::DuplicateModuleName,
                        format!(
                            "`{}` lies beside the directory `{stem}/`, and both are one module; move it to `{stem}/mod.hd`",
                            e.path
                        ),
                    ));
                } else if role_of(&e.path) == Role::Lib
                    && let Some(bad) = invalid_module_component(&e.path)
                {
                    // `module.path.identifier`: test code keeps its file
                    // names (integration programs have no module path), so
                    // only library modules are checked.
                    t.problems.push((
                        file,
                        Code::InvalidModulePath,
                        format!(
                            "`{}` is not a module path: `{bad}` is not an identifier",
                            e.path
                        ),
                    ));
                }
                let key = folded_path(&path);
                let earlier = folded_seen.get(&key).copied();
                folded_seen.entry(key).or_insert(t.modules.len());
                match t.by_path.entry(path.clone()) {
                    std::collections::btree_map::Entry::Vacant(v) => {
                        v.insert(id);
                        if let Some(first) = earlier {
                            // `module.path.case-collision`.
                            t.problems.push((
                                file,
                                Code::DuplicateModuleName,
                                format!(
                                    "`{}` and `{}` collide after case folding and NFC normalization, so both name one module",
                                    t.sources[first].1, e.path
                                ),
                            ));
                        }
                    }
                    std::collections::btree_map::Entry::Occupied(o) => {
                        // `module.path.unique`; a file reported above, as
                        // beside its directory, is not reported twice.
                        let first = o.get().idx();
                        let flagged = t
                            .problems
                            .iter()
                            .any(|(f, _, _)| f.idx() == first || *f == file);
                        if !flagged {
                            t.problems.push((
                                file,
                                Code::DuplicateModuleName,
                                format!(
                                    "`{}` and `{}` are both module `{path}`",
                                    t.sources[first].1, e.path
                                ),
                            ));
                        }
                    }
                }
                t.files.push(if pi == 0 {
                    e.path.clone()
                } else {
                    format!("<{shown}>/{}", e.path)
                });
                t.sources.push((pi, e.path.clone()));
                t.stamps.push(e.stamp);
                let floor = match Root::of(&e.path).0.segment() {
                    Some(seg) => format!("{root}.{seg}"),
                    None => root.clone(),
                };
                t.modules.push(Module {
                    id,
                    file,
                    base: if is_root_file(&e.path) {
                        floor.clone()
                    } else {
                        path.clone()
                    },
                    path,
                    unit: UnitId::NONE,
                    role: if executable {
                        Role::Exe
                    } else {
                        role_of(&e.path)
                    },
                    package: pi,
                    floor,
                    entry: is_entry(&e.path) || executable,
                    published: false,
                });
            }
        }
        t.roots = roots;
        for (i, (path, (package, mods))) in units.into_iter().enumerate() {
            let id = UnitId::from_raw(u32::try_from(i).expect("units"));
            for &m in &mods {
                t.modules[m.idx()].unit = id;
            }
            t.units.push(Unit {
                id,
                path,
                modules: mods,
                package,
            });
        }
        t
    }

    #[must_use]
    pub fn module(&self, path: &str) -> Option<ModuleId> {
        self.by_path.get(path).copied()
    }

    /// Whether a `use` may name the module at `path`: it exists and is not
    /// its own program (`module.path.main-no-use`,
    /// `module.test.integration.program-use`).
    #[must_use]
    pub fn usable(&self, path: &str) -> bool {
        self.module(path)
            .is_some_and(|m| !self.modules[m.idx()].entry)
    }

    /// Whether the module at `path` is one its parent re-exports; `None`
    /// when no module has that path.
    #[must_use]
    pub fn published(&self, path: &str) -> Option<bool> {
        self.module(path).map(|m| self.modules[m.idx()].published)
    }

    /// The module paths below `path`, in path order: a range of the path
    /// index, O(log modules + the modules below).
    pub fn modules_below<'a>(&'a self, path: &str) -> impl Iterator<Item = &'a str> + 'a {
        // `/` follows `.` in byte order, so the range holds `path.` and
        // every longer path that starts with it.
        let lo = format!("{path}.");
        let hi = format!("{path}/");
        self.by_path.range(lo..hi).map(|(p, _)| p.as_str())
    }

    /// What the use roots of module `m` name.
    #[must_use]
    pub fn use_roots(&self, m: ModuleId) -> UseRoots {
        let module = &self.modules[m.idx()];
        let package = usize::from(module.package);
        // An integration test, a shared test module or a task may use every
        // dev dependency, a unit test module those that do not depend back
        // on the package, other code none (`module.test.dev-dependency`,
        // `module.test.cyclic-dev-unit`, `cli.task.dev-dependencies`).
        let root = Root::of(&self.files[m.idx()]).0;
        let unit_test = root == Root::Source;
        let access = match module.role {
            // A REPL session may use the dev dependencies
            // (`cli.repl.package.dependencies`).
            _ if root == Root::Repl => DevAccess::All,
            Role::Task => DevAccess::All,
            Role::Test if unit_test => DevAccess::Unit,
            Role::Test => DevAccess::All,
            Role::Lib | Role::Exe => DevAccess::None,
        };
        let ident = |p: u16| self.roots[usize::from(p)].clone();
        UseRoots {
            doc_test: module.path.contains(".$tests.$doc"),
            pkg: self.roots[package].clone(),
            base: module.base.clone(),
            floor: module.floor.clone(),
            deps: self.requires[package]
                .iter()
                .map(|(key, p)| (package_ident(key), ident(*p)))
                .collect(),
            dev: self
                .dev_requires
                .get(package)
                .into_iter()
                .flatten()
                .map(|(key, p)| {
                    (
                        package_ident(key),
                        ident(*p),
                        self.reaches(*p, module.package),
                    )
                })
                .collect(),
            access,
        }
    }

    /// How user text shows each module root that differs from its
    /// package's identifier, or whose package shares its name with another,
    /// sorted by root ([`show_roots`]). A shared name's key is the one the
    /// root package's manifest names it by, else the first requiring
    /// package's, in package order; the root package itself has none.
    /// Cost: O(packages + requirements), once per build.
    #[must_use]
    pub fn shown_roots(&self) -> Vec<ShownRoot> {
        let idents: Vec<String> = self.packages.iter().map(|p| package_ident(p)).collect();
        let mut sharing: hd_base::HashMap<&str, u32> = hd_base::HashMap::default();
        for ident in &idents {
            *sharing.entry(ident.as_str()).or_default() += 1;
        }
        let mut keys: Vec<Option<&str>> = vec![None; idents.len()];
        let root_edges = self
            .requires
            .first()
            .into_iter()
            .chain(self.dev_requires.first());
        for (key, p) in root_edges.chain(self.requires.iter().skip(1)).flatten() {
            keys[usize::from(*p)].get_or_insert(key.as_str());
        }
        let mut shown: Vec<ShownRoot> = self
            .roots
            .iter()
            .enumerate()
            .filter_map(|(p, root)| {
                let ident = &idents[p];
                let key = keys[p].filter(|_| p != 0 && sharing[ident.as_str()] > 1);
                (root != ident || key.is_some()).then(|| ShownRoot {
                    root: root.clone(),
                    ident: ident.clone(),
                    key: key.map(str::to_owned),
                })
            })
            .collect();
        hd_base::SliceSort::sort_stable_by(&mut shown[..], |a, b| a.root.cmp(&b.root));
        shown
    }

    /// Whether package `from` reaches package `to` through requirements.
    fn reaches(&self, from: u16, to: u16) -> bool {
        let mut seen = vec![false; self.packages.len()];
        let mut stack = vec![from];
        while let Some(p) = stack.pop() {
            if p == to {
                return true;
            }
            if !std::mem::replace(&mut seen[usize::from(p)], true) {
                stack.extend(self.requires[usize::from(p)].iter().map(|(_, q)| *q));
            }
        }
        false
    }

    /// Each cycle of the package graph (`module.cycle.package`): package
    /// indices from its least member, found depth-first in package order.
    #[must_use]
    pub fn package_cycles(&self) -> Vec<Vec<u16>> {
        fn visit(
            p: u16,
            requires: &[Vec<(String, u16)>],
            state: &mut [u8],
            path: &mut Vec<u16>,
            out: &mut Vec<Vec<u16>>,
        ) {
            match state[usize::from(p)] {
                2 => return,
                1 => {
                    let start = path.iter().position(|&q| q == p).unwrap_or(0);
                    let mut cycle = path[start..].to_vec();
                    let least = cycle
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, q)| **q)
                        .map_or(0, |(i, _)| i);
                    cycle.rotate_left(least);
                    if !out.contains(&cycle) {
                        out.push(cycle);
                    }
                    return;
                }
                _ => {}
            }
            state[usize::from(p)] = 1;
            path.push(p);
            for (_, q) in &requires[usize::from(p)] {
                visit(*q, requires, state, path, out);
            }
            path.pop();
            state[usize::from(p)] = 2;
        }
        let mut state = vec![0u8; self.packages.len()];
        let mut out = Vec::new();
        for p in 0..self.packages.len() {
            let p = u16::try_from(p).expect("packages");
            visit(p, &self.requires, &mut state, &mut Vec::new(), &mut out);
        }
        out
    }

    /// The unit whose path is `path`. Units are in path order, so this is
    /// a binary search.
    #[must_use]
    pub fn unit_at(&self, path: &str) -> Option<UnitId> {
        self.units
            .binary_search_by(|f| f.path.as_str().cmp(path))
            .ok()
            .map(|i| self.units[i].id)
    }

    /// The unit of a module path, if the module exists.
    #[must_use]
    pub fn unit_of_module(&self, path: &str) -> Option<UnitId> {
        self.module(path).map(|m| self.modules[m.idx()].unit)
    }

    /// The module a `use` path names: its longest prefix that is a module.
    #[must_use]
    pub fn module_of_use(&self, use_path: &str) -> Option<ModuleId> {
        let mut p = use_path.split(".{").next().unwrap_or(use_path).trim();
        loop {
            if let Some(m) = self.module(p) {
                return Some(m);
            }
            p = p.rsplit_once('.')?.0;
        }
    }
}

/// One `use` a module makes, its root resolved: what the module graph
/// reads of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UseRef {
    /// The absolute path up to its group: `app.shop` for
    /// `use pkg.shop.{x}`, `app.shop.x` for `use pkg.shop.x`.
    pub path: String,
    pub grouped: bool,
    pub public: bool,
    /// Each grouped name, with the local name it binds.
    pub names: Vec<(String, String)>,
    /// Its index among the module's written `use` lines; `None` for an
    /// implicit use: a prelude row, the test runtime, a REPL session.
    pub line: Option<u32>,
}

/// A loop the sibling rule forbids (`module.cycle.siblings`), as its
/// diagnostic shows it (`module.cycle.diagnostic.*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleLoop {
    /// The modules of its strongly connected group.
    pub modules: usize,
    /// The edges shown, each as (module, its use line, the module it
    /// names): a shortest path from the group's first module `u`, in path
    /// order, that is no sibling of some module of the group, to the first
    /// such module `v`, then one back. The last edge enters `u` and is the
    /// one reported.
    pub walk: Vec<(ModuleId, u32, ModuleId)>,
    /// The declarations to move and the module they are in: those of the
    /// shown edge between two modules that are no siblings whose `use`
    /// line names the fewest.
    pub help: (ModuleId, Vec<String>),
}

/// A policy edge: the module a use names, the first such use line, and
/// the declarations that line names in it.
pub type PolicyEdge = (ModuleId, u32, Vec<String>);

/// The module graph. Two edge sets over the modules:
/// - the dependency edges go to the module each use names, `pub use`,
///   the prelude's rows, the test runtime and a REPL session included.
///   They order initialization and group the compile units, so nothing is
///   read before it is set. A facade's own `pub use` edge reaches the
///   module that declares a name it re-exports, and naming a module makes
///   the implementations it holds visible, std's implementations for
///   primitives among them (`trait.own.module.inherent.home`). A written
///   single use of a module also has one to the module's parent, whose
///   exports its binding reads (`module.use.ambiguous`), unless the
///   parent exports no item at all: it declares nothing, and its only
///   `pub use` lines publish its own children. Such a facade, std's root
///   among them, holds no name the use could also mean, and an edge to it
///   would join the user to whatever the facade's own unit depends on;
///   A written hidden-module use also depends on the facade above its
///   first private prefix, whose exports its exact repair reads
///   (`module.vis.parent.fix`). Both binding queries use the same parent
///   dependency machinery after publication facts are complete;
/// - the policy edges (`module.cycle.edge`) are the written library uses
///   of one package, a `pub use` making none: the sibling rule
///   (`module.cycle.siblings`) judges their loops.
///
/// Cost: O(modules + uses + written path-prefix lookups) for the edges,
/// at most two candidate parent edges per written use, one Tarjan walk over the units
/// and one over the policy edges, and a breadth-first search inside each
/// forbidden group.
#[derive(Clone, Debug, Default)]
pub struct ModuleGraph {
    /// Per module: the modules it depends on, sorted, itself left out.
    pub deps: Vec<Vec<ModuleId>>,
    /// Per module: the edges the loop rule judges (`module.cycle.edge`),
    /// sorted.
    pub policy: Vec<Vec<PolicyEdge>>,
    /// Per unit: the units it uses, sorted.
    pub uses: Vec<Vec<UnitId>>,
    /// Units in dependency order: every unit after the units it uses.
    pub order: Vec<UnitId>,
    /// Longest path to a sink: the interface task's priority
    /// (`crates/hd_sched/DESIGN.md` §6.3).
    pub height: Vec<u32>,
    /// Each forbidden loop, its group's first module in path order.
    pub loops: Vec<ModuleLoop>,
    /// Nodes entered plus edges followed, for cost tests.
    pub work: u64,
}

impl ModuleGraph {
    /// Builds the graph from each module's uses and groups `table`'s units
    /// into its strongly connected components. `declares` tells, per
    /// module, whether its text may declare an item: `false` only when
    /// every code line is a `use` line.
    pub fn build(table: &mut ModuleTable, uses: &[Vec<UseRef>], declares: &[bool]) -> Self {
        let n = table.modules.len();
        let mut g = ModuleGraph {
            deps: vec![Vec::new(); n],
            policy: vec![Vec::new(); n],
            ..Self::default()
        };
        let mut child = String::new();
        let mut published = vec![false; n];
        let mut exports_items: Vec<bool> = (0..n)
            .map(|m| declares.get(m).copied().unwrap_or(true))
            .collect();
        // Publication facts must precede dependency edges: a private-use
        // repair reads the facade above its first hidden prefix.
        // Cost: one pass over public uses and their written names.
        for (m, list) in uses.iter().enumerate() {
            let path = &table.modules[m].path;
            for u in list.iter().filter(|u| u.public) {
                if u.grouped && u.path == *path {
                    for (name, _) in &u.names {
                        child.clear();
                        child.push_str(path);
                        child.push('.');
                        child.push_str(name);
                        if let Some(module) = table.module(&child) {
                            published[module.idx()] = true;
                        } else {
                            exports_items[m] = true;
                        }
                    }
                } else {
                    exports_items[m] = true;
                }
            }
        }
        for (module, &published) in table.modules.iter_mut().zip(&published) {
            module.published = published;
        }
        let mut namespace_roots = vec![None; table.roots.len()];
        let mut named: Vec<(ModuleId, Option<Vec<String>>)> = Vec::new();
        for (m, list) in uses.iter().enumerate() {
            let module = &table.modules[m];
            let test = module.role == Role::Test;
            let p = &mut g.policy[m];
            let deps = &mut g.deps[m];
            for u in list {
                // The module the use names: for a grouped use, its path's;
                // else the module it names, or the one holding the
                // declaration it names. With the names its `use` line writes
                // there, `None` for a namespace.
                named.clear();
                // The two binding queries share dependency-edge machinery:
                // a namespace can clash with its parent's item, and a hidden
                // path can be repaired by the facade above its hidden prefix.
                // Neither is a written policy edge. At most two parents per
                // written use; hidden_prefix visits its path segments once.
                if u.line.is_some() {
                    let namespace = !u.grouped && table.module(&u.path).is_some();
                    let ambiguous = namespace
                        .then(|| u.path.rsplit_once('.').and_then(|(p, _)| table.module(p)))
                        .flatten();
                    // A namespace has no declaration repair; only its
                    // ambiguity query above reads a facade's exports.
                    let repair = if namespace {
                        None
                    } else {
                        let segments: Vec<&str> = u.path.split('.').collect();
                        hidden_prefix(&module.path, &segments, |p| {
                            table.module(p).map(|id| table.modules[id.idx()].published)
                        })
                        .and_then(|hidden| table.module(&segments[..hidden - 1].join(".")))
                    };
                    for above in ambiguous.into_iter().chain(repair) {
                        if exports_items[above.idx()]
                            && above.idx() != m
                            && (test || table.modules[above.idx()].role != Role::Test)
                        {
                            g.work += 1;
                            deps.push(above);
                        }
                    }
                }
                if u.grouped {
                    let Some(t) = table.module(&u.path) else {
                        continue;
                    };
                    // A module's own `pub use M.{child}` publishes the child
                    // (`module.use.facade.module`); it reads nothing of it and
                    // makes no edge. Every other grouped name is a declaration
                    // of the group's module (`module.use.grouped`).
                    let mut decls = Vec::new();
                    for (name, _) in &u.names {
                        child.clear();
                        child.push_str(&u.path);
                        child.push('.');
                        child.push_str(name);
                        if !u.public || u.path != module.path || table.module(&child).is_none() {
                            decls.push(name.clone());
                        }
                    }
                    named.push((t, Some(decls)));
                } else if let Some(t) = table.module(&u.path) {
                    let package = usize::from(table.modules[t.idx()].package);
                    if u.line.is_some() && u.path == table.roots[package] {
                        namespace_roots[package] = Some(t);
                    }
                    named.push((t, None));
                } else if let Some((parent, last)) = u.path.rsplit_once('.')
                    && let Some(t) = table.module(parent)
                {
                    named.push((t, Some(vec![last.to_owned()])));
                } else {
                    continue;
                }
                for (named, written) in named.drain(..) {
                    g.work += 1;
                    let target = &table.modules[named.idx()];
                    // Only test code may use a test module; another use is
                    // an error of its own and makes no edge.
                    if named.idx() == m || (!test && target.role == Role::Test) {
                        continue;
                    }
                    deps.push(named);
                    if let Some(line) = u.line
                        && !u.public
                        && !test
                        && target.package == module.package
                    {
                        p.push((named, line, written.unwrap_or_default()));
                    }
                }
            }
            deps.sort_stable_by_key(|d| d.raw());
            deps.dedup();
            // The first line naming each module makes its edge.
            p.sort_stable_by_key(|e| (e.0.raw(), e.1));
            p.dedup_by(|b, a| a.0 == b.0);
        }
        // An imported package namespace qualifies its library modules.
        // Share their interface prerequisites at the root, not at every
        // importer. These are not written source-use policy edges.
        // Cost: one module scan and at most one edge per library module,
        // independent of the number of imports of the same namespace.
        let mut namespace_uses = Vec::new();
        if namespace_roots.iter().any(Option::is_some) {
            for root in namespace_roots.iter().flatten() {
                let uses = g.deps[root.idx()].clone();
                g.work += uses.len() as u64;
                namespace_uses.push((*root, uses));
            }
            for (m, module) in table.modules.iter().enumerate() {
                g.work += 1;
                if let Some(root) = namespace_roots[usize::from(module.package)]
                    && m != root.idx()
                    && module.role == Role::Lib
                    && !module.entry
                {
                    g.deps[root.idx()].push(module.id);
                    g.work += 1;
                }
            }
            for root in namespace_roots.into_iter().flatten() {
                g.deps[root.idx()].sort_stable_by_key(|module| module.raw());
                g.deps[root.idx()].dedup();
            }
        }
        g.group_units(table);
        // Namespace children are interface prerequisites, not implicit
        // initializers. Keep the original module-use edges for execution.
        for (root, uses) in namespace_uses {
            g.deps[root.idx()] = uses;
        }
        g.find_loops(table);
        g
    }

    /// Makes each strongly connected group of units one unit, in path
    /// order, and orders the units.
    fn group_units(&mut self, table: &mut ModuleTable) {
        let nf = table.units.len();
        let deps = &self.deps;
        let sccs = {
            let t = &*table;
            hd_base::scc::sccs(nf, |f, out| {
                for m in &t.units[f as usize].modules {
                    out.extend(deps[m.idx()].iter().map(|d| t.modules[d.idx()].unit.raw()));
                }
            })
        };
        self.work += sccs.work;
        // A unit takes the path and package of its first member: units
        // stay in path order.
        let mut new_id = vec![u32::MAX; sccs.len()];
        let old = std::mem::take(&mut table.units);
        for (f, unit) in old.into_iter().enumerate() {
            let c = sccs.comp[f] as usize;
            let Unit {
                path,
                modules,
                package,
                ..
            } = unit;
            if new_id[c] == u32::MAX {
                new_id[c] = u32::try_from(table.units.len()).expect("units");
                table.units.push(Unit {
                    id: UnitId::from_raw(new_id[c]),
                    path,
                    modules: Vec::new(),
                    package,
                });
            }
            table.units[new_id[c] as usize].modules.extend(modules);
        }
        for unit in &mut table.units {
            unit.modules.sort_stable_by_key(|m| m.raw());
            for m in &unit.modules {
                table.modules[m.idx()].unit = unit.id;
            }
        }
        let units = table.units.len();
        self.uses = vec![Vec::new(); units];
        for (m, deps) in self.deps.iter().enumerate() {
            let from = table.modules[m].unit;
            let out = &mut self.uses[from.idx()];
            out.extend(
                deps.iter()
                    .map(|d| table.modules[d.idx()].unit)
                    .filter(|f| *f != from),
            );
        }
        for out in &mut self.uses {
            out.sort_stable_by_key(|f| f.raw());
            out.dedup();
        }
        // Tarjan finishes each component after every one it reaches.
        self.order = (0..sccs.len())
            .map(|c| UnitId::from_raw(new_id[c]))
            .collect();
        self.height = vec![0; units];
        for &f in &self.order {
            let h = self.uses[f.idx()]
                .iter()
                .map(|u| self.height[u.idx()] + 1)
                .max()
                .unwrap_or(0);
            self.height[f.idx()] = h;
        }
    }

    /// The groups the sibling rule forbids (`module.cycle.siblings`):
    /// strongly connected groups of the policy edges that no sibling group
    /// holds. Module P's sibling group is P and its children, so a module
    /// is in its parent's group and its own: a group of the graph is legal
    /// when one of its first module's two groups holds every module, each
    /// asked by a parent lookup.
    fn find_loops(&mut self, table: &ModuleTable) {
        let n = table.modules.len();
        let policy = &self.policy;
        let sccs = hd_base::scc::sccs(n, |m, out| {
            out.extend(policy[m as usize].iter().map(|e| e.0.raw()));
        });
        self.work += sccs.work;
        let path = |m: ModuleId| table.modules[m.idx()].path.as_str();
        let parent = |m: ModuleId| path(m).rsplit_once('.').map_or("", |(p, _)| p);
        // Whether `m` is in the sibling group of the module at `p`.
        let in_group = |m: ModuleId, p: &str| path(m) == p || parent(m) == p;
        let siblings = |a: ModuleId, b: ModuleId| {
            parent(a) == parent(b) || parent(a) == path(b) || parent(b) == path(a)
        };
        for c in 0..sccs.len() {
            if sccs.members(c).len() < 2 {
                continue;
            }
            let mut members: Vec<ModuleId> = sccs
                .members(c)
                .iter()
                .map(|&m| ModuleId::from_raw(m))
                .collect();
            let first = members[0];
            if [parent(first), path(first)]
                .iter()
                .any(|p| members.iter().all(|m| in_group(*m, p)))
            {
                continue;
            }
            members.sort_stable_by_key(|m| m.raw());
            // In a tree, sibling groups that meet pairwise share a member
            // group, so some two modules of a forbidden group are no
            // siblings. A module's siblings in the group are those of its
            // parent's group and its own, counted per parent: linear.
            let mut children: HashMap<&str, usize> = HashMap::default();
            let mut paths: hd_base::HashSet<&str> = hd_base::HashSet::default();
            for &m in &members {
                *children.entry(parent(m)).or_default() += 1;
                paths.insert(path(m));
            }
            let count = |p: &str| children.get(p).copied().unwrap_or(0);
            let sibling_count = |m: ModuleId| {
                count(parent(m)) + count(path(m)) + usize::from(paths.contains(parent(m)))
            };
            let Some(u) = members
                .iter()
                .copied()
                .find(|&m| sibling_count(m) < members.len())
            else {
                continue;
            };
            let Some(v) = members.iter().copied().find(|&v| !siblings(u, v)) else {
                continue;
            };
            let inside = |m: ModuleId| sccs.comp[m.idx()] as usize == c;
            let mut walk = self.shortest_path(u, v, &inside);
            walk.extend(self.shortest_path(v, u, &inside));
            // The edge between two modules that are no siblings whose
            // `use` line names the fewest declarations; a namespace use
            // names none, so it is taken last. On a tie, the reported
            // edge, then the first shown.
            let names = |&(from, _, to): &(ModuleId, u32, ModuleId)| {
                self.edge(from, to).map_or(&[][..], |e| &e.2[..])
            };
            let count = |e: &(ModuleId, u32, ModuleId)| match names(e).len() {
                0 => usize::MAX,
                k => k,
            };
            let last = walk.len().saturating_sub(1);
            let pick = std::iter::once(last)
                .chain(0..last)
                .filter(|&i| !siblings(walk[i].0, walk[i].2))
                .min_by_key(|&i| count(&walk[i]))
                .unwrap_or(last);
            let help = walk
                .get(pick)
                .map_or((u, Vec::new()), |e| (e.2, names(e).to_vec()));
            self.loops.push(ModuleLoop {
                modules: members.len(),
                walk,
                help,
            });
        }
        self.loops
            .sort_stable_by_key(|l| l.walk.last().map_or(0, |e| e.2.raw()));
    }

    /// The policy edge from `from` to `to`.
    fn edge(&self, from: ModuleId, to: ModuleId) -> Option<&PolicyEdge> {
        let p = &self.policy[from.idx()];
        p.binary_search_by_key(&to.raw(), |e| e.0.raw())
            .ok()
            .map(|i| &p[i])
    }

    /// A shortest path of policy edges from `a` to `b` through modules
    /// `inside` accepts, each edge as (module, use line, module reached).
    /// Breadth-first over edges in path order; the parent map is the
    /// visited set, so the cost is the group's size.
    fn shortest_path(
        &mut self,
        a: ModuleId,
        b: ModuleId,
        inside: &dyn Fn(ModuleId) -> bool,
    ) -> Vec<(ModuleId, u32, ModuleId)> {
        let mut parent: HashMap<ModuleId, (ModuleId, u32)> = HashMap::default();
        let mut queue = std::collections::VecDeque::from([a]);
        while let Some(at) = queue.pop_front() {
            for &(to, line, _) in &self.policy[at.idx()] {
                self.work += 1;
                if to == a || !inside(to) || parent.contains_key(&to) {
                    continue;
                }
                parent.insert(to, (at, line));
                if to == b {
                    let mut path = Vec::new();
                    let mut x = b;
                    while x != a {
                        let (p, line) = parent[&x];
                        path.push((p, line, x));
                        x = p;
                    }
                    path.reverse();
                    return path;
                }
                queue.push_back(to);
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MemorySources, ModuleGraph, ModuleId, ModuleTable, PackageIn, Scope, UseRef, UseRootError,
        hidden_prefix, parse_manifest,
    };

    fn collisions(files: &[&str]) -> Vec<(String, hd_diag::Code)> {
        let mut s = MemorySources::default();
        for f in files {
            s.insert(f, "");
        }
        let t = ModuleTable::discover("shop", &s);
        t.problems
            .iter()
            .map(|(f, c, _)| (t.files[f.idx()].clone(), *c))
            .collect()
    }

    /// `module.path.case-collision`: paths that differ only by case.
    #[test]
    fn paths_that_differ_by_case_collide() {
        let dup = hd_diag::Code::DuplicateModuleName;
        assert_eq!(
            collisions(&["src/Foo.hd", "src/foo.hd"]),
            [("src/foo.hd".to_owned(), dup)]
        );
        assert_eq!(
            collisions(&["src/a/B/c.hd", "src/a/b/c.hd"]),
            [("src/a/b/c.hd".to_owned(), dup)]
        );
        assert_eq!(
            collisions(&["tests/Foo.hd", "tests/foo.hd"]),
            [("tests/foo.hd".to_owned(), dup)]
        );
        assert_eq!(
            collisions(&["src/Dir/mod.hd", "src/dir/x.hd", "src/dir.hd"]),
            [("src/dir.hd".to_owned(), dup)]
        );
        assert_eq!(
            collisions(&["src/Stra\u{df}e.hd", "src/strasse.hd"]),
            [("src/strasse.hd".to_owned(), dup)]
        );
        assert!(collisions(&["src/foo.hd", "src/bar.hd", "src/a/foo.hd"]).is_empty());
    }

    #[test]
    fn paths_use_full_default_unicode_case_folding() {
        for (left, right) in [
            ("shop.Foo", "shop.foo"),
            ("shop.Σςσ", "shop.σσσ"),
            ("shop.Straße", "shop.STRASSE"),
            ("shop.ŉ", "shop.ʼn"),
            ("shop.ﬃ", "shop.ffi"),
            ("shop.ΐ", "shop.ι\u{308}\u{301}"),
            ("shop.Ꭰ", "shop.ꭰ"),
        ] {
            assert_eq!(super::folded_path(left), super::folded_path(right));
        }
        // In-memory discovery avoids the host filesystem merging these
        // two distinct spellings before the compiler sees them.
        assert_eq!(
            collisions(&["src/ŉ.hd", "src/ʼn.hd"]),
            [("src/ʼn.hd".to_owned(), hd_diag::Code::DuplicateModuleName)]
        );
        assert_ne!(super::folded_path("shop.I"), super::folded_path("shop.ı"));
    }

    /// Composed and decomposed spellings of one name are one module. The
    /// decomposed spelling is also no NFC identifier
    /// (`module.path.identifier`).
    #[test]
    fn composed_and_decomposed_names_collide() {
        assert_eq!(
            collisions(&["src/caf\u{e9}.hd", "src/cafe\u{301}.hd"]),
            [
                (
                    "src/cafe\u{301}.hd".to_owned(),
                    hd_diag::Code::InvalidModulePath
                ),
                (
                    "src/caf\u{e9}.hd".to_owned(),
                    hd_diag::Code::DuplicateModuleName
                )
            ]
        );
    }

    /// An exact duplicate keeps one error, not two.
    #[test]
    fn a_file_beside_its_mod_file_is_one_error() {
        assert_eq!(collisions(&["src/x.hd", "src/x/mod.hd"]).len(), 1);
    }

    /// A use naming `module`, grouped over `names`, written on line 0.
    fn grouped(module: &str, names: &[&str]) -> UseRef {
        UseRef {
            path: module.to_owned(),
            grouped: true,
            public: false,
            names: names
                .iter()
                .map(|n| ((*n).to_owned(), (*n).to_owned()))
                .collect(),
            line: Some(0),
        }
    }

    /// The module graph of the files `files` of package `pkg`, each with
    /// its uses.
    fn graph_of(files: &[(&str, Vec<UseRef>)]) -> (ModuleTable, ModuleGraph) {
        graph_with(files, &[])
    }

    /// As [`graph_of`], with the files `bare` declaring nothing.
    fn graph_with(files: &[(&str, Vec<UseRef>)], bare: &[&str]) -> (ModuleTable, ModuleGraph) {
        let mut s = MemorySources::default();
        for (f, _) in files {
            s.insert(f, "");
        }
        let mut t = ModuleTable::discover("pkg", &s);
        let mut uses = vec![Vec::new(); t.modules.len()];
        for (f, u) in files {
            let m = t.files.iter().position(|x| x == f).expect("file");
            uses[m] = u.clone();
        }
        let declares: Vec<bool> = t
            .files
            .iter()
            .map(|f| !bare.contains(&f.as_str()))
            .collect();
        let g = ModuleGraph::build(&mut t, &uses, &declares);
        (t, g)
    }

    #[test]
    fn an_implicit_library_header_does_not_import_the_package_namespace() {
        let (table, graph) = graph_of(&[
            ("src/lib.hd", Vec::new()),
            ("src/unused.hd", Vec::new()),
            (
                "src/main.hd",
                vec![UseRef {
                    path: "pkg".to_owned(),
                    ..UseRef::default()
                }],
            ),
        ]);
        let root = table.module("pkg").unwrap();
        assert!(graph.deps[root.idx()].is_empty());
    }

    #[test]
    fn imported_root_shares_namespace_interfaces_across_width_and_depth() {
        let mut previous = Vec::new();
        for width in [100usize, 1_000] {
            for depth in [2usize, 20] {
                let mut app = MemorySources::default();
                app.insert("src/lib.hd", "");
                let mut library = MemorySources::default();
                library.insert("src/lib.hd", "");
                library.insert("src/main.hd", "");
                for index in 0..width {
                    app.insert(&format!("src/client{index}.hd"), "");
                    library.insert(&format!("src/child{index}.hd"), "");
                }
                let mut prefix = "src".to_owned();
                for _ in 0..depth {
                    prefix.push_str("/nested");
                    library.insert(&format!("{prefix}/mod.hd"), "");
                }
                let package = |name, sources, requires| PackageIn {
                    name,
                    identity: name,
                    sources,
                    scope: Scope::Library,
                    requires,
                    entries: Vec::new(),
                    dev_requires: Vec::new(),
                };
                let mut table = ModuleTable::discover_all(&[
                    package("app", &app, vec![("library".to_owned(), 1)]),
                    package("library", &library, Vec::new()),
                ]);
                assert!(table.problems.is_empty());
                let mut uses = vec![Vec::new(); table.modules.len()];
                for (m, module) in table.modules.iter().enumerate() {
                    if module.path.starts_with("app.client") {
                        uses[m].push(UseRef {
                            path: "library".to_owned(),
                            line: Some(0),
                            ..UseRef::default()
                        });
                    }
                }
                let root = table.module("library").unwrap();
                let mut exported = grouped("library.child0", &["x"]);
                exported.public = true;
                uses[root.idx()].push(exported);
                let graph = ModuleGraph::build(&mut table, &uses, &vec![false; uses.len()]);
                assert_eq!(
                    graph.uses[table.modules[root.idx()].unit.idx()].len(),
                    width + depth
                );
                assert_eq!(
                    graph.deps[root.idx()],
                    [table.module("library.child0").unwrap()]
                );
                for (m, module) in table.modules.iter().enumerate() {
                    if module.path.starts_with("app.client") {
                        assert_eq!(graph.deps[m], [root]);
                    }
                    assert!(graph.policy[m].is_empty());
                }
                println!("width {width}, depth {depth}: {} visits", graph.work);
                previous.push(graph.work);
            }
        }
        for (small, large) in previous[..2].iter().zip(&previous[2..]) {
            assert!(*large <= 11 * *small, "tenfold width: {small} -> {large}");
        }
    }

    fn unit_paths(t: &ModuleTable) -> Vec<&str> {
        t.units.iter().map(|f| f.path.as_str()).collect()
    }

    /// `module.use.ambiguous`: a single use of a module reads its parent's
    /// exports, which may declare the same name, so it depends on the
    /// parent; it judges no loop through it. Without the edge `main` was
    /// bound before `pkg`'s interface was built under some schedules
    /// (`HD_JOBS=2`), and `words()` cascaded into `unknown-name`.
    #[test]
    fn a_single_module_use_depends_on_the_parent() {
        let single = |path: &str| UseRef {
            grouped: false,
            names: Vec::new(),
            ..grouped(path, &[])
        };
        let (t, g) = graph_of(&[
            ("src/lib.hd", Vec::new()),
            ("src/words.hd", Vec::new()),
            ("src/main.hd", vec![single("pkg.words")]),
            ("src/shop/mod.hd", Vec::new()),
            ("src/shop/cart.hd", vec![single("pkg.shop.ledger")]),
            ("src/shop/ledger.hd", Vec::new()),
        ]);
        let id = |p: &str| t.module(p).expect(p);
        let deps = |p: &str| -> Vec<&str> {
            let mut d: Vec<&str> = g.deps[id(p).idx()]
                .iter()
                .map(|d| t.modules[d.idx()].path.as_str())
                .collect();
            hd_base::SliceSort::sort_stable(&mut d[..]);
            d
        };
        assert_eq!(deps("pkg.main"), ["pkg", "pkg.words"]);
        assert_eq!(deps("pkg.shop.cart"), ["pkg.shop", "pkg.shop.ledger"]);
        let policy: Vec<ModuleId> = g.policy[id("pkg.main").idx()].iter().map(|e| e.0).collect();
        assert_eq!(policy, [id("pkg.words")]);
        let order: Vec<&str> = g
            .order
            .iter()
            .map(|f| t.units[f.idx()].path.as_str())
            .collect();
        let at = |p: &str| order.iter().position(|o| *o == p).expect(p);
        assert!(at("pkg") < at("pkg.main"), "{order:?}");
    }

    /// The parent edge serves only a written use's binding, and only a
    /// parent that may export an item. Here the facade `pkg` declares
    /// nothing and publishes its children; it reads `pkg.words` without a
    /// line, as std's root reads its language layer. `words` naming
    /// `pkg.shop` joins no loop with it. An implicit use, a REPL input's
    /// of an earlier input, makes no parent edge either. A facade
    /// re-exporting an item, `pkg.shop`, keeps the edge.
    #[test]
    fn a_parent_exporting_no_item_takes_no_parent_edge() {
        let single = |path: &str| UseRef {
            grouped: false,
            names: Vec::new(),
            ..grouped(path, &[])
        };
        let implicit = |path: &str| UseRef {
            line: None,
            ..single(path)
        };
        let facade = UseRef {
            public: true,
            ..grouped("pkg", &["words", "shop"])
        };
        let item = UseRef {
            public: true,
            ..grouped("pkg.shop.ledger", &["count"])
        };
        let (t, g) = graph_with(
            &[
                ("src/lib.hd", vec![facade, implicit("pkg.words")]),
                ("src/words.hd", vec![single("pkg.shop")]),
                ("src/main.hd", vec![implicit("pkg.shop.cart")]),
                ("src/shop/mod.hd", vec![item]),
                ("src/shop/cart.hd", vec![single("pkg.shop.ledger")]),
                ("src/shop/ledger.hd", Vec::new()),
            ],
            &["src/lib.hd", "src/shop/mod.hd"],
        );
        let id = |p: &str| t.module(p).expect(p);
        let deps = |p: &str| -> Vec<&str> {
            let mut d: Vec<&str> = g.deps[id(p).idx()]
                .iter()
                .map(|d| t.modules[d.idx()].path.as_str())
                .collect();
            hd_base::SliceSort::sort_stable(&mut d[..]);
            d
        };
        assert_eq!(deps("pkg.words"), ["pkg.shop"]);
        assert_eq!(deps("pkg.main"), ["pkg.shop.cart"]);
        assert_eq!(deps("pkg.shop.cart"), ["pkg.shop", "pkg.shop.ledger"]);
        assert!(
            unit_paths(&t).contains(&"pkg.words"),
            "{:?}",
            unit_paths(&t)
        );
    }

    /// Units are the dependency graph's strongly connected groups, in path
    /// order, ordered with every unit after the units it uses.
    #[test]
    fn units_order_and_height() {
        let (t, g) = graph_of(&[
            ("src/app.hd", vec![grouped("pkg.a.x", &["thing"])]),
            ("src/a/x.hd", vec![grouped("pkg.b.y", &["y"])]),
            ("src/b/y.hd", Vec::new()),
        ]);
        assert!(g.loops.is_empty());
        let order: Vec<&str> = g
            .order
            .iter()
            .map(|f| t.units[f.idx()].path.as_str())
            .collect();
        assert_eq!(order, ["pkg.b.y", "pkg.a.x", "pkg.app"]);
        let main = t.unit_of_module("pkg.app").expect("main");
        assert_eq!(g.height[main.idx()], 2);
    }

    /// `module.use.facade.module`: a module's own `pub use M.{child}`
    /// publishes the child and makes no edge; another module's does not.
    /// A grouped use makes its edge to its module, whatever its names.
    #[test]
    fn module_reexports_publish_own_children() {
        let public = |path: &str, names: &[&str]| UseRef {
            public: true,
            ..grouped(path, names)
        };
        let (t, g) = graph_of(&[
            ("src/shop/mod.hd", vec![public("pkg.shop", &["cart"])]),
            ("src/shop/cart.hd", Vec::new()),
            ("src/shop/ledger.hd", Vec::new()),
            ("src/report.hd", vec![public("pkg.shop", &["ledger"])]),
            ("src/audit.hd", vec![grouped("pkg.shop", &["cart"])]),
        ]);
        assert_eq!(t.published("pkg.shop.cart"), Some(true));
        assert_eq!(t.published("pkg.shop.ledger"), Some(false));
        assert_eq!(t.published("pkg.shop.nothing"), None);
        let id = |p: &str| t.module(p).expect(p);
        assert!(
            g.deps[id("pkg.shop").idx()].is_empty(),
            "a re-export reads nothing"
        );
        // Another module's re-export of shop's child publishes nothing; it
        // reads shop's exports, a dependency edge, and makes no policy edge.
        assert_eq!(g.deps[id("pkg.report").idx()], [id("pkg.shop")]);
        assert!(g.policy[id("pkg.report").idx()].is_empty());
        let audit = id("pkg.audit").idx();
        let policy: Vec<ModuleId> = g.policy[audit].iter().map(|e| e.0).collect();
        assert_eq!(policy, [id("pkg.shop")]);
        assert_eq!(g.deps[audit], [id("pkg.shop")]);
    }

    /// `module.vis.parent`, `module.vis.parent.root`: the first prefix of a
    /// path that names a module outside whose scope the importer is, and
    /// which its parent does not re-export. A root's children are visible
    /// in their package, a nested module in its parent's subtree; a bare
    /// directory re-exports nothing (`module.vis.parent.root`).
    #[test]
    fn hidden_prefix_finds_the_first_private_module() {
        let modules = [
            ("app", false),
            ("app.top", true),
            ("app.shop", false),
            ("app.shop.cart", true),
            ("app.shop.ledger", false),
            ("app.shop.ledger.rows", false),
            ("app.shop.orders.item", false),
            ("app.$tests.common", false),
            ("app.$tests.common.x", false),
        ];
        let published = |p: &str| modules.iter().find(|(m, _)| *m == p).map(|(_, b)| *b);
        let hidden = |importer: &str, path: &str| {
            let segs: Vec<&str> = path.split('.').collect();
            hidden_prefix(importer, &segs, published)
        };
        assert_eq!(hidden("app.report", "app.shop.f"), None, "same package");
        assert_eq!(
            hidden("other.main", "app.shop.f"),
            Some(2),
            "another package"
        );
        assert_eq!(
            hidden("other.main", "app.top.f"),
            None,
            "the root re-exports it"
        );
        assert_eq!(
            hidden("other.main", "app.f"),
            None,
            "the root module itself"
        );
        assert_eq!(
            hidden("app.report", "app.shop.cart.total"),
            None,
            "re-exported"
        );
        assert_eq!(hidden("app.report", "app.shop.ledger.balance"), Some(3));
        assert_eq!(hidden("app.report", "app.shop.ledger.rows.r"), Some(3));
        assert_eq!(
            hidden("app.shop", "app.shop.ledger.balance"),
            None,
            "the parent"
        );
        assert_eq!(
            hidden("app.shop.cart", "app.shop.ledger.balance"),
            None,
            "a sibling"
        );
        assert_eq!(
            hidden("app.shop.orders.line", "app.shop.ledger.f"),
            None,
            "below"
        );
        assert_eq!(hidden("app.shop.cart", "app.shop.ledger.rows.r"), Some(4));
        assert_eq!(
            hidden("app.report", "app.shop.orders.item.f"),
            Some(4),
            "bare dir"
        );
        assert_eq!(
            hidden("app.shopping", "app.shop.ledger.f"),
            Some(3),
            "no prefix match"
        );
        assert_eq!(
            hidden("app.$tests.t", "app.$tests.common.f"),
            None,
            "test root"
        );
        assert_eq!(hidden("app.$tests.t", "app.$tests.common.x.f"), Some(4));
    }

    /// `module.cycle.edge`: a use's edge goes to the module it names, and a
    /// `pub use` makes none. Its dependency edge goes there too, and the
    /// facade's own `pub use` edge reaches the declaring module. A root
    /// facade that a child unit's module uses back is one unit with it.
    #[test]
    fn facades_make_no_policy_edge() {
        let mut reexport = grouped("pkg.shop", &["Cart"]);
        reexport.public = true;
        let (t, g) = graph_of(&[
            ("src/lib.hd", vec![reexport]),
            ("src/error.hd", Vec::new()),
            ("src/shop/mod.hd", vec![grouped("pkg", &["Error"])]),
        ]);
        let shop = t.module("pkg.shop").expect("shop").idx();
        let lib = t.module("pkg").expect("lib");
        assert_eq!(
            g.policy[shop].iter().map(|e| e.0).collect::<Vec<_>>(),
            [lib]
        );
        assert!(g.policy[lib.idx()].is_empty(), "a pub use makes no edge");
        assert!(g.loops.is_empty(), "shop and its parent are siblings");
        assert_eq!(g.deps[shop], [lib]);
        assert_eq!(
            unit_paths(&t),
            ["pkg", "pkg.error"],
            "the facade loop is one unit"
        );
        let (t, g) = graph_of(&[
            (
                "src/lib.hd",
                vec![{
                    let mut u = grouped("pkg.error", &["Error"]);
                    u.public = true;
                    u
                }],
            ),
            ("src/error.hd", Vec::new()),
            ("src/shop/orders/mod.hd", vec![grouped("pkg", &["Error"])]),
        ]);
        let orders = t.module("pkg.shop.orders").expect("orders").idx();
        let error = t.module("pkg.error").expect("error");
        let lib = t.module("pkg").expect("lib");
        assert_eq!(g.deps[orders], [lib]);
        assert_eq!(g.deps[lib.idx()], [error]);
        assert_eq!(unit_paths(&t).len(), 3);
        assert!(g.loops.is_empty());
    }

    /// `module.cycle.siblings`: modules with one parent may loop, and so may
    /// a parent and its children; cousins may not.
    #[test]
    fn only_siblings_loop() {
        let (_, g) = graph_of(&[
            ("src/text.hd", vec![grouped("pkg.format", &["f"])]),
            ("src/format.hd", vec![grouped("pkg.text", &["t"])]),
        ]);
        assert!(g.loops.is_empty(), "siblings");
        let (t, g) = graph_of(&[
            ("src/shop/mod.hd", vec![grouped("pkg.shop.cart", &["c"])]),
            ("src/shop/cart.hd", vec![grouped("pkg.shop", &["s"])]),
        ]);
        assert!(g.loops.is_empty(), "a parent and its child");
        assert_eq!(unit_paths(&t), ["pkg.shop"], "one unit");
        let (t, g) = graph_of(&[
            ("src/billing.hd", vec![grouped("pkg.shop.cart", &["total"])]),
            (
                "src/shop/cart.hd",
                vec![grouped("pkg.billing", &["bill", "tax"])],
            ),
        ]);
        assert_eq!(g.loops.len(), 1);
        let l = &g.loops[0];
        assert_eq!(l.modules, 2);
        let billing = t.module("pkg.billing").expect("billing");
        let cart = t.module("pkg.shop.cart").expect("cart");
        // From the first module in path order to the first that is no
        // sibling of it, and back; the last edge is reported.
        assert_eq!(l.walk, [(billing, 0, cart), (cart, 0, billing)]);
        assert_eq!(l.help, (cart, vec!["total".to_owned()]));
    }

    /// A strongly connected group whose every loop is legal, but which no
    /// sibling group holds, is still one error: the parent `p` loops with
    /// its sibling `r` and with its child `p.c`.
    #[test]
    fn a_group_no_sibling_group_holds_is_an_error() {
        let (t, g) = graph_of(&[
            (
                "src/p.hd",
                vec![grouped("pkg.r", &["r"]), {
                    let mut u = grouped("pkg.p.c", &["c"]);
                    u.line = Some(1);
                    u
                }],
            ),
            ("src/p/c.hd", vec![grouped("pkg.p", &["p"])]),
            ("src/r.hd", vec![grouped("pkg.p", &["p"])]),
        ]);
        assert_eq!(g.loops.len(), 1);
        let c = t.module("pkg.p.c").expect("c");
        let r = t.module("pkg.r").expect("r");
        let walk = &g.loops[0].walk;
        assert_eq!((walk[0].0, walk.last().map(|e| e.2)), (c, Some(c)));
        assert!(walk.iter().any(|e| e.2 == r));
    }

    /// Cost (`.agents/skills/shared-rules.md`): a loop of 1000 sibling
    /// modules, and 1000 uses of a `pub use` chain of depth 20, cost work
    /// linear in modules plus edges.
    #[test]
    fn module_graph_work_is_linear() {
        let n = 1000;
        let files: Vec<(String, Vec<UseRef>)> = (0..n)
            .map(|i| {
                (
                    format!("src/m{i}.hd"),
                    vec![grouped(&format!("pkg.m{}", (i + 1) % n), &["x"])],
                )
            })
            .collect();
        let refs: Vec<(&str, Vec<UseRef>)> =
            files.iter().map(|(f, u)| (f.as_str(), u.clone())).collect();
        let (t, g) = graph_of(&refs);
        assert!(g.loops.is_empty());
        assert_eq!(t.units.len(), 1);
        assert!(g.work < 8 * n as u64, "work {}", g.work);
        // A forbidden ring of 1000 cousins: one error, linear work.
        let files: Vec<(String, Vec<UseRef>)> = (0..n)
            .map(|i| {
                (
                    format!("src/a{i}/x.hd"),
                    vec![grouped(&format!("pkg.a{}.x", (i + 1) % n), &["x"])],
                )
            })
            .collect();
        let refs: Vec<(&str, Vec<UseRef>)> =
            files.iter().map(|(f, u)| (f.as_str(), u.clone())).collect();
        let (_, g) = graph_of(&refs);
        assert_eq!(g.loops.len(), 1);
        assert_eq!(g.loops[0].walk.len(), n);
        assert!(g.work < 8 * n as u64, "work {}", g.work);
        // Depth 20: c0 re-exports from c1, ..., c19 declares; 1000 users.
        let depth = 20;
        let mut files: Vec<(String, Vec<UseRef>)> = (0..depth)
            .map(|i| {
                let mut u = grouped(&format!("pkg.c{}", i + 1), &["x"]);
                u.public = true;
                (
                    format!("src/c{i}.hd"),
                    if i + 1 < depth { vec![u] } else { Vec::new() },
                )
            })
            .collect();
        files.extend((0..n).map(|i| (format!("src/u{i}.hd"), vec![grouped("pkg.c0", &["x"])])));
        let refs: Vec<(&str, Vec<UseRef>)> =
            files.iter().map(|(f, u)| (f.as_str(), u.clone())).collect();
        let (t, g) = graph_of(&refs);
        let first = t.module("pkg.c0").expect("facade");
        let user = t.module("pkg.u7").expect("user").idx();
        assert_eq!(g.deps[user], [first]);
        assert!(g.work < 12 * (n + depth) as u64, "work {}", g.work);
    }

    #[test]
    fn manifest_package_section() {
        let m =
            parse_manifest("[package]\nname = \"shop\"\nversion = \"1.0\"\n").expect("manifest");
        assert_eq!(m.name, "shop");
        assert_eq!(m.unknown, [("package.version".to_owned(), 3)]);
        let w = parse_manifest("[workspace]\nmembers = [\"app\"]\nx = 1\n").expect("manifest");
        assert!(!w.declares_package);
        assert_eq!(w.workspace.map(|w| w.members), Some(vec!["app".to_owned()]));
        assert_eq!(w.unknown, [("workspace.x".to_owned(), 3)]);
        let src = parse_manifest("[source]\nroot = \"lib\"\n").expect("manifest");
        assert_eq!(src.source_root, Some(("lib".to_owned(), 2)));
    }

    #[test]
    fn manifest_requirements() {
        let m = parse_manifest(
            "[package]\nname = \"shop\"\n[dependencies]\nmy-money = { path = \"money\" }\njson = \"github.com/acme/json@2.1.0\"\n[dev-dependencies]\nfx = \"github.com/acme/fx@1.0.0\"\n",
        )
        .expect("manifest");
        let deps: Vec<(String, Option<&str>)> = m
            .dependencies
            .iter()
            .map(|r| (r.name(), r.path.as_deref()))
            .collect();
        assert_eq!(
            deps,
            [
                ("json".to_owned(), None),
                ("my_money".to_owned(), Some("money"))
            ]
        );
        assert_eq!(m.dev_dependencies[0].key, "fx");
    }

    /// Module paths under the source and test roots, and what each root of
    /// a use names from them (`module.path.*`, `module.relative.*`).
    #[test]
    fn module_paths_and_use_roots() {
        let mut shop = MemorySources::default();
        for f in [
            "src/lib.hd",
            "src/main.hd",
            "src/user/mod.hd",
            "src/user/service.hd",
            "src/a.hd",
            "tests/checkout.hd",
            "tests/common/mod.hd",
            "tasks/seed.hd",
        ] {
            shop.insert(f, "");
        }
        let mut money = MemorySources::default();
        money.insert("src/lib.hd", "");
        money.insert("src/main.hd", "");
        money.insert("tests/t.hd", "");
        let t = ModuleTable::discover_all(&[
            PackageIn {
                name: "acme-shop",
                identity: "acme-shop",
                sources: &shop,
                scope: Scope::All,
                requires: vec![("cash".to_owned(), 1)],
                entries: Vec::new(),
                dev_requires: Vec::new(),
            },
            PackageIn {
                name: "money",
                identity: "money",
                sources: &money,
                scope: Scope::Library,
                requires: Vec::new(),
                entries: Vec::new(),
                dev_requires: Vec::new(),
            },
        ]);
        let paths: Vec<&str> = t.modules.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "acme_shop.a",
                "acme_shop",
                "acme_shop.main",
                "acme_shop.user",
                "acme_shop.user.service",
                "acme_shop.$tasks.seed",
                "acme_shop.$tests.checkout",
                "acme_shop.$tests.common",
                "money",
            ]
        );
        assert!(t.usable("acme_shop.user") && t.usable("acme_shop.$tests.common"));
        assert!(!t.usable("acme_shop.main") && !t.usable("acme_shop.$tests.checkout"));
        let roots = |m: &str| t.use_roots(t.module(m).expect(m));
        let abs = |m: &str, p: &str| {
            roots(m)
                .absolute(&p.split('.').collect::<Vec<_>>())
                .map(|v| v.join("."))
        };
        assert_eq!(
            abs("acme_shop.main", "self.user"),
            Ok("acme_shop.user".into())
        );
        assert_eq!(abs("acme_shop", "pkg.a"), Ok("acme_shop.a".into()));
        assert_eq!(
            abs("acme_shop.main", "super.a"),
            Err(UseRootError::AboveRoot)
        );
        assert_eq!(abs("acme_shop.a", "self.x"), Ok("acme_shop.a.x".into()));
        assert_eq!(
            abs("acme_shop.a", "super.user"),
            Ok("acme_shop.user".into())
        );
        assert_eq!(
            abs("acme_shop.a", "super.super.b"),
            Err(UseRootError::AboveRoot)
        );
        assert_eq!(
            abs("acme_shop.user.service", "super.super.a"),
            Ok("acme_shop.a".into())
        );
        assert_eq!(abs("acme_shop.user", "super.a"), Ok("acme_shop.a".into()));
        assert_eq!(
            abs("acme_shop.$tests.checkout", "self.common"),
            Ok("acme_shop.$tests.common".into())
        );
        assert_eq!(
            abs("acme_shop.$tests.checkout", "super.common"),
            Err(UseRootError::AboveRoot)
        );
        assert_eq!(
            abs("acme_shop.$tests.common", "super.checkout"),
            Ok("acme_shop.$tests.checkout".into())
        );
        assert_eq!(abs("acme_shop.a", "dep.cash"), Ok("money".into()));
        assert_eq!(
            abs("acme_shop.a", "dep.nope.x"),
            Err(UseRootError::UnknownDependency)
        );
        assert_eq!(abs("acme_shop.a", "std.text"), Ok("std.text".into()));
        assert_eq!(
            abs("acme_shop.a", "acme_shop.a"),
            Err(UseRootError::UnknownRoot)
        );
        assert_eq!(
            abs("acme_shop.a", "tests.common"),
            Err(UseRootError::UnknownRoot)
        );
    }

    /// Two packages of one name are two packages (`module.dep.identity`,
    /// `module.package.no-sharing`): each has its own module root, its
    /// dependers reach it by their own keys (`module.dep.key-name`), and
    /// people still read its name.
    #[test]
    fn same_named_packages_get_their_own_roots() {
        let mut lib = MemorySources::default();
        lib.insert("src/lib.hd", "");
        lib.insert("src/rates.hd", "");
        let p = |name, identity, requires| PackageIn {
            name,
            identity,
            sources: &lib,
            scope: Scope::Library,
            requires,
            entries: Vec::new(),
            dev_requires: Vec::new(),
        };
        let t = ModuleTable::discover_all(&[
            p(
                "money",
                "money",
                vec![("money".to_owned(), 1), ("cash".to_owned(), 2)],
            ),
            p("money", "/w/a", Vec::new()),
            p("money", "/w/b", vec![("fx".to_owned(), 3)]),
            p("std", "std", Vec::new()),
        ]);
        assert!(t.problems.is_empty(), "{:?}", t.problems);
        assert_eq!(t.roots, ["money", "money$2", "money$3", "std"]);
        assert!(t.module("money$3.rates").is_some());
        assert_eq!(t.files[2], "</w/a>/src/lib.hd");
        let roots = t.use_roots(t.module("money").expect("root"));
        assert_eq!(roots.pkg, "money");
        assert_eq!(
            roots.absolute(&["dep", "cash", "rates"]),
            Ok(vec!["money$3".to_owned(), "rates".to_owned()])
        );
        assert_eq!(
            t.use_roots(t.module("money$3").expect("b")).deps,
            [("fx".to_owned(), "std".to_owned())]
        );
        let shown = t.shown_roots();
        assert_eq!(
            super::show_roots("`money$2.f` and `money$23` x$2", &shown),
            "`money.f` and `money$23` x$2"
        );
        // A type path of a shared name shows the key the root's manifest
        // names it by; the root package, a path's later segment, a
        // non-type path and a lone root show none.
        assert_eq!(
            super::show_roots(
                "expected money$2.Coin, found money$3.rates.Rate; money.Coin, x.money$2.Coin, money$2.make, money$3",
                &shown
            ),
            "expected money.Coin (money), found money.rates.Rate (cash); money.Coin, x.money.Coin, money.make, money"
        );
        assert_eq!(shown.iter().filter(|s| s.key.is_some()).count(), 2);
    }

    /// A shared name the root package does not require shows the key of
    /// the first package that requires it, in package order; a unique name
    /// shows none.
    #[test]
    fn a_shared_name_out_of_the_roots_reach_shows_its_requirers_key() {
        let lib = MemorySources::default();
        let p = |name, identity, requires| PackageIn {
            name,
            identity,
            sources: &lib,
            scope: Scope::Library,
            requires,
            entries: Vec::new(),
            dev_requires: Vec::new(),
        };
        let t = ModuleTable::discover_all(&[
            p("app", "app", vec![("shop".to_owned(), 1)]),
            p(
                "shop",
                "/w/s",
                vec![("wallet".to_owned(), 2), ("bank".to_owned(), 3)],
            ),
            p("money", "/w/a", Vec::new()),
            p("money", "/w/b", vec![("wallet".to_owned(), 2)]),
        ]);
        assert!(t.problems.is_empty(), "{:?}", t.problems);
        assert_eq!(t.roots, ["app", "shop", "money$2", "money"]);
        assert_eq!(
            super::show_roots("money$2.Coin, money.Coin, shop.Cart", &t.shown_roots()),
            "money.Coin (wallet), money.Coin (bank), shop.Cart"
        );
    }

    #[test]
    fn package_cycles_are_found_once() {
        let s = MemorySources::default();
        let p = |name, requires| PackageIn {
            name,
            identity: name,
            sources: &s,
            scope: Scope::Library,
            requires,
            entries: Vec::new(),
            dev_requires: Vec::new(),
        };
        let t = ModuleTable::discover_all(&[
            p("shop", vec![("money".to_owned(), 1)]),
            p("money", vec![("shop".to_owned(), 0), ("fx".to_owned(), 2)]),
            p("fx", Vec::new()),
        ]);
        assert_eq!(t.package_cycles(), [vec![0, 1]]);
    }

    /// `tasks/shared.hd` beside `tasks/shared/` is one error on the file
    /// (`cli.task.beside-directory`); `src/x.hd` beside `src/x/` is the parent
    /// of the modules in `x/` and no error (`module.path.directory`).
    #[test]
    fn a_task_file_beside_its_directory_is_a_duplicate_module() {
        let mut s = MemorySources::default();
        for f in [
            "src/x.hd",
            "src/x/y.hd",
            "tasks/shared.hd",
            "tasks/shared/mod.hd",
        ] {
            s.insert(f, "");
        }
        let t = ModuleTable::discover("shop", &s);
        let found: Vec<(&str, hd_diag::Code)> = t
            .problems
            .iter()
            .map(|(f, c, _)| (t.files[f.idx()].as_str(), *c))
            .collect();
        assert_eq!(
            found,
            [("tasks/shared.hd", hd_diag::Code::DuplicateModuleName)]
        );
    }

    #[test]
    fn user_text_names_test_and_task_code_by_file() {
        let file_of = |p: &str| (p == "shop.$tests.flow").then(|| "tests/flow.hd".to_owned());
        assert_eq!(
            super::user_text(
                "no module named `shop.$tests` or shop.$tasks.seed.x; see shop.$tests.flow.",
                &file_of
            ),
            "no module named `tests` or tasks/seed/x; see tests/flow.hd."
        );
        assert_eq!(
            super::user_text("`shop.util` is fine", &file_of),
            "`shop.util` is fine"
        );
        assert_eq!(
            super::user_text("(in `shop/$tests/flow/main`)", &file_of),
            "(in `tests/flow/main`)"
        );
    }

    /// `module.test.non-test-use.dev-dependency`, `module.test.cyclic-dev-unit`:
    /// what a use may name of the dev dependencies depends on its module.
    #[test]
    fn dev_dependencies_by_kind_of_code() {
        let mut shop = MemorySources::default();
        for f in [
            "src/lib.hd",
            "src/lib_test.hd",
            "tests/flow.hd",
            "tasks/seed.hd",
        ] {
            shop.insert(f, "");
        }
        let mut back = MemorySources::default();
        back.insert("src/lib.hd", "");
        let mut plain = MemorySources::default();
        plain.insert("src/lib.hd", "");
        let t = ModuleTable::discover_all(&[
            PackageIn {
                name: "shop",
                identity: "shop",
                sources: &shop,
                scope: Scope::All,
                requires: Vec::new(),
                entries: Vec::new(),
                dev_requires: vec![("back".to_owned(), 1), ("plain".to_owned(), 2)],
            },
            PackageIn {
                name: "back",
                identity: "back",
                sources: &back,
                scope: Scope::Library,
                requires: vec![("shop".to_owned(), 0)],
                entries: Vec::new(),
                dev_requires: Vec::new(),
            },
            PackageIn {
                name: "plain",
                identity: "plain",
                sources: &plain,
                scope: Scope::Library,
                requires: Vec::new(),
                entries: Vec::new(),
                dev_requires: Vec::new(),
            },
        ]);
        let roots = |p: &str| t.use_roots(t.module(p).expect(p));
        let lib = roots("shop");
        assert_eq!(lib.absolute(&["dep", "plain"]), Err(UseRootError::TestOnly));
        assert_eq!(
            lib.absolute_in_tests(&["dep", "plain"]).as_deref(),
            Ok(&["plain".to_owned()][..])
        );
        assert_eq!(
            lib.absolute_in_tests(&["dep", "back"]),
            Err(UseRootError::CyclicTest)
        );
        assert_eq!(
            roots("shop.lib_test").absolute(&["dep", "back"]),
            Err(UseRootError::CyclicTest)
        );
        assert!(roots("shop.$tests.flow").absolute(&["dep", "back"]).is_ok());
        assert!(roots("shop.$tasks.seed").absolute(&["dep", "back"]).is_ok());
    }

    /// Only std may use a runtime module (`module.rt.std-only`): `std.rt`
    /// and the modules under it, by any path.
    #[test]
    fn only_std_uses_a_runtime_module() {
        let roots = |pkg: &str| super::UseRoots {
            pkg: pkg.to_owned(),
            base: pkg.to_owned(),
            floor: pkg.to_owned(),
            ..super::UseRoots::default()
        };
        let app = roots("app");
        for path in [&["std", "rt"][..], &["std", "rt", "memory", "load_u8"]] {
            assert_eq!(app.absolute(path), Err(UseRootError::StdOnly), "{path:?}");
            assert_eq!(app.absolute_in_tests(path), Err(UseRootError::StdOnly));
        }
        assert!(app.absolute(&["std", "text", "rt"]).is_ok());
        assert!(app.absolute(&["std", "rtx"]).is_ok());
        assert_eq!(
            roots("std").absolute(&["std", "rt", "memory"]).as_deref(),
            Ok(&["std".to_owned(), "rt".to_owned(), "memory".to_owned()][..])
        );
        let rt = super::UseRoots {
            base: "std.rt".to_owned(),
            ..roots("std")
        };
        assert_eq!(
            rt.absolute(&["self", "memory"]).as_deref(),
            Ok(&["std".to_owned(), "rt".to_owned(), "memory".to_owned()][..])
        );
    }
}
