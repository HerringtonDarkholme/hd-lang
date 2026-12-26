#![forbid(unsafe_code)]
//! `hd_project`: manifests, the `SourceSet` trait, and the modules, units
//! and unit graph of a build as data. hd finds them
//! (`selfhost/src/modules`) (`docs/compiler/design-overview.md` §2.1,
//! `crates/hd_iface/DESIGN.md` §4.7 and §4.8).
//!
//! No file system access here (§2.2 rule 3): sources come through
//! `SourceSet`, which the CLI implements over the disk and `hd_web` over JS.

mod manifest;
mod overlay;
pub mod std_bundle;

use std::collections::BTreeMap;
use std::sync::Arc;

use hd_base::{FileId, Hash128, HashMap, ModuleId, Span, UnitId};
use hd_diag::Code;

pub use manifest::{
    CAPABILITY_KEYS, DocLink, Executable, Grant, GrantEntry, HostDeclarations, HostPath,
    HostProvider, LintNames, LintTable, Located, Manifest, Requirement, Unknown, Workspace,
};
pub use overlay::Overlay;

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
    fn precomputed_skim(&self, _path: &str) -> Option<Arc<hd_syntax::FileSkim>> {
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
    /// Its compile unit (`crates/hd_iface/DESIGN.md` §4.8): a strongly
    /// connected group of the module graph; none in a table without a
    /// [`ModuleGraph`].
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
    /// What its uses may name of the dev dependencies.
    pub access: DevAccess,
    /// Its parent re-exports it with `pub use PARENT.{name}`
    /// (`module.use.facade.module`), so it is visible wherever its parent
    /// is; set with [`ModuleGraph`].
    pub published: bool,
}

/// What a package's use roots name of other packages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageUses {
    /// Each dependency name and its package root module (`dep.NAME`).
    pub deps: Vec<(String, String)>,
    /// Each dev dependency name, its package root module, and whether it
    /// depends back on the package (`module.test.dev-dependency`).
    pub dev: Vec<(String, String, bool)>,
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

/// One compile unit: a strongly connected group of the module graph, its
/// modules in path order (`crates/hd_iface/DESIGN.md` §4.8).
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
    /// unique in the table.
    pub roots: Vec<String>,
    /// Per package: each dependency key, as `PackageIn::requires`, and its
    /// package index.
    pub requires: Vec<Vec<(String, u16)>>,
    /// Per package: its dev dependencies, in the same form; only the root
    /// has any.
    pub dev_requires: Vec<Vec<(String, u16)>>,
    /// Per package: what its use roots name of other packages.
    pub uses: Vec<PackageUses>,
    /// Display paths by `FileId`: package-relative for the root package,
    /// `<pkg>/path` for a dependency.
    pub files: Vec<String>,
    /// Where each file's text comes from: (package index, relative path).
    pub sources: Vec<(u16, String)>,
    /// Per file, its stamp as its source set listed it
    /// (`SourceEntry::stamp`).
    pub stamps: Vec<Option<Hash128>>,
    pub modules: Vec<Module>,
    /// The units, once the table's [`ModuleGraph`] is made.
    pub units: Vec<Unit>,
    /// Identity errors of discovery (§4.7 step 3): each module's file, the
    /// code and the message, in path order.
    pub problems: Vec<(FileId, Code, String)>,
    /// Files listed outside a package's roots that no module under its
    /// source root reads where it is: a library-scope package's flat
    /// files, which discovery drops, and a flat `lib.hd`, which is module
    /// `ROOT.lib`, not the package root module. By package index and
    /// relative path, sorted, for [`Self::outside_source`].
    pub outside: Vec<(u16, String)>,
    /// How user text shows each module root that differs from its package's
    /// identifier, or whose package shares its name with another, sorted by
    /// root ([`show_roots`]).
    pub shown_roots: Vec<ShownRoot>,
    /// The message of each cycle of the package graph
    /// (`module.cycle.package`).
    pub package_cycles: Vec<String>,
    /// The packages in the form that the modules' stage reads
    /// (`selfhost/src/modules/job.hd`).
    pub listing: Vec<u8>,
    /// The module at each path: the first, when two files name one.
    pub by_path: HashMap<String, ModuleId>,
}

/// A package-relative file's module path: its package's identifier, then
/// `module_below`.
#[must_use]
pub fn module_path(package: &str, file: &str) -> String {
    let root = package_ident(package);
    let below = module_below(file);
    if below.is_empty() {
        root
    } else {
        format!("{root}.{below}")
    }
}

impl ModuleTable {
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

    /// The file outside its package's source root that would be the
    /// module at `path` under it, as its package lists it: `lib.hd` for
    /// a package root module, `a/b.hd` or `a/b/mod.hd` for `ROOT.a.b`
    /// (`unknown-module`'s layout hint). `None` when there is none.
    /// Cost: O(log n) in the listed outside files.
    #[must_use]
    pub fn outside_source(&self, path: &str) -> Option<&str> {
        let (root, below) = path.split_once('.').unwrap_or((path, ""));
        let pi = u16::try_from(self.roots.iter().position(|r| r == root)?).ok()?;
        let stem = below.replace('.', "/");
        let candidates = if below.is_empty() {
            ["lib.hd".to_owned(), String::new()]
        } else {
            [format!("{stem}.hd"), format!("{stem}/mod.hd")]
        };
        candidates.iter().find_map(|file| {
            let at = self
                .outside
                .binary_search_by(|(p, f)| (*p, f.as_str()).cmp(&(pi, file.as_str())))
                .ok()?;
            Some(self.outside[at].1.as_str())
        })
    }

    /// Whether the module at `path` is one its parent re-exports; `None`
    /// when no module has that path.
    #[must_use]
    pub fn published(&self, path: &str) -> Option<bool> {
        self.module(path).map(|m| self.modules[m.idx()].published)
    }

    /// What the use roots of module `m` name.
    #[must_use]
    pub fn use_roots(&self, m: ModuleId) -> UseRoots {
        let module = &self.modules[m.idx()];
        let package = usize::from(module.package);
        let PackageUses { deps, dev } = self.uses[package].clone();
        UseRoots {
            doc_test: module.path.contains(".$tests.$doc"),
            pkg: self.roots[package].clone(),
            base: module.base.clone(),
            floor: module.floor.clone(),
            deps,
            dev,
            access: module.access,
        }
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
}

/// The dependency edges of the module graph
/// (`selfhost/src/modules/graph.hd`), which order initialization and group
/// the compile units.
#[derive(Clone, Debug, Default)]
pub struct ModuleGraph {
    /// Per module: the modules it depends on, sorted, itself left out.
    pub deps: Vec<Vec<ModuleId>>,
    /// Per unit: the units it uses, sorted.
    pub uses: Vec<Vec<UnitId>>,
    /// Per unit: whether it holds a package root that a written use names
    /// as a namespace. Its `uses` then hold every library module of the
    /// package, which a qualified path through the namespace reaches
    /// without a `use` of its own.
    pub namespaces: Vec<bool>,
    /// Units in dependency order: every unit after the units it uses.
    pub order: Vec<UnitId>,
    /// Longest path to a sink: the interface task's priority
    /// (`crates/hd_sched/DESIGN.md` §6.3).
    pub height: Vec<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_text_names_test_and_task_code_by_file() {
        let file_of = |p: &str| (p == "shop.$tests.flow").then(|| "tests/flow.hd".to_owned());
        assert_eq!(
            user_text(
                "no module named `shop.$tests` or shop.$tasks.seed.x; see shop.$tests.flow.",
                &file_of
            ),
            "no module named `tests` or tasks/seed/x; see tests/flow.hd."
        );
        assert_eq!(
            user_text("`shop.util` is fine", &file_of),
            "`shop.util` is fine"
        );
        assert_eq!(
            user_text("(in `shop/$tests/flow/main`)", &file_of),
            "(in `tests/flow/main`)"
        );
    }

    /// A type path of a shared name shows the key that a manifest names it
    /// by; a path's later segment, a path to no type and a lone root show
    /// none.
    #[test]
    fn a_root_shows_as_its_package_and_a_shared_type_with_its_key() {
        let root = |root: &str, ident: &str, key: Option<&str>| ShownRoot {
            root: root.to_owned(),
            ident: ident.to_owned(),
            key: key.map(str::to_owned),
        };
        let shown = [
            root("cash$2", "cash", None),
            root("money$2", "money", Some("wallet")),
            root("money$3", "money", Some("bank")),
        ];
        for (text, expected) in [
            (
                "`money$2.f` and `money$23` x$2",
                "`money.f` and `money$23` x$2",
            ),
            (
                "expected money$2.Coin, found money$3.rates.Rate",
                "expected money.Coin (wallet), found money.rates.Rate (bank)",
            ),
            (
                "money.Coin, x.money$2.Coin, money$2.make, money$3, cash$2.Note",
                "money.Coin, x.money.Coin, money.make, money, cash.Note",
            ),
        ] {
            assert_eq!(show_roots(text, &shown), expected);
        }
    }

    /// A flat file is found as the module it would be under the source
    /// root of its own package.
    #[test]
    fn a_file_outside_the_source_root_is_found_by_module_path() {
        let outside = [
            (0, "lib.hd"),
            (1, "lib.hd"),
            (1, "marks.hd"),
            (1, "shapes/mod.hd"),
        ];
        let table = ModuleTable {
            roots: vec!["app".to_owned(), "dep".to_owned()],
            outside: outside.map(|(p, f)| (p, f.to_owned())).to_vec(),
            ..ModuleTable::default()
        };
        for (path, file) in [
            ("app", Some("lib.hd")),
            ("app.missing", None),
            ("dep", Some("lib.hd")),
            ("dep.marks", Some("marks.hd")),
            ("dep.shapes", Some("shapes/mod.hd")),
            ("dep.kept", None),
            ("nowhere", None),
        ] {
            assert_eq!(table.outside_source(path), file, "{path}");
        }
    }
}
