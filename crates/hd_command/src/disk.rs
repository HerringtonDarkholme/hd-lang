//! The disk `SourceSet`, and a command's packages as the driver takes them.
//! The program `hd` finds and lists them (`selfhost/src/deps/program.hd`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap, SliceSort as _, StableHasher};
use hd_deps::Runnable;
use hd_driver::{BuildProfile, CacheVerification, Dependency, Packages, ResultKey};
use hd_project::{Grant, SourceEntry, SourceSet, content_stamp, module_below};

use crate::report::{Diag, Edit, Fix};

/// This toolchain's version, which a manifest's `[package] hd` minimum is
/// compared with (`module.toolchain.graph-minimum`).
pub(crate) const TOOLCHAIN: &str = env!("CARGO_PKG_VERSION");

/// The `.hd` files under a root, read on demand. Discovery knows the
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
    /// By path, what the program `hd` found in each file that a disk holds.
    held: Arc<HashMap<String, Hash128>>,
    /// The bytes read so far, by path.
    read: Arc<std::sync::Mutex<HashMap<String, Arc<[u8]>>>>,
    /// The first file that held something else when it was read here.
    changed: Arc<OnceLock<String>>,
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
            held: Arc::clone(&self.held),
            read: Arc::clone(&self.read),
            changed: Arc::clone(&self.changed),
            docs: Arc::clone(&self.docs),
        }
    }

    /// Adds a file no disk holds, listed at `path` (a doc test's program,
    /// `crates/hd_tir/DESIGN.md` §4.13.9).
    pub fn add_synthetic(&mut self, path: &str, text: impl AsRef<[u8]>) {
        let text = text.as_ref();
        self.files.push(SourceEntry {
            path: path.to_owned(),
            stamp: content_stamp(text),
        });
        self.files.sort_stable_by(|a, b| a.path.cmp(&b.path));
        self.synthetic.push((path.to_owned(), Arc::from(text)));
    }

    /// Reads the listed file at `path` as `text` instead of from disk, as
    /// `hd check --fix` checks an edit before it writes it
    /// (`cli.check.fix.safe`).
    pub fn set_text(&mut self, path: &str, text: &str) {
        if let Ok(mut docs) = self.docs.lock() {
            docs.forget(path);
        }
        if let Some(e) = self.files.iter_mut().find(|e| e.path == path) {
            e.stamp = content_stamp(text.as_bytes());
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

    /// The files `of` a package, which hold what has the hashes `held`.
    fn of(of: &hd_deps::Files, held: Option<&[Hash128]>) -> DiskSources {
        let src = &of.source_directory;
        let mut identity = StableHasher::new("disk-sources");
        identity.str(&of.directory.to_string_lossy());
        identity.str(src);
        let mut sources = DiskSources {
            root: of.directory.clone(),
            src: (src != "src").then(|| src.clone()),
            identity: Some(identity.finish()),
            ..DiskSources::default()
        };
        sources.files = (0..)
            .zip(&of.files)
            .map(|(i, path)| SourceEntry {
                path: path.clone(),
                stamp: match held {
                    Some(held) => held.get(i).copied().unwrap_or_default(),
                    None => content_stamp(&sources.read(path).unwrap_or_default()),
                },
            })
            .collect();
        let held = sources.files.iter().map(|e| (e.path.clone(), e.stamp));
        sources.held = Arc::new(held.collect());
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

    /// The package's directory.
    pub(crate) fn directory(&self) -> &Path {
        &self.root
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
        if (self.held.get(path)).is_some_and(|held| *held != content_stamp(&bytes)) {
            let _ = self.changed.set(self.display(path));
        }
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
    fn has_read_errors(&self) -> bool {
        self.changed.get().is_some()
    }
    fn read_error(&self) -> Option<String> {
        let file = self.changed.get()?;
        Some(format!(
            "`{file}` changed while the command ran; run it again"
        ))
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        Some(Arc::new(self.clone()))
    }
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

/// The file of each C library that a package's `[host]` entries name, by the
/// package's place, 0 for the root, and the library's name, or why there is
/// none (`selfhost/src/deps/assets.hd`).
pub type Libraries = HashMap<(u16, String), Result<PathBuf, hd_deps::Refusal>>;

#[derive(Clone)]
pub struct Program {
    pub std: &'static hd_driver::StandardLibrary,
    /// The hash of all it is made of but the root's files; none of what no
    /// command keeps anything of, as a REPL's session.
    pub inputs: Option<Hash128>,
    pub host_packages: Vec<hd_driver::HostPackage>,
    /// Its packages' C libraries.
    pub libraries: Libraries,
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
            inputs: None,
            host_packages: Vec::new(),
            libraries: Libraries::default(),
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

    /// The key of what a job makes of this program with the root's files
    /// `sources`, `job` holding what else it depends on. None when the job must run: for `HD_VERIFY`, which asks
    /// for its checks, and for `HD_WAT`, which asks for its text.
    ///
    /// cost: one step for each of the root's files.
    pub(crate) fn key(&self, sources: &DiskSources, mut job: StableHasher) -> Option<ResultKey> {
        if std::env::var_os("HD_VERIFY").is_some() || crate::wat::requested() {
            return None;
        }
        job.hash(self.inputs?);
        job.str(&self.entry);
        // The reports name a single file as the command line does
        // (`cli.diagnostic.file`).
        job.str(self.as_written.as_deref().unwrap_or(""));
        job.u8(u8::from(self.c_tables));
        job.len(sources.files.len());
        for file in &sources.files {
            job.str(&file.path);
            job.hash(file.stamp);
        }
        Some(ResultKey::new(self.std, self.target(), job.finish()))
    }

    /// Whether a file of it held something else than when it was loaded.
    pub(crate) fn changed(&self) -> bool {
        let sources = std::iter::once(&self.sources).chain(self.deps.iter().map(|d| &d.sources));
        sources.into_iter().any(SourceSet::has_read_errors)
    }

    /// `cli.target.select`: `--target`, else `[build] target`, else Wasm32.
    fn target(&self) -> hd_driver::WasmTarget {
        crate::target_flag()
            .or(self.manifest_target)
            .unwrap_or(hd_driver::WasmTarget::Wasm32)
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
    pub(crate) fn package_name(&self, package: u16) -> Option<&str> {
        if package == 0 {
            return Some(&self.package);
        }
        Some(&self.deps.get(usize::from(package) - 1)?.name)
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
            wasm_target: self.target(),
            features: None,
            level: hd_driver::OptLevel::Dev,
            pipeline: None,
            doc_scopes: false,
            lints: false,
            check_roots: None,
            query: None,
            check_output: hd_driver::CheckOutput::default(),
            session: None,
            reuse: None,
            inputs_from: None,
            failed_inputs: &[],
            body_fuel: None,
        }
    }
}

/// What the files of a [`hd_deps::Loaded`] hold, by the hash of each, and what
/// its programs are made of (`selfhost/src/command/contents.hd`).
pub(crate) struct Contents {
    /// For each of `files`, the hash of each of its files.
    files: Vec<Vec<Hash128>>,
    /// For each of `programs`, [`Program::inputs`].
    inputs: Vec<Hash128>,
}

impl Contents {
    pub(crate) fn read(r: &mut Reader<'_>) -> Contents {
        let hashes = |r: &mut Reader<'_>| (0..r.count()).map(|_| r.hash()).collect();
        Contents {
            files: (0..r.count()).map(|_| hashes(r)).collect(),
            inputs: hashes(r),
        }
    }
}

/// The programs of what the program `hd` loaded. Without what the files hold
/// each is read now, and nothing is kept of the programs.
pub(crate) fn programs(
    loaded: hd_deps::Loaded,
    contents: Option<&Contents>,
) -> Result<Vec<Result<Program, String>>, String> {
    let _span = hd_base::trace::span("phase", || "load package".to_owned());
    let std = crate::stdlib::library()?;
    let mut files: Vec<(String, DiskSources)> = (0..)
        .zip(&loaded.files)
        .map(|(i, f)| {
            let held = contents.and_then(|c| c.files.get(i));
            (f.name.clone(), DiskSources::of(f, held.map(Vec::as_slice)))
        })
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
        let mut libraries = Libraries::default();
        for (package, p) in (0..).zip(&p.host_packages) {
            let found = p.libraries.iter().cloned();
            libraries.extend(found.map(|(name, library)| ((package, name), library)));
        }
        let host_packages = (0..).zip(p.host_packages);
        let host_packages = host_packages.map(|(package, p)| hd_driver::HostPackage {
            package,
            identity: p.identity,
            versioned_source: p.versioned_source,
            declarations: p.declarations,
            manifest: p.manifest,
        });
        Program {
            libraries,
            package,
            package_dir: Some(sources.root.clone()),
            sources,
            host_packages: host_packages.collect(),
            entry: "main".to_owned(),
            requires: p.requires,
            dev_requires: p.dev_requires,
            deps: deps.collect(),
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
    let programs = (0..).zip(loaded.programs);
    let programs = programs.map(|(i, p)| {
        let inputs = contents.and_then(|c| c.inputs.get(i).copied());
        Ok(Program {
            inputs,
            ..program(p?)
        })
    });
    Ok(programs.collect())
}

/// A diagnostic of a package, as a command reports it.
fn diag(report: hd_deps::Report) -> Diag {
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

/// FILE as a single-file program that holds `bytes`, whether or not a package
/// has it (`cli.file.run`): only FILE is a source, and it may use only std
/// (`module.single-file.definition`). `inputs` is the hash of `found`.
pub(crate) fn load_alone(
    target: &Path,
    bytes: &[u8],
    found: hd_deps::FileIn,
    inputs: Hash128,
) -> Result<Program, String> {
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
    // The set's name across runs is the file's real path, in a domain of
    // its own: a package whose directory holds the file is another set.
    let identity = hd_run::canonicalize(target).ok().map(|real| {
        let mut h = StableHasher::new("disk-file");
        h.str(&real.to_string_lossy());
        h.finish()
    });
    let mut sources = DiskSources {
        root: root.to_path_buf(),
        identity,
        ..DiskSources::default()
    };
    sources.add_synthetic(&name, bytes);
    Ok(Program {
        sources,
        inputs: Some(inputs),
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
/// `bytes` as a synthetic `main.hd`, alone as a file with no `hd.toml`
/// above it is: no package sources, requirements, or capabilities.
pub(crate) fn load_text(
    bytes: &[u8],
    found: hd_deps::FileIn,
    inputs: Hash128,
) -> Result<Program, String> {
    let root = std::env::current_dir().unwrap_or(PathBuf::from("."));
    let found = found.single?;
    // One name for every standard input: a new text replaces its last-run
    // record instead of adding one.
    let mut sources = DiskSources {
        root,
        identity: Some(StableHasher::new("disk-stdin").finish()),
        ..DiskSources::default()
    };
    sources.add_synthetic("main.hd", bytes);
    Ok(Program {
        sources,
        inputs: Some(inputs),
        package: found.name,
        entry: module_below("main.hd"),
        problems: found.problems.into_iter().map(diag).collect(),
        single_file: true,
        ..Program::base(crate::stdlib::library()?)
    })
}

/// The scope of a REPL session outside any package, and at a workspace's root:
/// no sources, so the session uses only `std` (`cli.repl.outside`,
/// `cli.workspace.repl`). The session's inputs are added as synthetic
/// `repl#N` files.
pub(crate) fn no_package(cwd: &Path) -> Result<Program, String> {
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

/// The loads of a unit test, which has no program `hd` to load for it: the
/// package stage's.
#[cfg(test)]
mod loads {
    use super::{Hash128, Path, Program, StableHasher, load_alone, programs};

    /// The package in `root`.
    pub(crate) fn load_package(root: &Path) -> Result<Program, String> {
        hd_testkit::install_packages();
        let mut program = programs(hd_deps::load(&[root])?, None)?.remove(0)?;
        let mut inputs = StableHasher::new("test-inputs");
        inputs.str(&std::fs::read_to_string(root.join("hd.toml")).map_err(|e| e.to_string())?);
        for file in program.deps.iter().flat_map(|d| &d.sources.files) {
            inputs.hash(file.stamp);
        }
        program.inputs = Some(inputs.finish());
        Ok(program)
    }

    /// The file `target` alone.
    pub(crate) fn load_file(target: &Path) -> Result<Program, String> {
        hd_testkit::install_packages();
        let path = std::path::absolute(target).map_err(|e| e.to_string())?;
        let found = hd_deps::file_in(&path, target.parent().unwrap_or(Path::new("")))?;
        let bytes = std::fs::read(target).map_err(|e| e.to_string())?;
        load_alone(target, &bytes, found, Hash128(1))
    }

    /// The scope of a REPL session that starts in `cwd`.
    #[cfg(feature = "wasmtime")]
    pub(crate) fn load_session(cwd: &Path) -> Result<Program, String> {
        hd_testkit::install_packages();
        match hd_deps::targets(cwd, &[])?.package {
            Some(root) => load_package(&root),
            None => super::no_package(cwd),
        }
    }
}
#[cfg(all(test, feature = "wasmtime"))]
pub(crate) use loads::load_session;
#[cfg(test)]
pub(crate) use loads::{load_file, load_package};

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

    /// The program `hd` says what each file holds: a warm check and a test
    /// run's planning read no file of 1 + `n` modules, at ten times the
    /// modules; one edit is one read.
    #[test]
    fn a_package_is_read_only_where_it_changed() {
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
            assert_eq!(reads(&root, &store).0, 1, "one edit, {n} modules");
            assert_eq!(reads(&root, &store), (0, 0), "warm again, {n} modules");
        }
    }

    /// A file that holds something else than the program `hd` found stops the
    /// run, and nothing is kept of it.
    #[test]
    fn a_file_that_changed_since_the_load_is_an_error() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "disk-changed",
        );
        std::fs::create_dir_all(dir.join("src")).expect("src");
        std::fs::write(dir.join("hd.toml"), "[package]\nname = \"shop\"\n").expect("toml");
        let file = dir.join("src/lib.hd");
        std::fs::write(&file, "pub fn f() -> i32: 1\n").expect("write");
        let mut program = load_package(&dir).expect("package");
        // The program `hd` hands over no bytes of a package's files.
        program.sources.read = Arc::default();
        std::fs::write(&file, "pub fn f() -> i32: 2\n").expect("write");
        assert!(!program.changed());
        let store = hd_cache::MemoryStore::default();
        let host = hd_testkit::serial_host(&program.sources, &store);
        let packages = program.packages();
        let out = build_packages(&host, &program.package, &packages, &Goal::Analyze);
        assert!(out.render().contains("changed while the command ran"));
        assert!(program.changed());
        let key = program.key(&program.sources, StableHasher::new("test"));
        assert!(key.is_some());
        let none = crate::doc_include::Trace::default();
        crate::kept::write(
            &program,
            key,
            crate::kept::Holds::Report,
            &store,
            Some(&none),
            b"answer",
        );
        assert!(crate::kept::read(&program, key, crate::kept::Holds::Report, &store).is_none());
    }
}
