//! The disk `SourceSet` and program discovery: the package root, its
//! name from `hd.toml`, and the entry module.

use hd_base::SliceSort as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hd_base::{Hash128, HashMap};
use hd_diag::{Code, Severity};
use hd_driver::{BuildProfile, CacheVerification, Dependency, Packages};
use hd_project::{
    Grant, Manifest, SourceEntry, SourceSet, content_stamp, module_below, parse_manifest,
};

use crate::report::{Diag, Edit, Fix};

/// This toolchain's version, which a manifest's `[package] hd` minimum is
/// compared with (`module.toolchain.graph-minimum`).
pub(crate) const TOOLCHAIN: &str = env!("CARGO_PKG_VERSION");

/// Every `.hd` file under a root, read on demand. Discovery knows the
/// source root as `src`; a package whose `[source] root` names another
/// directory (`module.manifest.source-root`) has its files listed under
/// `src/`, and `display` and `disk_path` name them as they are on disk.
#[derive(Clone, Default)]
pub struct DiskSources {
    root: PathBuf,
    files: Vec<SourceEntry>,
    /// The source root on disk, when it is not `src`.
    src: Option<String>,
    /// Files no disk holds, such as the program of a doc test, by path.
    synthetic: Vec<(String, Arc<[u8]>)>,
    /// The set's name across runs (`SourceSet::identity`): a hash of the
    /// package directory's real path, of a single file's, or standard
    /// input's one name; `None` for a REPL session or a broken manifest.
    identity: Option<Hash128>,
    /// Whether `retain` left files out (`SourceSet::partial`).
    partial: bool,
    /// The bytes read so far, by path: the driver's stamp step and its
    /// texts read a file once per listing (`hd_driver::stamps`).
    read: Arc<std::sync::Mutex<HashMap<String, Arc<[u8]>>>>,
    /// Documentation-only views never replace compiler or reflection sources.
    docs: Arc<std::sync::Mutex<crate::doc_include::Cache>>,
}

impl DiskSources {
    /// Keeps the files whose package-relative path `keep` accepts.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let before = self.files.len();
        self.files.retain(|e| keep(&e.path));
        self.partial |= self.files.len() < before;
    }

    /// A joined test program normally keeps the entire sorted listing.
    /// Borrow it in that case. For a subset or a file's traversal order,
    /// keep the listing order and the same partial flag as `retain`.
    /// Cost: linear in the listed and selected paths.
    pub(crate) fn for_test(&self, paths: &[String]) -> std::borrow::Cow<'_, Self> {
        if paths.iter().eq(self.files.iter().map(|e| &e.path)) {
            return std::borrow::Cow::Borrowed(self);
        }
        let keep: hd_base::HashSet<_> = paths.iter().map(String::as_str).collect();
        let mut sources = self.clone();
        sources.retain(|p| keep.contains(p));
        std::borrow::Cow::Owned(sources)
    }

    /// The files whose package-relative path `keep` accepts, copying no
    /// other file's row.
    pub fn only(&self, keep: impl Fn(&str) -> bool) -> DiskSources {
        DiskSources {
            root: self.root.clone(),
            files: self
                .files
                .iter()
                .filter(|e| keep(&e.path))
                .cloned()
                .collect(),
            src: self.src.clone(),
            synthetic: self
                .synthetic
                .iter()
                .filter(|s| keep(&s.0))
                .cloned()
                .collect(),
            identity: self.identity,
            partial: true,
            read: Arc::clone(&self.read),
            docs: Arc::clone(&self.docs),
        }
    }

    /// Adds a file no disk holds, listed at `path` (a doc test's program,
    /// `crates/hd_tir/DESIGN.md` §4.13.9).
    pub fn add_synthetic(&mut self, path: &str, text: &str) {
        self.files.push(SourceEntry {
            path: path.to_owned(),
            size: text.len() as u64,
            stamp: Some(content_stamp(text.as_bytes())),
        });
        self.files.sort_stable_by(|a, b| a.path.cmp(&b.path));
        self.synthetic
            .push((path.to_owned(), Arc::from(text.as_bytes())));
    }

    /// Reads the listed file at `path` as `text` instead of from disk, as
    /// `hd check --fix` checks an edit before it writes it
    /// (`cli.check.fix.safe`).
    pub fn set_text(&mut self, path: &str, text: &str) {
        if let Ok(mut docs) = self.docs.lock() {
            docs.forget(path);
        }
        if let Some(e) = self.files.iter_mut().find(|e| e.path == path) {
            e.size = text.len() as u64;
            e.stamp = Some(content_stamp(text.as_bytes()));
        }
        self.synthetic.retain(|(p, _)| p != path);
        self.synthetic
            .push((path.to_owned(), Arc::from(text.as_bytes())));
    }

    /// Removes a file that `add_synthetic` added, such as a REPL input
    /// that did not join its session.
    pub fn remove_synthetic(&mut self, path: &str) {
        self.files.retain(|e| e.path != path);
        self.synthetic.retain(|(p, _)| p != path);
    }

    /// A listed path as it is on disk, relative to the package directory.
    pub fn display(&self, path: &str) -> String {
        if Path::new(path).is_absolute()
            && let Some(display) = self.docs.lock().ok().and_then(|docs| docs.display(path))
        {
            return display;
        }
        match (&self.src, path.strip_prefix("src/")) {
            (Some(dir), Some(rest)) => format!("{dir}/{rest}"),
            _ => path.to_owned(),
        }
    }

    /// A path relative to the package directory as discovery lists it.
    pub fn listed(&self, path: &str) -> String {
        match &self.src {
            Some(dir) => path
                .strip_prefix(dir.as_str())
                .and_then(|rest| rest.strip_prefix('/'))
                .map_or_else(|| path.to_owned(), |rest| format!("src/{rest}")),
            None => path.to_owned(),
        }
    }

    /// Where a listed path is on disk.
    pub fn disk_path(&self, path: &str) -> PathBuf {
        self.root.join(self.display(path))
    }

    pub(crate) fn doc_text(
        &self,
        path: &str,
        text: &str,
    ) -> Result<Arc<crate::doc_include::Expanded>, Arc<crate::report::Diag>> {
        self.docs
            .lock()
            .map_err(|e| Arc::new(crate::report::Diag::error(None, &e.to_string())))?
            .expand(&self.root, path, text)
    }

    /// A file that a documentation text of this package includes, by its
    /// path as written, after [`Self::doc_text`] read it.
    pub(crate) fn included(&self, path: &str) -> Option<Arc<str>> {
        self.docs.lock().ok()?.included(path)
    }

    pub(crate) fn with_doc_cache<R>(
        &self,
        f: impl FnOnce(&mut crate::doc_include::Cache, &Path) -> R,
    ) -> Option<R> {
        self.docs
            .lock()
            .ok()
            .map(|mut docs| f(&mut docs, &self.root))
    }
}

impl SourceSet for DiskSources {
    fn list(&self) -> Vec<SourceEntry> {
        self.files.clone()
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        if Path::new(path).is_absolute()
            && let Some(text) = self.docs.lock().ok().and_then(|docs| docs.original(path))
        {
            return Some(Arc::from(text.as_bytes()));
        }
        if let Some((_, text)) = self.synthetic.iter().find(|(p, _)| p == path) {
            return Some(text.clone());
        }
        if let Some(bytes) = self.read.lock().ok().and_then(|m| m.get(path).cloned()) {
            return Some(bytes);
        }
        let bytes: Arc<[u8]> = Arc::from(read_regular(&self.disk_path(path))?);
        if let Ok(mut m) = self.read.lock() {
            m.insert(path.to_owned(), Arc::clone(&bytes));
        }
        Some(bytes)
    }
    fn identity(&self) -> Option<Hash128> {
        self.identity
    }
    fn partial(&self) -> bool {
        self.partial
    }
    /// A listed file's stamp is its metadata; an added text's is its
    /// hash, so a set of added texts alone, as standard input's, has none.
    fn metadata_stamps(&self) -> bool {
        self.synthetic.len() < self.files.len()
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        Some(Arc::new(self.clone()))
    }
}

/// How long before the listing a file's last change must lie for its
/// stamp to be trusted: longer than the coarsest file-system timestamp
/// (2 s, FAT) and the kernel's coarse-clock lag.
#[cfg(unix)]
pub(crate) const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);

/// A file's change stamp (`SourceEntry::stamp`, `crates/hd_cache/DESIGN.md`
/// §5.5): its size, modification and change times, inode and device. Any
/// write moves the change time, which no tool can set back, and a
/// replacement (an editor's save by rename, a `git checkout`) brings a new
/// inode. `None` (read the file) when either time is not `SETTLE` before
/// `now`, the time the listing began: a write in the same timestamp tick
/// as the run's read would keep every field (git's racy-clean rule), and a
/// write after `now` lands in a later tick than any trusted time. `None`
/// off Unix, where the standard library gives no change time.
pub(crate) fn stamp(meta: &std::fs::Metadata, now: std::time::SystemTime) -> Option<Hash128> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let settled = now
            .checked_sub(SETTLE)?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        let settled = (
            i64::try_from(settled.as_secs()).ok()?,
            i64::from(settled.subsec_nanos()),
        );
        let mtime = (meta.mtime(), meta.mtime_nsec());
        let ctime = (meta.ctime(), meta.ctime_nsec());
        if mtime >= settled || ctime >= settled {
            return None;
        }
        let mut h = hd_base::StableHasher::new("disk-stamp");
        h.u64(meta.len());
        for t in [mtime.0, mtime.1, ctime.0, ctime.1] {
            h.u64(t.cast_unsigned());
        }
        h.u64(meta.ino());
        h.u64(meta.dev());
        Some(h.finish())
    }
    #[cfg(not(unix))]
    {
        let _ = (meta, now);
        None
    }
}

/// What a directory entry is for a walk: a directory, a regular file, or
/// neither. A symbolic link is judged by its target, through `stat`, which
/// never opens it. FIFOs, sockets and devices are neither, so a walk never
/// opens one: opening a FIFO with no writer blocks forever.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Dir,
    File,
    Other,
}

pub(crate) fn kind_of(entry: &std::fs::DirEntry) -> Kind {
    entry_kind(entry).unwrap_or(Kind::Other)
}

fn entry_kind(entry: &std::fs::DirEntry) -> std::io::Result<Kind> {
    let t = entry.file_type()?;
    let t = if t.is_symlink() {
        std::fs::metadata(entry.path())?.file_type()
    } else {
        t
    };
    Ok(if t.is_dir() {
        Kind::Dir
    } else if t.is_file() {
        Kind::File
    } else {
        Kind::Other
    })
}

/// The bytes of `path` if it is a regular file (after links), else `None`
/// without opening it.
pub(crate) fn read_regular(path: &Path) -> Option<Vec<u8>> {
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    std::fs::read(path).ok()
}

/// A path relative to the package directory at `root`, as discovery lists
/// it: under `src/` when it lies in the package's source root.
pub fn listed_path(root: &Path, rel: &str) -> String {
    let src = source_dir(root);
    match rel
        .strip_prefix(src.as_str())
        .and_then(|r| r.strip_prefix('/'))
    {
        Some(rest) if src != "src" => format!("src/{rest}"),
        _ => rel.to_owned(),
    }
}

/// A package's source root on disk: its `[source] root`, or `src`
/// (`module.manifest.source-root`).
pub fn source_dir(root: &Path) -> String {
    manifest_of(root)
        .ok()
        .flatten()
        .and_then(|m| m.source_root)
        .map_or_else(
            || "src".to_owned(),
            |(dir, _)| dir.trim_end_matches('/').to_owned(),
        )
}

fn walk(
    listing: Listing,
    root: &Path,
    dir: &Path,
    now: std::time::SystemTime,
    out: &mut Vec<SourceEntry>,
) -> Result<(), String> {
    let real = hd_run::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    walk_below(listing, root, dir, now, out, &mut vec![real])
}

/// Lists the sources below `dir`. `open` holds the real paths of the
/// directories being walked, outermost first. A linked directory at or
/// above one of them (`src/loop -> ..`) would be walked again forever, so
/// it is skipped; any other linked directory is walked like a real one.
fn walk_below(
    listing: Listing,
    root: &Path,
    dir: &Path,
    now: std::time::SystemTime,
    out: &mut Vec<SourceEntry>,
    open: &mut Vec<PathBuf>,
) -> Result<(), String> {
    // The stats are how an edit is seen at all without a file-system
    // watcher (git's status does the same); their stamps spare the reads
    // and hashes of every unchanged file (`crates/hd_cache/DESIGN.md` §5.5).
    // cost: per run, one listing per source directory and one `stat` per
    // file: metadata only, no file is opened or read.
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| (e.path(), entry_kind(&e)))
        .collect();
    paths.sort_stable_by(|a, b| a.0.cmp(&b.0));
    for (p, kind) in paths {
        let name = p
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned());
        if name.starts_with('.') || name == "build" {
            continue;
        }
        let source = p.extension().is_some_and(|x| x == "hd");
        let kind = match kind {
            Ok(kind) => kind,
            // A dangling .hd link must not make a format check look clean.
            Err(e) if source && listing == Listing::Format => {
                return Err(format!("{}: {e}", p.display()));
            }
            Err(_) => continue,
        };
        if kind == Kind::Dir {
            let Ok(real) = hd_run::canonicalize(&p) else {
                continue;
            };
            if open.iter().any(|d| d.starts_with(&real)) {
                continue;
            }
            open.push(real);
            walk_below(listing, root, &p, now, out, open)?;
            open.pop();
        } else if kind == Kind::File && source {
            let rel = p
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            let meta = std::fs::metadata(&p).ok();
            out.push(SourceEntry {
                path: rel,
                size: meta.as_ref().map_or(0, std::fs::Metadata::len),
                stamp: meta.and_then(|m| stamp(&m, now)),
            });
        }
    }
    Ok(())
}

/// A package's requirements: each dependency key, as `hd.toml` spells it,
/// and its package index,
/// 0 for the root and `i + 1` for `Program::deps[i]`.
pub type Requires = Vec<(String, u16)>;

pub struct Program {
    pub std: &'static hd_driver::StandardLibrary,
    pub host_packages: Vec<hd_driver::HostPackage>,
    pub dependency_sums: hd_deps::Sum,
    /// Whether its build gives the C tables of the root's C-bound host
    /// traits (`Output::c_tables`), for the header `hd build` writes
    /// (`cli.host.c.header`).
    pub c_tables: bool,
    pub sources: DiskSources,
    pub package: String,
    /// The entry module below the package, as `main`.
    pub entry: String,
    /// The root's requirements, as `Packages::requires` indexes them.
    pub requires: Requires,
    /// The root's dev requirements, in the same form.
    pub dev_requires: Requires,
    /// The packages its path requirements reach.
    pub deps: Vec<DiskPackage>,
    /// What its manifest breaks (`crates/hd_command/DESIGN.md` §7.1 step 1); any error stops
    /// the command before compiling.
    pub problems: Vec<Diag>,
    /// A single-file program's FILE as the command line wrote it
    /// (`cli.diagnostic.file`).
    pub as_written: Option<String>,
    /// Whether it is a single-file program, alone without an `hd.toml`
    /// (`trait.typeid.name.single-file`).
    pub single_file: bool,
    /// The `[capabilities]` table of its package, the valid keys
    /// (`cli.cap.source.production`); empty outside a package.
    pub capabilities: Vec<(String, Grant)>,
    /// Root-only additional grants for tasks and tests.
    pub dev_capabilities: Vec<(String, Grant)>,
    /// Its package's directory, which the table's path entries are
    /// relative to; `None` outside a package.
    pub package_dir: Option<PathBuf>,
    /// Its executables' entry modules, by path below the source root.
    pub entries: Vec<String>,
    /// This selected package's `[lint]` table. Dependency policy is never
    /// carried into the root command.
    pub lint: Option<hd_project::LintTable>,
    /// Its package's `[build] target` (`cli.target.manifest`); `None`
    /// outside a package, without the key, or when the key is invalid.
    pub manifest_target: Option<hd_driver::WasmTarget>,
}

impl Program {
    /// A program of `std` with every other field empty: callers set what
    /// differs and take the rest with `..Program::base(std)`.
    fn base(std: &'static hd_driver::StandardLibrary) -> Program {
        Program {
            std,
            host_packages: Vec::new(),
            dependency_sums: hd_deps::Sum::default(),
            c_tables: false,
            sources: DiskSources::default(),
            package: String::new(),
            entry: String::new(),
            requires: Vec::new(),
            dev_requires: Vec::new(),
            deps: Vec::new(),
            problems: Vec::new(),
            as_written: None,
            single_file: false,
            capabilities: Vec::new(),
            dev_capabilities: Vec::new(),
            package_dir: None,
            entries: Vec::new(),
            lint: None,
            manifest_target: None,
        }
    }
}

/// A package that a path requirement reaches.
pub struct DiskPackage {
    pub name: String,
    /// Its identity, as `hd_deps::Package::identity`.
    pub identity: String,
    pub sources: DiskSources,
    pub requires: Requires,
    /// Selected for a version requirement, rather than a local path.
    pub fetched: bool,
}

impl Program {
    /// Narrows the sources to one program's (`hd_project::in_program`).
    pub fn only_program(&mut self, entry_file: &str) {
        self.sources
            .retain(|path| hd_project::in_program(entry_file, path));
    }

    /// The on-disk directory of a selected package, with the root at index zero.
    pub(crate) fn package_directory(&self, package: u16) -> Option<&Path> {
        if package == 0 {
            self.package_dir.as_deref()
        } else {
            Some(&self.deps.get(usize::from(package) - 1)?.sources.root)
        }
    }

    /// The packages around the root, as the driver takes them.
    pub fn packages(&self) -> Packages<'_> {
        Packages {
            host_packages: self.host_packages.clone(),
            host_declaration_sources: std::iter::once(&self.sources as &dyn SourceSet)
                .chain(
                    self.deps
                        .iter()
                        .map(|dependency| &dependency.sources as &dyn SourceSet),
                )
                .collect(),
            entry_capabilities: true,
            // Only `hd build` of a package with a C provider asks for them.
            c_tables: self.c_tables,
            // `HD_WAT` names every function of the module's text.
            instruction_origins: crate::wat::requested(),
            test_chunks: None,
            std_leaf: None,
            checked: false,
            report: false,
            verify_own: false,
            cache_verification: CacheVerification::Always,
            verify_tir: std::env::var_os("HD_VERIFY").is_some(),
            requires: self.requires.clone(),
            deps: self
                .deps
                .iter()
                .map(|d| Dependency {
                    name: d.name.clone(),
                    identity: d.identity.clone(),
                    sources: &d.sources,
                    requires: d.requires.clone(),
                    fetched: d.fetched,
                })
                .collect(),
            entries: self.entries.clone(),
            dev_requires: self.dev_requires.clone(),
            profile: None,
            single_file: self.single_file,
            build_profile: BuildProfile::Checked,
            target: hd_driver::EngineTarget::default(),
            // `cli.target.select`: `--target`, else `[build] target`,
            // else Wasm32.
            wasm_target: crate::target_flag()
                .or(self.manifest_target)
                .unwrap_or(hd_driver::WasmTarget::Wasm32),
            features: None,
            level: hd_driver::OptLevel::Dev,
            pipeline: None,
            doc_scopes: false,
            resolve_trace: false,
            check_roots: None,
            query: None,
            check_output: hd_driver::CheckOutput::default(),
            session: None,
            reuse: None,
            discovered: None,
            inputs_from: None,
            failed_inputs: &[],
            body_fuel: None,
        }
    }
}

/// A package directory's manifest, if it has one.
fn manifest_of(dir: &Path) -> Result<Option<Manifest>, String> {
    match std::fs::read_to_string(dir.join("hd.toml")) {
        Ok(text) => parse_manifest(&text)
            .map(Some)
            .map_err(|e| format!("{}: {e}", dir.join("hd.toml").display())),
        Err(_) => Ok(None),
    }
}

/// Where selection starts for the package at `root`, and the directory of
/// its `hd.sum`: the package and the other members of its workspace, with
/// the workspace root (`module.workspace.selection`,
/// `module.workspace.sum`), or the package alone (`module.sum.records`).
pub fn selection_start(root: &Path) -> (PathBuf, Vec<PathBuf>) {
    let Some((ws, members)) = enclosing_workspace(root) else {
        return (root.to_path_buf(), vec![root.to_path_buf()]);
    };
    let same = |a: &Path, b: &Path| {
        hd_run::canonicalize(a).is_ok_and(|a| hd_run::canonicalize(b).ok() == Some(a))
    };
    let mut all = vec![root.to_path_buf()];
    all.extend(members.into_iter().filter(|m| !same(m, root)));
    (ws, all)
}

/// The `hd.sum` in `dir`, empty when it has none, or the line and message
/// of why it cannot be read.
pub fn read_sum(dir: &Path) -> Result<hd_deps::Sum, (u32, String)> {
    match std::fs::read_to_string(dir.join("hd.sum")) {
        Ok(text) => hd_deps::Sum::parse(&text).map_err(|e| (e.line, e.message)),
        Err(_) => Ok(hd_deps::Sum::default()),
    }
}

/// A local package's host identity (`module.host.package.local-identity`):
/// its directory relative to the root package's, `/`-separated, `.` for
/// the root itself. The module a build writes names the package by its
/// hash, so the same source gives the same bytes in any directory, as
/// rustc's `--remap-path-prefix` and Go's `-trimpath` keep the build
/// directory out of what they write. Unlike them it needs no flag: the
/// path from the root is all a provider lookup needs, since a build and
/// its run select from the same root. Only a package on another volume
/// than the root keeps its absolute directory. O(path components).
fn local_host_identity(root: &Path, dir: &Path) -> String {
    match shown_from(root, dir) {
        shown if shown.is_empty() => ".".to_owned(),
        shown => shown,
    }
}

/// `path` as shown from the directory `from`: relative to it when both
/// are below one directory, else as it is.
pub fn shown_from(from: &Path, path: &Path) -> String {
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = path.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return path.display().to_string();
    }
    let mut parts: Vec<String> = vec!["..".to_owned(); from.len() - common];
    parts.extend(
        to[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

/// A dependency problem as a diagnostic at its line of `hd.toml`, shown
/// from the directory `from`.
pub fn problem_diag(from: &Path, p: &hd_deps::Problem) -> Diag {
    let file = shown_from(from, &p.place.dir.join("hd.toml"));
    Diag::error(p.code, &p.message).at(&file, Some(p.place.line as usize))
}

/// The successful dependency selection shared by the members of one
/// command (`module.workspace.selection`). Sources, diagnostics and the
/// root-relative dependency order still belong to each member.
#[derive(Default)]
pub(crate) struct WorkspaceSelection {
    graphs: Vec<hd_deps::Selection>,
    members: HashMap<PathBuf, (usize, usize)>,
    #[cfg(test)]
    selections: std::cell::Cell<usize>,
}

impl WorkspaceSelection {
    pub(crate) fn load(&mut self, root: &Path) -> Result<Program, String> {
        load_with_selection(root, "main", Some(self))
    }

    fn remember(&mut self, workspace: &Path, members: &[PathBuf], graph: hd_deps::Selection) {
        // cost: one index over the selected graph and one pass over
        // member paths. A path dependency is not itself a member. An
        // intervening manifest can also give a listed member a different
        // enclosing workspace, in which case it selects for itself.
        let indices: HashMap<_, _> = graph
            .packages
            .iter()
            .enumerate()
            .map(|(i, p)| (p.dir.as_path(), i))
            .collect();
        for member in members {
            let Ok(dir) = hd_run::canonicalize(member) else {
                continue;
            };
            if let Some(&i) = indices.get(dir.as_path())
                && dir.parent().and_then(nearest_manifest).as_deref() == Some(workspace)
            {
                self.members.insert(dir, (self.graphs.len(), i));
            }
        }
        self.graphs.push(graph);
    }
}

/// The packages the root's requirements reach, selected and fetched
/// (`cli.dep.implicit-fetch`), in the order they are first reached, and
/// the root's own requirements and dev requirements, with the problems of
/// the selection at their lines. Only the root's `[dev-dependencies]` are
/// linked (`module.select.dev-dependencies`). One directory or version is
/// one package, so a cycle stays finite, and the build reports it
/// (`module.cycle.package`). Native fetching may append asset pins, but
/// never source pins (`cli.dep.build-records`).
fn dependencies(
    root: &Path,
    workspace: Option<&mut WorkspaceSelection>,
) -> Result<Dependencies, String> {
    if manifest_of(root)?.is_none() {
        return Ok(Dependencies::default());
    }
    let canonical = hd_run::canonicalize(root).map_err(|e| e.to_string())?;
    if let Some(shared) = &workspace
        && let Some(&(graph, i)) = shared.members.get(&canonical)
    {
        return selected_dependencies(&canonical, &shared.graphs[graph], i, Vec::new());
    }
    let (sum_dir, members) = selection_start(root);
    let mut problems = Vec::new();
    let sum = read_sum(&sum_dir).unwrap_or_else(|(line, message)| {
        let file = shown_from(&canonical, &sum_dir.join("hd.sum"));
        problems.push((
            None,
            Diag::error(None, &message).at(&file, Some(line as usize)),
        ));
        hd_deps::Sum::default()
    });
    let mut progress = |key: &str| eprintln!("hd: fetching {key}");
    let mut remote = hd_deps::Remote::new(hd_deps::Cache::new(crate::cache_root()), &mut progress);
    #[cfg(test)]
    if let Some(shared) = &workspace {
        shared.selections.set(shared.selections.get() + 1);
    }
    let sel = hd_deps::select(
        &members,
        &sum,
        hd_deps::Mode::Verify,
        &mut remote,
        TOOLCHAIN,
    );
    #[cfg(feature = "wasmtime")]
    let mut sel = sel;
    #[cfg(feature = "wasmtime")]
    if problems.is_empty() && sel.problems.is_empty() {
        match crate::native_assets::prepare_selected(&mut sel, &members) {
            Ok(changed) => {
                if changed {
                    // Source pins are already verified. Only first-download asset
                    // pins may be appended by an implicit fetch (`cli.dep.build-records`).
                    let mut updated = sum;
                    let before = updated.entries.len();
                    for (key, hash) in &sel.sums {
                        if hd_deps::sum::asset_source(key).is_some() {
                            updated
                                .entries
                                .entry(key.clone())
                                .or_insert_with(|| hash.clone());
                        }
                    }
                    if updated.entries.len() != before {
                        crate::dep_cmd::write_files(&[(sum_dir.join("hd.sum"), updated.text())])?;
                    }
                }
            }
            Err(diags) => problems.extend(diags.into_iter().map(|diag| (None, diag))),
        }
    }
    for p in &sel.problems {
        let line = (p.place.dir == canonical).then_some(p.place.line);
        problems.push((line, problem_diag(&canonical, p)));
    }
    if sel.packages.first().is_none_or(|p| p.dir != canonical) {
        return Ok(Dependencies {
            problems,
            ..Dependencies::default()
        });
    }
    // An error is ordered and located relative to the root that selected
    // it. Preserve that order by sharing only successful selections.
    let deps = selected_dependencies(&canonical, &sel, 0, problems)?;
    if let Some(shared) = workspace
        && members.len() > 1
        && deps.problems.is_empty()
    {
        shared.remember(&sum_dir, &members, sel);
    }
    Ok(deps)
}

fn selected_dependencies(
    canonical: &Path,
    sel: &hd_deps::Selection,
    first_index: usize,
    problems: Vec<(Option<u32>, Diag)>,
) -> Result<Dependencies, String> {
    let first = &sel.packages[first_index];
    // The root's part of the graph, the root first.
    let mut index: hd_base::HashMap<usize, u16> = [(first_index, 0)].into_iter().collect();
    let mut order = vec![first_index];
    let mut next = 0;
    while next < order.len() {
        let p = &sel.packages[order[next]];
        let dev: &[(String, usize)] = if next == 0 { &p.dev_requires } else { &[] };
        for (_, t) in p.requires.iter().chain(dev) {
            if !index.contains_key(t) {
                index.insert(*t, u16::try_from(order.len()).map_err(|e| e.to_string())?);
                order.push(*t);
            }
        }
        next += 1;
    }
    let edges = |list: &[(String, usize)]| -> Requires {
        list.iter().map(|(n, t)| (n.clone(), index[t])).collect()
    };
    let mut deps = Vec::new();
    for &i in &order[1..] {
        let p = &sel.packages[i];
        let (sources, name) = sources_listed(&p.dir, Listing::Library)?;
        deps.push(DiskPackage {
            name,
            identity: p.identity.clone(),
            sources,
            requires: edges(&p.requires),
            fetched: p.fetched.is_some(),
        });
    }
    let host_packages = order
        .iter()
        .map(|&i| {
            let p = &sel.packages[i];
            hd_driver::HostPackage {
                package: index[&i],
                identity: match p.fetched {
                    Some(_) => p.identity.clone(),
                    None => local_host_identity(&first.dir, &p.dir),
                },
                versioned_source: p.fetched.clone(),
                declarations: p.manifest.host.clone(),
                manifest: shown_from(canonical, &p.dir.join("hd.toml")),
            }
        })
        .collect();
    Ok(Dependencies {
        // cost: one ordered range per selected package, copying only its
        // existing asset pins; no second hd.sum read or source-pin clone.
        dependency_sums: hd_deps::Sum {
            entries: order
                .iter()
                .filter_map(|&i| sel.packages[i].fetched.as_deref())
                .flat_map(|source| {
                    let prefix = format!("{source}/native/");
                    sel.sums
                        .range(prefix.clone()..)
                        .take_while(move |(key, _)| key.starts_with(&prefix))
                        .map(|(key, hash)| (key.clone(), hash.clone()))
                })
                .collect(),
        },
        host_packages,
        requires: edges(&first.requires),
        dev_requires: edges(&first.dev_requires),
        deps,
        problems,
    })
}

/// What `dependencies` finds for a package.
#[derive(Default)]
struct Dependencies {
    dependency_sums: hd_deps::Sum,
    host_packages: Vec<hd_driver::HostPackage>,
    requires: Requires,
    dev_requires: Requires,
    deps: Vec<DiskPackage>,
    /// The selection's problems, with the line of the root's `hd.toml`
    /// each is at, if any.
    problems: Vec<(Option<u32>, Diag)>,
}

/// A package name for a root without `hd.toml`: its directory's name.
/// The name `std` is the standard library's identity, which the driver
/// and the module table read as std itself, so a directory named `std`,
/// as `lib/std` of this repository, takes the prefixed name as a
/// directory whose name starts with a digit does (#1714).
fn default_name(root: &Path) -> String {
    let raw = hd_run::canonicalize(root)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || name == "std" {
        format!("p{name}")
    } else {
        name
    }
}

/// The nearest directory at or above `start` that holds `hd.toml`.
fn nearest_manifest(start: &Path) -> Option<PathBuf> {
    let start = hd_run::canonicalize(start).ok()?;
    start
        .ancestors()
        .find(|d| d.join("hd.toml").is_file())
        .map(Path::to_path_buf)
}

/// The package directory of package mode (`cli.mode.package.nearest`): the
/// nearest `hd.toml` at or above `start`, when it declares a package. A
/// manifest that does not parse counts as one, so its error is reported.
pub fn package_root(start: &Path) -> Option<PathBuf> {
    let dir = nearest_manifest(start)?;
    match manifest_of(&dir) {
        Ok(Some(m)) if !m.declares_package => None,
        _ => Some(dir),
    }
}

/// The members of workspace mode (`cli.mode.workspace`): when the nearest
/// `hd.toml` at or above `start` is a workspace manifest, its directory and
/// each member's directory, in `members` order.
pub fn workspace_root(start: &Path) -> Option<(PathBuf, Vec<PathBuf>)> {
    let dir = nearest_manifest(start)?;
    let m = manifest_of(&dir).ok()??;
    if m.declares_package {
        return None;
    }
    let members = m.workspace?.members.iter().map(|p| dir.join(p)).collect();
    Some((dir, members))
}

/// The workspace a command finds from `start`: at its root
/// (`cli.mode.workspace`), or around the package of package mode when the
/// nearest workspace manifest above it lists the package as a member
/// (`cli.mode.member`). Its directory and its members' directories.
fn enclosing_workspace(start: &Path) -> Option<(PathBuf, Vec<PathBuf>)> {
    if let Some(ws) = workspace_root(start) {
        return Some(ws);
    }
    let package = package_root(start)?;
    let (root, members) = workspace_root(package.parent()?)?;
    members
        .iter()
        .any(|m| hd_run::canonicalize(m).ok().as_ref() == Some(&package))
        .then_some((root, members))
}

/// `dir` below the workspace root `ws`, with `/` separators: how a command
/// names a member.
pub fn member_path(ws: &Path, dir: &Path) -> String {
    dir.strip_prefix(ws)
        .unwrap_or(dir)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The members a command works on, each with [`member_path`]: the ones
/// `-p` selects, else every member when `start` is in workspace mode;
/// `None` when neither applies and the command falls back to one package.
pub fn scope(start: &Path, packages: &[String]) -> Result<Option<Vec<(PathBuf, String)>>, String> {
    if !packages.is_empty() {
        return select_members(start, packages).map(Some);
    }
    Ok(workspace_root(start).map(|(ws, members)| {
        members
            .into_iter()
            .map(|dir| {
                let rel = member_path(&ws, &dir);
                (dir, rel)
            })
            .collect()
    }))
}

/// The members that `-p NAME` flags select (`cli.workspace.select.*`): by
/// package name, wherever the command finds the workspace, each with its
/// directory below the workspace root; a NAME that names no member is an
/// error.
pub fn select_members(start: &Path, names: &[String]) -> Result<Vec<(PathBuf, String)>, String> {
    let Some((root, members)) = enclosing_workspace(start) else {
        return Err(
            "`-p NAME` selects a workspace member, and no workspace is at or above here".to_owned(),
        );
    };
    let by_name: Vec<(PathBuf, String, String)> = members
        .into_iter()
        .map(|dir| {
            let name = package_name(&dir).unwrap_or_default();
            let rel = member_path(&root, &dir);
            (dir, rel, name)
        })
        .collect();
    let mut out = Vec::new();
    for n in names {
        match by_name.iter().find(|(_, _, name)| name == n) {
            Some((dir, rel, _)) => {
                if !out.iter().any(|(d, _): &(PathBuf, String)| d == dir) {
                    out.push((dir.clone(), rel.clone()));
                }
            }
            None => {
                return Err(format!(
                    "`-p {n}` names no member of the workspace at {}; its members are {}",
                    root.display(),
                    by_name
                        .iter()
                        .map(|(_, _, name)| format!("`{name}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
    }
    Ok(out)
}

/// Reads `-p NAME` or `--package NAME` (or `--package=NAME`) at `args[i]`:
/// the name and how many words it took, or `None` for another word.
pub fn package_flag(
    args: &[std::ffi::OsString],
    i: usize,
) -> Option<Result<(String, usize), String>> {
    let text = args.get(i)?.to_string_lossy();
    if text == "-p" || text == "--package" {
        return Some(
            args.get(i + 1)
                .map(|v| (v.to_string_lossy().into_owned(), 2))
                .ok_or_else(|| format!("`{text}` needs a NAME")),
        );
    }
    text.strip_prefix("--package=")
        .map(|v| Ok((v.to_owned(), 1)))
}

/// A directory of a workspace's `members` or `exclude` list, normalized for
/// comparison: no `./` and no trailing `/`.
fn listed(list: &[String], rel: &str) -> bool {
    list.iter().any(|p| {
        let p = p.trim_end_matches('/');
        p.strip_prefix("./").unwrap_or(p) == rel
    })
}

/// `cli.mode.member.unlisted`: the package at `root` lies under a
/// workspace manifest that neither lists it in `members` nor in `exclude`.
/// The error names that manifest.
fn unlisted_member(root: &Path) -> Result<Option<Diag>, String> {
    let root = hd_run::canonicalize(root).map_err(|e| e.to_string())?;
    for dir in root.ancestors().skip(1) {
        let Some(m) = manifest_of(dir)? else { continue };
        let Some(w) = m.workspace.filter(|_| !m.declares_package) else {
            continue;
        };
        let rel = root
            .strip_prefix(dir)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if listed(&w.members, &rel) || listed(&w.exclude, &rel) {
            return Ok(None);
        }
        let file = format!("{}hd.toml", "../".repeat(rel.split('/').count()));
        let text = std::fs::read_to_string(dir.join("hd.toml")).map_err(|e| e.to_string())?;
        let mut d = Diag::error(
            Some(Code::InvalidManifest),
            &format!(
                "this package lies under the workspace manifest `{}`, which neither lists `{rel}` in `members` nor in `exclude`; add it to one",
                dir.join("hd.toml").display()
            ),
        )
        .at(&file, Some(w.line as usize));
        for (key, message) in [
            ("members", format!("add `{rel}` to `members`")),
            ("exclude", format!("add `{rel}` to `exclude`")),
        ] {
            if let Some(new) = hd_project::edit::add_to_workspace_list(&text, key, &rel)
                && let Some(edit) = text_edit(&file, &text, &new)
            {
                d.fixes.push(Fix {
                    message,
                    edits: vec![edit],
                    exact: false,
                });
            }
        }
        return Ok(Some(d));
    }
    Ok(None)
}

/// The one edit that turns `old` into `new`: it replaces what lies between
/// their shared start and shared end.
fn text_edit(file: &str, old: &str, new: &str) -> Option<Edit> {
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !(old.is_char_boundary(start) && new.is_char_boundary(start)) {
        start -= 1;
    }
    let room = old.len().min(new.len()) - start;
    let mut tail = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !(old.is_char_boundary(old.len() - tail) && new.is_char_boundary(new.len() - tail)) {
        tail -= 1;
    }
    Some(Edit {
        file: file.to_owned(),
        start: u32::try_from(start).ok()?,
        end: u32::try_from(old.len() - tail).ok()?,
        text: new[start..new.len() - tail].to_owned(),
    })
}

/// The package name of a root directory: from its `hd.toml`.
pub fn package_name(root: &Path) -> Result<String, String> {
    match std::fs::read_to_string(root.join("hd.toml")) {
        Ok(text) => Ok(parse_manifest(&text)
            .map_err(|e| format!("hd.toml: {e}"))?
            .name),
        Err(_) => Ok(default_name(root)),
    }
}

/// A single file uses its directory's manifest name when valid. A reserved
/// or dotted name stops the command at the manifest's name line, before
/// checking; use a safe directory-derived identity while reporting it.
fn single_file_package(dir: &Path, written: &Path) -> Result<(String, Vec<Diag>), String> {
    let Some(manifest) = manifest_of(dir)? else {
        return Ok((default_name(dir), Vec::new()));
    };
    if let Some(problem) = hd_project::package_name_problem(&manifest) {
        let file = written.join("hd.toml").to_string_lossy().replace('\\', "/");
        let d = Diag::error(problem.code, &problem.message)
            .at(&file, problem.line.map(|line| line as usize));
        return Ok((default_name(dir), vec![d]));
    }
    Ok((manifest.name, Vec::new()))
}

/// The sources and the package name of a root directory. A package with a
/// source root has the files under it, its test root and `tasks`
/// (`module.manifest.source-root`, `cli.task.file`), so a path dependency
/// in a directory of its own is no part of it. A directory without that
/// layout has every file under it.
pub fn sources_of(root: &Path) -> Result<(DiskSources, String), String> {
    sources_listed(root, Listing::Package)
}

/// The full package, reporting unresolved source links to the formatter.
pub(crate) fn format_sources(root: &Path) -> Result<DiskSources, String> {
    sources_listed(root, Listing::Format).map(|(sources, _)| sources)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Listing {
    Library,
    Package,
    Format,
}

/// [`sources_of`], with tests and tasks only for a whole package. A
/// dependency is used through its library alone: its tests and tasks are
/// no modules a dependent reaches (`cli.task.no-path`), so its listing
/// skips them and is partial, keeping their rows in the set's records.
/// Cost: one `stat` per library file, none per test or task file.
fn sources_listed(root: &Path, listing: Listing) -> Result<(DiskSources, String), String> {
    let whole = listing != Listing::Library;
    let package = package_name(root)?;
    let src = source_dir(root);
    let mut files = Vec::new();
    // Taken before any file is listed, so a write after it is never
    // trusted as settled (`stamp`).
    let now = std::time::SystemTime::now();
    if root.join("hd.toml").is_file() && root.join(&src).is_dir() {
        let dirs = if whole { &["tasks", "tests"][..] } else { &[] };
        for dir in std::iter::once(src.as_str()).chain(dirs.iter().copied()) {
            if root.join(dir).is_dir() {
                walk(listing, root, &root.join(dir), now, &mut files)?;
            }
        }
    } else {
        walk(listing, root, root, now, &mut files)?;
    }
    let identity = hd_run::canonicalize(root).ok().map(|real| {
        let mut h = hd_base::StableHasher::new("disk-sources");
        h.str(&real.to_string_lossy());
        h.str(&src);
        h.finish()
    });
    let mut sources = DiskSources {
        root: root.to_path_buf(),
        src: (src != "src").then_some(src),
        identity,
        partial: !whole,
        ..DiskSources::default()
    };
    sources.files = files
        .into_iter()
        .map(|e| SourceEntry {
            path: sources.listed(&e.path),
            ..e
        })
        .collect();
    Ok((sources, package))
}

/// Whether FILE, canonical, lies under one of the roots of the package at
/// `root`: the source root, the test root, or `tasks`
/// (`cli.package.no-root`). A package with no source directory takes every
/// file under it, as `sources_of` does.
pub fn under_root(root: &Path, full: &Path) -> bool {
    let src = source_dir(root);
    if !root.join(&src).is_dir() {
        return true;
    }
    [src.as_str(), "tasks", "tests"]
        .iter()
        .any(|dir| full.starts_with(root.join(dir)))
}

/// Whether FILE is a single-file program for `hd check` and `hd test`
/// (`cli.file.check-test`, `cli.package.no-root`): no package holds it, or
/// the package holds it under no root. `full` is canonical.
pub fn is_alone(full: &Path) -> bool {
    let dir = full.parent().unwrap_or(Path::new("."));
    package_root(dir).is_none_or(|root| !under_root(&root, full))
}

/// FILE as a single-file program, whether or not a package holds it
/// (`cli.file.run`): only FILE is a source, and it may use only std
/// (`module.single-file.definition`).
pub fn load_file(target: &Path) -> Result<Program, String> {
    if target.extension().is_none_or(|x| x != "hd") {
        return Err(format!("{}: not an .hd file", target.display()));
    }
    let root = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .ok_or("not a file")?
        .to_string_lossy()
        .into_owned();
    // The manifest's path as written, as the file's is
    // (`cli.diagnostic.file`).
    let written = target.parent().unwrap_or(Path::new(""));
    let (package, problems) = single_file_package(root, written)?;
    let as_written = Some(target.to_string_lossy().into_owned());
    // Taken before the file's metadata, as `sources_of` takes it before
    // the listing: a write after it is never trusted as settled (`stamp`).
    let now = std::time::SystemTime::now();
    let meta = std::fs::metadata(target).ok();
    let files = vec![SourceEntry {
        path: name.clone(),
        size: meta.as_ref().map_or(0, std::fs::Metadata::len),
        stamp: meta.as_ref().and_then(|m| stamp(m, now)),
    }];
    // The set's name across runs is the file's real path, in a domain of
    // its own: a package whose directory holds the file is another set.
    let identity = hd_run::canonicalize(target).ok().map(|real| {
        let mut h = hd_base::StableHasher::new("disk-file");
        h.str(&real.to_string_lossy());
        h.finish()
    });
    Ok(Program {
        sources: DiskSources {
            root: root.to_path_buf(),
            files,
            identity,
            ..DiskSources::default()
        },
        package,
        entry: module_below(&name),
        problems,
        single_file: true,
        as_written,
        capabilities: match package_root(root) {
            Some(r) => capabilities(&r)?,
            None => Vec::new(),
        },
        package_dir: package_root(root),
        ..Program::base(crate::stdlib::library()?)
    })
}

/// A single-file program read from standard input (`cli.stdin.program`):
/// the text as a synthetic `main.hd`, alone as a file with no `hd.toml`
/// above it is: no package sources, requirements, or capabilities.
pub fn load_stdin(text: &str) -> Result<Program, String> {
    let root = std::env::current_dir().unwrap_or(PathBuf::from("."));
    let (package, problems) = single_file_package(&root, Path::new(""))?;
    // One name for every standard input: its one file's stamp is its
    // text's hash (`add_synthetic`), so its last-run record and stored
    // results are keyed by the text, and a new text replaces the record
    // instead of adding one.
    let mut sources = DiskSources {
        root,
        identity: Some(hd_base::StableHasher::new("disk-stdin").finish()),
        ..DiskSources::default()
    };
    sources.add_synthetic("main.hd", text);
    Ok(Program {
        sources,
        package,
        entry: module_below("main.hd"),
        problems,
        single_file: true,
        ..Program::base(crate::stdlib::library()?)
    })
}

/// The scope of a REPL session started in `cwd`: the package of package
/// mode, whose `src/lib.hd`, modules and dependencies the session uses
/// (`cli.repl.package.*`), or outside any package, and at a workspace
/// root, no sources: the session uses only `std` (`cli.repl.outside`,
/// `cli.workspace.repl`). The session's inputs are added as synthetic
/// `repl#N` files.
pub fn load_session(cwd: &Path) -> Result<Program, String> {
    if let Some(root) = package_root(cwd) {
        return load_package(&root, "src/lib.hd");
    }
    Ok(Program {
        sources: DiskSources {
            root: cwd.to_path_buf(),
            ..DiskSources::default()
        },
        package: SESSION_PACKAGE.to_owned(),
        entry: String::new(),
        ..Program::base(crate::stdlib::library()?)
    })
}

/// The package name of a REPL session outside any package. Its inputs are
/// files of no folder, so the name never meets a directory's.
const SESSION_PACKAGE: &str = "repl";

/// The whole package at `root`, with the packages it requires, and the
/// package-relative file `entry` as its entry module.
pub fn load_package(root: &Path, entry: &str) -> Result<Program, String> {
    load_with_selection(root, entry, None)
}

fn load_with_selection(
    root: &Path,
    entry: &str,
    workspace: Option<&mut WorkspaceSelection>,
) -> Result<Program, String> {
    let _span = hd_base::trace::span("phase", || "load package".to_owned());
    if let Some(d) = manifest_syntax_problem(root) {
        // Nothing else of the package can be read: the program has no
        // sources, and its one problem stops the command.
        return Ok(Program {
            sources: DiskSources {
                root: root.to_path_buf(),
                ..DiskSources::default()
            },
            package: default_name(root),
            entry: module_below(entry),
            problems: vec![d],
            package_dir: Some(root.to_path_buf()),
            ..Program::base(crate::stdlib::library()?)
        });
    }
    let sources = sources_of(root)?;
    loaded_package(root, entry, sources, dependencies(root, workspace)?, true)
}

/// The selected dependency graph already treats this root as a fetched
/// package, including same-repository versioned path dependencies.
pub(crate) fn load_selected_package(
    root: &Path,
    entry: &str,
    selection: &hd_deps::Selection,
    first: usize,
) -> Result<Program, String> {
    let canonical = hd_run::canonicalize(root).map_err(|e| e.to_string())?;
    let problems = selection
        .problems
        .iter()
        .map(|p| {
            let line = (p.place.dir == canonical).then_some(p.place.line);
            (line, problem_diag(&canonical, p))
        })
        .collect();
    let sources = sources_of(root)?;
    loaded_package(
        root,
        entry,
        sources,
        selected_dependencies(&canonical, selection, first, problems)?,
        false,
    )
}

fn loaded_package(
    root: &Path,
    entry: &str,
    (sources, package): (DiskSources, String),
    selected: Dependencies,
    local_paths: bool,
) -> Result<Program, String> {
    let Dependencies {
        dependency_sums,
        host_packages,
        requires,
        dev_requires,
        deps,
        problems,
    } = selected;
    let problems = manifest_problems(root, &package, problems, local_paths)?;
    let manifest = manifest_of(root)?;
    let manifest_target = (manifest.as_ref())
        .and_then(|m| m.build_target.as_ref())
        .and_then(|(t, _)| hd_driver::WasmTarget::parse(t.as_deref()?));
    let lint = manifest.and_then(|manifest| manifest.lint);
    let entries = executables(root, &package)
        .iter()
        .filter(|e| e.file.starts_with("src/"))
        .map(|e| module_below(&e.file))
        .collect();
    Ok(Program {
        sources,
        package,
        host_packages,
        dependency_sums,
        entry: module_below(entry),
        requires,
        dev_requires,
        deps,
        problems,
        capabilities: capabilities(root)?,
        dev_capabilities: dev_capabilities(root)?,
        package_dir: Some(root.to_path_buf()),
        entries,
        lint,
        manifest_target,
        ..Program::base(crate::stdlib::library()?)
    })
}

/// A TOML syntax error in the package's `hd.toml`, as the diagnostic
/// `invalid-manifest` at the position it starts at
/// (`cli.manifest.invalid.syntax`).
pub fn manifest_syntax_problem(root: &Path) -> Option<Diag> {
    let text = std::fs::read_to_string(root.join("hd.toml")).ok()?;
    let e = parse_manifest(&text).err()?;
    let mut d = Diag::error(
        Some(Code::InvalidManifest),
        &format!("`hd.toml` is not valid TOML: {}", e.message),
    )
    .at("hd.toml", e.at.map(|(l, _)| l as usize));
    if let Some((_, c)) = e.at {
        d.column = Some(c as usize);
    }
    Some(d)
}

/// The valid keys of a package's `[capabilities]` table (`cli.cap.table`);
/// `manifest_problems` reports the others.
fn capabilities(root: &Path) -> Result<Vec<(String, Grant)>, String> {
    Ok(valid_grants(
        manifest_of(root)?.map_or_default(|m| m.capabilities),
    ))
}

/// Root-only additional grants; dependency manifests never supply these.
fn dev_capabilities(root: &Path) -> Result<Vec<(String, Grant)>, String> {
    Ok(valid_grants(
        manifest_of(root)?.map_or_default(|m| m.dev_capabilities),
    ))
}

/// Tests share production and development grants, with deny winning.
pub fn test_capabilities(root: &Path) -> Result<Vec<(String, Grant)>, String> {
    Ok(crate::caps::development_grants(
        &capabilities(root)?,
        &dev_capabilities(root)?,
    ))
}

impl Program {
    pub fn execution_capabilities(&self) -> Vec<(String, Grant)> {
        if self.entry == "$tasks" || self.entry.starts_with("$tasks.") {
            crate::caps::development_grants(&self.capabilities, &self.dev_capabilities)
        } else {
            self.capabilities.clone()
        }
    }
}

/// The entries of a grant table whose key and value are valid.
fn valid_grants(table: Vec<(String, Option<Grant>, u32)>) -> Vec<(String, Grant)> {
    table
        .into_iter()
        .filter_map(|(k, g, _)| {
            let g = g?;
            hd_project::grant_problem(&k, &g)
                .is_none()
                .then_some((k, g))
        })
        .collect()
}

/// Whether `dir` holds a manifest that declares a package
/// (`module.path-dep.no-package`).
pub(crate) fn declares_package(dir: &Path) -> Result<bool, String> {
    Ok(manifest_of(dir)?.is_some_and(|m| !m.name.is_empty()))
}

/// What the root manifest breaks, in line order: the rules of the manifest
/// alone (`hd_project::problems`), then those that need the disk: a path
/// requirement's package and library (`module.path-dep.no-package`,
/// `cli.dep.no-library`), the selection's `dependency` problems, such as a
/// missing or differing `hd.sum` entry (`cli.dep.missing-sum`,
/// `cli.dep.verify`), and a task named as an executable
/// (`cli.task.name-clash`).
fn manifest_problems(
    root: &Path,
    package: &str,
    dependency: Vec<(Option<u32>, Diag)>,
    local_paths: bool,
) -> Result<Vec<Diag>, String> {
    const FILE: &str = "hd.toml";
    let Some(m) = manifest_of(root)? else {
        return Ok(Vec::new());
    };
    let own = hd_project::problems(&m, TOOLCHAIN);
    let mut out: Vec<(Option<u32>, Diag)> = dependency;
    // Fetched path requirements have already been translated and checked
    // by the selector; their siblings are separate cached package trees.
    for r in m
        .dependencies
        .iter()
        .chain(&m.dev_dependencies)
        .filter(|_| local_paths)
    {
        if own
            .iter()
            .any(|p| p.line == Some(r.line) && p.severity == Severity::Error)
        {
            continue;
        }
        let Some(dir) = &r.path else { continue };
        let dir_path = root.join(dir);
        let message = if !declares_package(&dir_path)? {
            format!(
                "`{}` requires the directory `{dir}`, which holds no package: it has no `hd.toml` with a `[package]` section",
                r.key
            )
        } else if !dir_path
            .join(source_dir(&dir_path))
            .join("lib.hd")
            .is_file()
        {
            format!(
                "`{}` requires the package in `{dir}`, which has no library (`src/lib.hd`), so no package can depend on it",
                r.key
            )
        } else {
            continue;
        };
        out.push((
            Some(r.line),
            Diag::error(Some(Code::InvalidRequirement), &message).at(FILE, Some(r.line as usize)),
        ));
    }
    for p in own {
        out.push((
            p.line,
            Diag::new(p.code, p.severity, &p.message).at(FILE, p.line.map(|l| l as usize)),
        ));
    }
    out.extend(executable_problems(root, &m));
    out.sort_stable_by_key(|(line, _)| *line);
    if let Some(d) = unlisted_member(root)? {
        out.insert(0, (None, d));
    }
    let executables = executables(root, package);
    for t in tasks(root) {
        if executables.iter().any(|e| e.name == t.name) {
            out.push((
                None,
                Diag::error(
                    Some(Code::DuplicateExecutableName),
                    &format!(
                        "the task `{}` and an executable have the same name; rename `{}`",
                        t.name, t.file
                    ),
                )
                .at(FILE, None),
            ));
        }
    }
    Ok(out.into_iter().map(|(_, d)| d).collect())
}

/// The `[[executable]]` rules that need the disk or the whole table:
/// a `module` that names no module (`cli.exe.missing-module`), two
/// executables with one name (`cli.exe.several`), and a `src/main.hd` that
/// no table names (`cli.exe.main-unlisted`), whose fix-it adds a table for
/// it.
fn executable_problems(root: &Path, m: &Manifest) -> Vec<(Option<u32>, Diag)> {
    const FILE: &str = "hd.toml";
    let mut out = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for e in &m.executables {
        let (Some(name), Some(module)) = (&e.name, &e.module) else {
            continue;
        };
        if module_file(root, module).is_none() {
            out.push((
                Some(e.line),
                Diag::error(
                    Some(Code::MissingEntryPoint),
                    &format!(
                        "the executable `{name}` names the module `{module}`, and the package has no `{}/{}.hd`",
                        source_dir(root),
                        module.replace('.', "/")
                    ),
                )
                .at(FILE, Some(e.line as usize)),
            ));
        }
        if names.contains(&name.as_str()) {
            out.push((
                Some(e.line),
                Diag::error(
                    Some(Code::DuplicateExecutableName),
                    &format!("two executables are named `{name}`; rename one"),
                )
                .at(FILE, Some(e.line as usize)),
            ));
        }
        names.push(name);
    }
    let listed = m
        .executables
        .iter()
        .any(|e| e.module.as_deref() == Some("main"));
    if !m.executables.is_empty() && !listed && root.join(source_dir(root)).join("main.hd").is_file()
    {
        let end = std::fs::metadata(root.join(FILE))
            .map_or(0, |f| u32::try_from(f.len()).unwrap_or(u32::MAX));
        let mut d = Diag::error(
            Some(Code::UnlistedEntry),
                "`src/main.hd` is no executable, since `hd.toml` has `[[executable]]` tables and none names module `main`; add one for it, or rename the file",
        )
        .at(FILE, None);
        d.fixes.push(Fix {
            message: format!(
                "add an `[[executable]]` table for `src/main.hd` named `{}`",
                m.name
            ),
            edits: vec![Edit {
                file: FILE.to_owned(),
                start: end,
                end,
                text: format!(
                    "\n[[executable]]\nname = \"{}\"\nmodule = \"main\"\n",
                    m.name
                ),
            }],
            exact: true,
        });
        out.push((None, d));
    }
    out
}

/// The file of the module at `module` below the source root: `src/a/b.hd`,
/// or `src/a/b/mod.hd`, whichever exists.
fn module_file(root: &Path, module: &str) -> Option<String> {
    let below = module.replace('.', "/");
    let src = source_dir(root);
    [format!("{below}.hd"), format!("{below}/mod.hd")]
        .into_iter()
        .find(|f| root.join(&src).join(f).is_file())
        .map(|f| format!("src/{f}"))
}

/// What `hd run NAME` can run: its name, the package-relative file of its
/// entry module, and that module's path below the source root.
pub struct Runnable {
    pub name: String,
    pub file: String,
    pub is_task: bool,
}

/// The package's executables (`cli.exe.*`): one per `[[executable]]`
/// table whose module exists; with no table, the default one,
/// `src/main.hd` (or `main.hd` at the package directory), named after the
/// package (`cli.exe.default-main`, `cli.exe.default-name`).
pub fn executables(root: &Path, package: &str) -> Vec<Runnable> {
    let tables = manifest_of(root)
        .ok()
        .flatten()
        .map_or_default(|m| m.executables);
    if !tables.is_empty() {
        return tables
            .into_iter()
            .filter_map(|e| {
                Some(Runnable {
                    file: module_file(root, e.module.as_deref()?)?,
                    name: e.name?,
                    is_task: false,
                })
            })
            .collect();
    }
    let src = source_dir(root);
    [
        ("src/main.hd", root.join(&src).join("main.hd")),
        ("main.hd", root.join("main.hd")),
    ]
    .into_iter()
    .find(|(_, disk)| disk.is_file())
    .map(|(f, _)| Runnable {
        name: package.to_owned(),
        file: f.to_owned(),
        is_task: false,
    })
    .into_iter()
    .collect()
}

/// The package's tasks: each file `tasks/NAME.hd` (`cli.task.file`).
pub fn tasks(root: &Path) -> Vec<Runnable> {
    // cost: one listing of `tasks/`, a few files, per command that lists the runnables.
    let Ok(entries) = std::fs::read_dir(root.join("tasks")) else {
        return Vec::new();
    };
    let mut out: Vec<Runnable> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "hd"))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            Some(Runnable {
                file: format!("tasks/{stem}.hd"),
                name: stem,
                is_task: true,
            })
        })
        .collect();
    out.sort_stable_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(test)]
mod workspace_selection_tests {
    use super::*;
    use std::fs;

    fn member(root: &Path, name: &str, requirements: &str) {
        let dir = root.join(name);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("hd.toml"),
            format!("[package]\nname = \"{name}\"\n{requirements}"),
        )
        .unwrap();
    }

    #[test]
    fn selects_once_per_command_at_each_workspace_width() {
        for width in [1, 8, 64] {
            let root = hd_testkit::Scratch::new(
                &std::env::temp_dir().to_string_lossy(),
                "selection-width",
            );
            let names: Vec<_> = (0..width).map(|i| format!("member{i}")).collect();
            fs::write(
                root.join("hd.toml"),
                format!("[workspace]\nmembers = {names:?}\n"),
            )
            .unwrap();
            for name in &names {
                member(&root, name, "");
            }
            // cost: two independent commands, each loading every member once.
            for _ in 0..2 {
                let mut selection = WorkspaceSelection::default();
                for name in &names {
                    let p = selection.load(&root.join(name)).unwrap();
                    assert_eq!(&p.package, name);
                    assert!(p.problems.is_empty(), "{:?}", p.problems);
                }
                assert_eq!(selection.selections.get(), 1, "width {width}");
            }
        }
    }

    #[test]
    fn nested_members_use_their_own_workspace_and_sum() {
        let root =
            hd_testkit::Scratch::new(&std::env::temp_dir().to_string_lossy(), "selection-nested");
        let inner = root.join("inner");
        fs::create_dir_all(&inner).unwrap();
        fs::write(
            root.join("hd.toml"),
            "[workspace]\nmembers = ['inner/child', 'app', 'inner/other', 'last']\n",
        )
        .unwrap();
        fs::write(
            inner.join("hd.toml"),
            "[workspace]\nmembers = ['child', 'other']\n",
        )
        .unwrap();
        member(&root, "app", "");
        member(&root, "last", "");
        member(&inner, "child", "");
        member(&inner, "other", "");
        let mut selection = WorkspaceSelection::default();
        for name in ["inner/child", "app", "inner/other", "last"] {
            let p = selection.load(&root.join(name)).unwrap();
            assert!(p.problems.is_empty(), "{:?}", p.problems);
        }
        assert_eq!(selection.selections.get(), 2);

        fs::write(inner.join("hd.sum"), "not-a-sum\n").unwrap();
        let mut selection = WorkspaceSelection::default();
        for name in ["app", "inner/child", "inner/other", "last"] {
            let dir = root.join(name);
            let p = selection.load(&dir).unwrap();
            let fresh = load_package(&dir, "main").unwrap();
            assert_eq!(p.problems.is_empty(), !name.starts_with("inner/"));
            assert_eq!(format!("{:?}", p.problems), format!("{:?}", fresh.problems));
        }
        assert_eq!(selection.selections.get(), 3);
    }

    #[test]
    fn selected_members_keep_their_own_dev_edges_and_local_paths() {
        let root =
            hd_testkit::Scratch::new(&std::env::temp_dir().to_string_lossy(), "selection-edges");
        fs::write(
            root.join("hd.toml"),
            "[workspace]\nmembers = [\"app\", \"corelib\", \"helper\"]\n",
        )
        .unwrap();
        member(
            &root,
            "app",
            "[dependencies]\ncorelib = {path = \"../corelib\"}\n",
        );
        member(
            &root,
            "corelib",
            "[dev-dependencies]\nhelper = {path = \"../helper\"}\n",
        );
        member(&root, "helper", "");
        let selected = select_members(&root, &["corelib".to_owned(), "app".to_owned()]).unwrap();
        let mut selection = WorkspaceSelection::default();
        for (dir, name) in selected {
            let p = selection.load(&dir).unwrap();
            let fresh = load_package(&dir, "main").unwrap();
            assert_eq!(p.package, name);
            assert_eq!(p.requires, fresh.requires);
            assert_eq!(p.dev_requires, fresh.dev_requires);
            assert_eq!(p.deps.len(), 1);
            assert_eq!(
                p.deps[0].name,
                if name == "app" { "corelib" } else { "helper" }
            );
            assert_eq!(
                p.packages().host_packages[1].identity,
                fresh.packages().host_packages[1].identity
            );
        }
        assert_eq!(selection.selections.get(), 1);
    }
}

#[cfg(test)]
mod host_declaration_tests {
    use super::*;

    #[test]
    fn same_named_packages_keep_separate_host_declarations_without_overriding_grants() {
        let root =
            hd_testkit::Scratch::new(&std::env::temp_dir().to_string_lossy(), "hd-host-metadata");
        for name in ["app", "left", "right"] {
            std::fs::create_dir_all(root.join(name).join("src")).unwrap();
        }
        let app = root.join("app");
        std::fs::write(
            app.join("hd.toml"),
            "[package]\nname = \"app\"\n[dependencies]\nleft = { path = \"../left\" }\nright = { path = \"../right\" }\n[capabilities]\nProcess = false\n",
        ).unwrap();
        std::fs::write(
            app.join("src/main.hd"),
            include_str!("tests/programs/disk/same_named_packages_keep_separate_host_declarations_without_overriding_grants.hd"),
        )
        .unwrap();
        for name in ["left", "right"] {
            std::fs::write(root.join(name).join("hd.toml"),
                "[package]\nname = \"same-sdk\"\n[host]\nServer = \"provider.mjs\"\n[capabilities]\nProcess = true\n").unwrap();
            std::fs::write(
                root.join(name).join("src/lib.hd"),
                include_str!("tests/programs/disk/same_named_packages_keep_separate_host_declarations_without_overriding_grants_2.hd"),
            )
            .unwrap();
        }
        let program = load_package(&app, "src/main.hd").unwrap();
        assert!(program.problems.is_empty(), "{:?}", program.problems);
        assert_eq!(
            program.capabilities,
            [("Process".to_owned(), Grant::Deny)],
            "a dependency's Process=true cannot override the root deny"
        );
        let packages = program.packages();
        let hosts = packages.host_packages;
        assert_eq!(hosts.len(), 3);
        assert!(hosts[0].declarations.is_none());
        assert_eq!(hosts[0].identity, ".");
        assert_ne!(hosts[1].identity, hosts[2].identity);
        for (i, name) in [(1, "left"), (2, "right")] {
            assert_eq!(hosts[i].package, u16::try_from(i).unwrap());
            // From the root package, not the build's directory
            // (`module.host.package.local-identity`).
            assert_eq!(hosts[i].identity, format!("../{name}"));
            assert!(hosts[i].versioned_source.is_none());
            assert!(
                hosts[i].manifest.ends_with(&format!("{name}/hd.toml"))
                    || hosts[i].manifest.ends_with(&format!("{name}\\hd.toml"))
            );
            let declarations = hosts[i].declarations.as_ref().unwrap();
            assert_eq!(declarations.line, 3);
            assert_eq!(declarations.trait_paths().collect::<Vec<_>>(), ["Server"]);
            let provider = &declarations.providers.as_ref().unwrap()[0];
            assert_eq!(provider.line, 4);
            assert_eq!(provider.path.as_deref(), Some("provider.mjs"));
        }
    }
}

// Stamps exist only on Unix; elsewhere every file is read, as before.
#[cfg(all(test, unix))]
mod stamp_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hd_driver::{Goal, build_packages};

    use hd_testkit::Scratch;

    /// A disk set that counts the files read through it.
    struct Counted {
        disk: DiskSources,
        reads: AtomicUsize,
    }

    impl SourceSet for Counted {
        fn list(&self) -> Vec<SourceEntry> {
            self.disk.list()
        }
        fn read(&self, path: &str) -> Option<Arc<[u8]>> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            self.disk.read(path)
        }
        fn identity(&self) -> Option<Hash128> {
            self.disk.identity()
        }
    }

    /// The files `hd check` of the package at `root`, listed now, reads,
    /// with its entry capability rows as the CLI asks for them, and the
    /// files `hd test`'s planning reads (`source_flags`, `test_programs`).
    fn reads(root: &Path, store: &hd_cache::MemoryStore) -> (usize, usize) {
        let program = load_package(root, "main").expect("package");
        let packages = program.packages();
        let package = program.package.clone();
        let sources = Counted {
            disk: program.sources.clone(),
            reads: AtomicUsize::new(0),
        };
        let host = hd_testkit::serial_host(&sources, store);
        let out = build_packages(&host, &package, &packages, &Goal::Analyze);
        assert!(out.diags.is_empty(), "{}", out.render());
        assert!(!out.entry_capabilities.is_empty(), "main's `Console` row");
        let check = sources.reads.swap(0, Ordering::Relaxed);
        let _ = hd_driver::source_flags(&package, &sources, store);
        let _ = hd_driver::test_programs(&package, &sources, None, &|_| false, store);
        (check, sources.reads.load(Ordering::Relaxed))
    }

    /// Stamps from the disk listing: once settled, a warm check and a
    /// test run's planning read no file of 1 + `n` modules, at ten times
    /// the modules; one edit is one read.
    #[test]
    fn a_settled_package_is_read_only_where_it_changed() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "disk-stamps",
        );
        let store = hd_cache::MemoryStore::default();
        for n in [10, 100] {
            let root = dir.join(format!("p{n}"));
            std::fs::create_dir_all(root.join("src")).expect("src");
            std::fs::create_dir_all(root.join("tests")).expect("tests");
            std::fs::write(
                root.join("hd.toml"),
                "[package]\nname = \"shop\"\n\n[capabilities]\nConsole = true\n",
            )
            .expect("toml");
            std::fs::write(
                root.join("src/main.hd"),
                include_str!(
                    "tests/programs/disk/a_settled_package_is_read_only_where_it_changed.hd"
                ),
            )
            .expect("main");
            for i in 0..n {
                std::fs::create_dir_all(root.join(format!("src/f{i}"))).expect("folder");
                std::fs::write(
                    root.join(format!("src/f{i}/mod.hd")),
                    format!("## Doc.\npub fn value() -> i32: {i}\n"),
                )
                .expect("module");
            }
            std::fs::write(
                root.join("tests/t.hd"),
                include_str!(
                    "tests/programs/disk/a_settled_package_is_read_only_where_it_changed_2.hd"
                ),
            )
            .expect("test");
            std::thread::sleep(SETTLE + std::time::Duration::from_millis(200));
            let files = n + 2;
            let (check, plan) = reads(&root, &store);
            assert_eq!(check, files, "cold, {n} modules");
            assert!(plan <= files, "{plan} plan reads, {n} modules");
            assert_eq!(reads(&root, &store), (0, 0), "warm, {n} modules");
            std::fs::write(
                root.join("src/f1/mod.hd"),
                include_str!(
                    "tests/programs/disk/a_settled_package_is_read_only_where_it_changed_3.hd"
                ),
            )
            .expect("edit");
            // A recent edit is not settled: read on every run until it is.
            assert_eq!(reads(&root, &store).0, 1, "one edit, {n} modules");
            std::thread::sleep(SETTLE + std::time::Duration::from_millis(200));
            assert_eq!(reads(&root, &store).0, 1, "settled edit, {n} modules");
            assert_eq!(reads(&root, &store), (0, 0), "warm again, {n} modules");
        }
    }
}
