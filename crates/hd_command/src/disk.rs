//! The disk `SourceSet`, and a command's packages as the driver takes them.
//! The package stage finds and lists them (`selfhost/src/deps/program.hd`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hd_base::{Hash128, HashMap, SliceSort as _};
use hd_deps::Runnable;
use hd_driver::{BuildProfile, CacheVerification, Dependency, Packages};
use hd_project::{Grant, SourceEntry, SourceSet, content_stamp, module_below};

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

    /// The files `of` a package.
    ///
    /// cost: one `stat` per file.
    fn of(of: &hd_deps::Files, now: std::time::SystemTime) -> DiskSources {
        let src = &of.source_directory;
        let mut identity = hd_base::StableHasher::new("disk-sources");
        identity.str(&of.directory.to_string_lossy());
        identity.str(src);
        let mut sources = DiskSources {
            root: of.directory.clone(),
            src: (src != "src").then(|| src.clone()),
            identity: Some(identity.finish()),
            ..DiskSources::default()
        };
        sources.files = (of.files.iter())
            .map(|path| entry_of(&sources.disk_path(path), path.clone(), now))
            .collect();
        sources
    }

    /// Where a listed path is on disk.
    pub fn disk_path(&self, path: &str) -> PathBuf {
        self.root.join(self.display(path))
    }

    /// The documentation of each of `files`, a path and its text.
    pub(crate) fn documentation(
        &self,
        wants: hd_stages::examples::Wants,
        files: &[(String, Arc<str>)],
    ) -> Vec<crate::doc_include::Read> {
        let mut docs = (self.docs.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        docs.documentation(&self.root, wants, files)
    }

    /// A file that a documentation text of this package includes, by its
    /// path below the package's root, after [`Self::documentation`] read it.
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

/// The row of the file at `path`, listed as `listed`, when the listing began
/// at `now`.
fn entry_of(path: &Path, listed: String, now: std::time::SystemTime) -> SourceEntry {
    let meta = std::fs::metadata(path).ok();
    SourceEntry {
        path: listed,
        size: meta.as_ref().map_or(0, std::fs::Metadata::len),
        stamp: meta.and_then(|m| stamp(&m, now)),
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

/// A package's requirements: each dependency key, as `hd.toml` spells it,
/// and its package index,
/// 0 for the root and `i + 1` for `Program::deps[i]`.
pub type Requires = Vec<(String, u16)>;

#[derive(Clone)]
pub struct Program {
    pub std: &'static hd_driver::StandardLibrary,
    pub host_packages: Vec<hd_driver::HostPackage>,
    /// The `hd.sum` lines of the release assets of the versions it reaches.
    pub pins: BTreeMap<String, String>,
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
    /// Whether its manifest is no TOML, so nothing else of it is known.
    pub unread: bool,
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
    /// What `hd run NAME` can run (`cli.exe.*`, `cli.task.*`).
    pub executables: Vec<Runnable>,
    pub tasks: Vec<Runnable>,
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
            pins: BTreeMap::new(),
            c_tables: false,
            sources: DiskSources::default(),
            package: String::new(),
            entry: String::new(),
            requires: Vec::new(),
            dev_requires: Vec::new(),
            deps: Vec::new(),
            problems: Vec::new(),
            as_written: None,
            unread: false,
            single_file: false,
            capabilities: Vec::new(),
            dev_capabilities: Vec::new(),
            package_dir: None,
            executables: Vec::new(),
            tasks: Vec::new(),
            lint: None,
            manifest_target: None,
        }
    }
}

/// A package that a path requirement reaches.
#[derive(Clone)]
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
    /// The program whose entry module is the package's file `file`.
    #[must_use]
    pub fn with_entry(self, file: &str) -> Program {
        Program {
            entry: module_below(file),
            ..self
        }
    }

    /// The modules of its executables below `src`.
    pub(crate) fn entries(&self) -> Vec<String> {
        (self.executables.iter())
            .filter(|e| e.file.starts_with("src/"))
            .map(|e| module_below(&e.file))
            .collect()
    }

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

    /// The name of a package of the program, with the root at index zero.
    fn package_name(&self, package: u16) -> Option<&str> {
        if package == 0 {
            return Some(&self.package);
        }
        Some(&self.deps.get(usize::from(package) - 1)?.name)
    }

    /// The C library `library` that the `[host]` entry of `trait_path` in a
    /// package of the program names.
    pub(crate) fn library<'a>(
        &'a self,
        package: u16,
        library: &'a str,
        trait_path: &'a str,
    ) -> Option<hd_deps::Wanted<'a>> {
        let host = self.host_packages.iter().find(|p| p.package == package)?;
        Some(hd_deps::Wanted {
            directory: self.package_directory(package)?,
            source: host.versioned_source.as_deref(),
            package: self.package_name(package)?,
            library,
            trait_path,
        })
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
            entries: self.entries(),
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
            lints: false,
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

/// Loads the packages in `directories`, each with every package it reaches
/// (`selfhost/src/deps/program.hd`): one job, whatever their number. An
/// entry is why its package has no program; a manifest's own problems are
/// the program's.
pub fn load_packages(directories: &[&Path]) -> Result<Vec<Result<Program, String>>, String> {
    load_edited(directories, None)
}

/// The same, with `edited` read in place of the `hd.toml` it names.
fn load_edited(
    directories: &[&Path],
    edited: Option<hd_deps::Edits<'_>>,
) -> Result<Vec<Result<Program, String>>, String> {
    let _span = hd_base::trace::span("phase", || "load package".to_owned());
    // Taken before any file is listed, so a write after it is never trusted
    // as settled (`stamp`).
    let now = std::time::SystemTime::now();
    install();
    let mut remote = hd_deps::Remote::new(crate::cache_root());
    let loaded = remote.load(directories, edited, hd_deps::Mode::Verify)?;
    with_libraries(&mut remote, directories, loaded, now)
}

/// The package that the target `word` of `hd install` names
/// (`cli.install.*`), and its program.
pub(crate) fn load_installed(word: &str) -> Result<(hd_deps::Installed, Program), String> {
    install();
    let now = std::time::SystemTime::now();
    let mut remote = hd_deps::Remote::new(crate::cache_root());
    let mut found = remote.install_source(word)?;
    let loaded = std::mem::take(&mut found.loaded);
    let mut programs = with_libraries(&mut remote, &[&found.directory], loaded, now)?;
    let program = programs.pop().ok_or("one package has one program")??;
    Ok((found, program))
}

/// The programs of `loaded`, once the C libraries they need are fetched.
#[cfg_attr(not(feature = "wasmtime"), allow(unused_variables))]
fn with_libraries(
    remote: &mut hd_deps::Remote,
    directories: &[&Path],
    loaded: hd_deps::Loaded,
    now: std::time::SystemTime,
) -> Result<Vec<Result<Program, String>>, String> {
    #[cfg(feature = "wasmtime")]
    {
        let mut loaded = loaded;
        let problems = crate::native_fetch::fetch_missing(remote, directories, &mut loaded)?;
        let mut programs = programs(loaded, now)?;
        for (program, problems) in programs.iter_mut().zip(problems) {
            if let Ok(program) = program {
                program.problems.splice(0..0, problems);
            }
        }
        Ok(programs)
    }
    #[cfg(not(feature = "wasmtime"))]
    programs(loaded, now)
}

/// The package that `hd run` runs in the directory `cwd`: in workspace mode,
/// or with the `-p` flags `names`, the member with an executable or task
/// `name` (`cli.workspace.run-*`, `cli.workspace.select.*`), else the
/// package around it.
pub(crate) fn package_to_run(
    cwd: &Path,
    name: Option<&str>,
    names: &[String],
) -> Result<Option<PathBuf>, String> {
    let found = targets_in(cwd, names)?;
    if found.members.is_none() {
        return Ok(found.package);
    }
    hd_deps::member_to_run(cwd, names, name)
}

/// The members of a workspace that a command works on.
pub(crate) fn load_members(
    members: &[hd_deps::Member],
) -> Result<Vec<Result<Program, String>>, String> {
    load_packages(&members.iter().map(|m| &*m.directory).collect::<Vec<_>>())
}

/// The package in `root` ([`load_packages`]).
pub fn load_package(root: &Path) -> Result<Program, String> {
    let [program] = <[_; 1]>::try_from(load_packages(&[root])?)
        .map_err(|_| "one package has one program".to_owned())?;
    program
}

/// The package in `root`, when its files hold `texts`, each by its listed
/// path (`cli.check.fix.safe`). `hd.toml` is one, for its grants.
pub(crate) fn load_package_with(root: &Path, texts: &[(&str, &str)]) -> Result<Program, String> {
    let manifest = texts.iter().find(|(path, _)| *path == "hd.toml");
    let directory = root.to_string_lossy();
    let edited = manifest.map(|(_, text)| hd_deps::Edits {
        directory: &directory,
        text,
    });
    let mut program = load_edited(&[root], edited)?
        .pop()
        .ok_or("one package has one program")??;
    for (listed, text) in texts {
        program.sources.set_text(listed, text);
    }
    Ok(program)
}

/// The programs of what the package stage loaded.
///
/// cost: one `stat` per listed file, metadata only. The stats are how an
/// edit is seen at all without a file-system watcher (git's status does the
/// same); their stamps spare the reads and hashes of every unchanged file
/// (`crates/hd_cache/DESIGN.md` §5.5).
pub(crate) fn programs(
    loaded: hd_deps::Loaded,
    now: std::time::SystemTime,
) -> Result<Vec<Result<Program, String>>, String> {
    let std = crate::stdlib::library()?;
    let mut files: Vec<(String, DiskSources)> = (loaded.files.iter())
        .map(|f| (f.name.clone(), DiskSources::of(f, now)))
        .collect();
    for d in loaded
        .programs
        .iter()
        .flatten()
        .flat_map(|p| &p.dependencies)
    {
        // A dependency is used through its library alone, so its listing
        // leaves out its tests and tasks (`cli.task.no-path`).
        files[d.files].1.partial = true;
    }
    let program = |p: hd_deps::Program| {
        let (package, sources) = files[p.files].clone();
        let deps = (p.dependencies.into_iter()).map(|d| {
            let (name, sources) = files[d.files].clone();
            DiskPackage {
                name,
                identity: d.identity,
                sources,
                requires: d.requires,
                fetched: d.fetched,
            }
        });
        let host_packages = (0..).zip(p.host_packages);
        let host_packages = host_packages.map(|(package, p)| hd_driver::HostPackage {
            package,
            identity: p.identity,
            versioned_source: p.versioned_source,
            declarations: p.declarations,
            manifest: p.manifest,
        });
        Program {
            package,
            package_dir: Some(sources.root.clone()),
            sources,
            host_packages: host_packages.collect(),
            pins: p.pins,
            entry: "main".to_owned(),
            requires: p.requires,
            dev_requires: p.dev_requires,
            deps: deps.collect(),
            unread: p.unread,
            problems: p.problems.into_iter().map(diag).collect(),
            capabilities: p.capabilities,
            dev_capabilities: p.dev_capabilities,
            executables: p.executables,
            tasks: p.tasks,
            lint: p.lint,
            manifest_target: (p.target).and_then(|t| hd_driver::WasmTarget::parse(&t)),
            ..Program::base(std)
        }
    };
    let programs = loaded.programs.into_iter();
    Ok(programs.map(|p| p.map(program)).collect())
}

/// A diagnostic of the package stage, as a command reports it.
pub(crate) fn diag(report: hd_deps::Report) -> Diag {
    let mut out = Diag::error(report.code, &report.message);
    (out.file, out.line, out.column) = (report.place.file, report.place.line, report.place.column);
    out.fixes = report
        .fixes
        .into_iter()
        .map(|f| Fix {
            message: f.message,
            exact: f.exact,
            edits: (f.edits.into_iter())
                .map(|e| Edit {
                    file: e.file,
                    start: e.start,
                    end: e.end,
                    text: e.text,
                })
                .collect(),
        })
        .collect();
    out
}

/// Whose `target` is ([`hd_deps::file_in`]).
pub(crate) fn file_in(target: &Path) -> Result<hd_deps::FileIn, String> {
    install();
    let path = std::path::absolute(target).map_err(|e| format!("{}: {e}", target.display()))?;
    hd_deps::file_in(&path, target.parent().unwrap_or(Path::new("")))
}

/// FILE as a single-file program, whether or not a package holds it
/// (`cli.file.run`): only FILE is a source, and it may use only std
/// (`module.single-file.definition`).
pub fn load_file(target: &Path) -> Result<Program, String> {
    if target.extension().is_none_or(|x| x != "hd") {
        return Err(format!("{}: not an .hd file", target.display()));
    }
    load_alone(target, file_in(target)?)
}

/// The same, of a file that [`file_in`] looked up.
pub(crate) fn load_alone(target: &Path, found: hd_deps::FileIn) -> Result<Program, String> {
    let single = found.single?;
    let root = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .ok_or("not a file")?
        .to_string_lossy()
        .into_owned();
    // Taken before the file's metadata: a write after it is never trusted
    // as settled (`stamp`).
    let now = std::time::SystemTime::now();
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
            files: vec![entry_of(target, name.clone(), now)],
            identity,
            ..DiskSources::default()
        },
        package: single.name,
        entry: module_below(&name),
        problems: single.problems.into_iter().map(diag).collect(),
        single_file: true,
        as_written: Some(target.to_string_lossy().into_owned()),
        capabilities: single.capabilities,
        package_dir: found.package,
        ..Program::base(crate::stdlib::library()?)
    })
}

/// A single-file program read from standard input (`cli.stdin.program`):
/// the text as a synthetic `main.hd`, alone as a file with no `hd.toml`
/// above it is: no package sources, requirements, or capabilities.
pub fn load_stdin(text: &str) -> Result<Program, String> {
    let root = std::env::current_dir().unwrap_or(PathBuf::from("."));
    install();
    let found = hd_deps::file_in(&root.join("main.hd"), Path::new(""))?.single?;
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
        package: found.name,
        entry: module_below("main.hd"),
        problems: found.problems.into_iter().map(diag).collect(),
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
    if let Some(root) = targets_in(cwd, &[])?.package {
        return Ok(load_package(&root)?.with_entry("src/lib.hd"));
    }
    Ok(Program {
        sources: DiskSources {
            root: cwd.to_path_buf(),
            ..DiskSources::default()
        },
        package: SESSION_PACKAGE.to_owned(),
        ..Program::base(crate::stdlib::library()?)
    })
}

/// The package name of a REPL session outside any package. Its inputs are
/// files of no folder, so the name never meets a directory's.
const SESSION_PACKAGE: &str = "repl";

impl Program {
    pub fn execution_capabilities(&self) -> Vec<(String, Grant)> {
        if self.entry == "$tasks" || self.entry.starts_with("$tasks.") {
            self.test_capabilities()
        } else {
            self.capabilities.clone()
        }
    }

    /// Tests share production and development grants, with deny winning.
    pub fn test_capabilities(&self) -> Vec<(String, Grant)> {
        crate::caps::development_grants(&self.capabilities, &self.dev_capabilities)
    }
}

/// `dispatch_command` says how to run the stage, and a unit test gets here
/// without it.
fn install() {
    #[cfg(test)]
    crate::selfhost::install_packages();
}

/// What the `hd.toml` `text` says ([`hd_deps::parse_manifest`]).
pub(crate) fn parse_manifest(text: &str) -> Result<hd_deps::Read, hd_deps::ManifestError> {
    install();
    hd_deps::parse_manifest(text)
}

/// What a command that starts in the working directory works on, with the
/// `-p` flags `names`.
pub(crate) fn targets(names: &[String]) -> Result<hd_deps::Targets, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    targets_in(&cwd, names)
}

/// The same, of a command that starts in `start`.
pub(crate) fn targets_in(start: &Path, names: &[String]) -> Result<hd_deps::Targets, String> {
    install();
    hd_deps::targets(start, names)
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
        let program = load_package(&app).unwrap();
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
        let program = load_package(root).expect("package");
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
