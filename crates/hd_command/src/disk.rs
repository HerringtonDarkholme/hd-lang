//! The disk `SourceSet`, and a command's packages as the driver takes them.
//! The program `hd` finds and lists them (`selfhost/src/deps/program.hd`) and
//! sends them over the binary wire (`selfhost/src/command/compile.hd`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap, SliceSort as _, StableHasher};
use hd_driver::{CacheVerification, Dependency, Packages};
use hd_project::{
    HostDeclarations, HostProvider, SourceEntry, SourceSet, content_stamp, module_below,
};

use crate::asked::{flag, strings, text_owned};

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

    /// Adds a file no disk holds, listed at `path` (a doc test's program,
    /// `docs/compiler/tir.md` §4.13.9).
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
        match (&self.src, path.strip_prefix("src/")) {
            (Some(dir), Some(rest)) => format!("{dir}/{rest}"),
            _ => path.to_owned(),
        }
    }

    /// The files of a package under `directory`, which hold what has the
    /// hashes `held`.
    fn of(directory: &str, src: &str, paths: &[String], held: Option<&[Hash128]>) -> DiskSources {
        let mut identity = StableHasher::new("disk-sources");
        identity.str(directory);
        identity.str(src);
        let mut sources = DiskSources {
            root: PathBuf::from(directory),
            src: (src != "src").then(|| src.to_owned()),
            identity: Some(identity.finish()),
            ..DiskSources::default()
        };
        sources.files = (0..)
            .zip(paths)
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
}

impl SourceSet for DiskSources {
    fn list(&self) -> Vec<SourceEntry> {
        self.files.clone()
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        if let Some((_, text)) = self.synthetic.iter().find(|(p, _)| p == path) {
            return Some(text.clone());
        }
        drop(hd_base::trace::span("read", || format!("source {path}")));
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
    /// The bytes kept of a file that is UTF-8 are its text's from here on, so
    /// the process holds each file once.
    fn text(&self, path: &str) -> Option<Arc<str>> {
        let bytes = self.read(path)?;
        let text: Arc<str> = Arc::from(String::from_utf8_lossy(&bytes));
        if let Ok(mut read) = self.read.lock()
            && let Some(kept) = read.get_mut(path)
            && Arc::ptr_eq(kept, &bytes)
            && **kept == *text.as_bytes()
        {
            *kept = Arc::from(Arc::clone(&text));
        }
        Some(text)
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
/// and its package index, 0 for the root and `i + 1` for `Program::deps[i]`.
pub type Requires = Vec<(String, u16)>;

#[derive(Clone)]
pub struct Program {
    pub std: &'static hd_driver::StandardLibrary,
    pub host_packages: Vec<hd_driver::HostPackage>,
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
    /// Whether it is a single-file program, alone without an `hd.toml`
    /// (`trait.typeid.name.single-file`).
    pub single_file: bool,
    /// The keys of its manifest's `[capabilities]` and `[dev-capabilities]`;
    /// none for a program that no manifest is about.
    pub grants: Option<[Vec<String>; 2]>,
    /// The modules of its executables.
    pub entries: Vec<String>,
    /// The Wasm target of its builds.
    pub target: hd_driver::WasmTarget,
}

/// A package that a path requirement reaches.
#[derive(Clone)]
pub struct DiskPackage {
    pub name: String,
    /// Its identity (`module.dep.identity`).
    pub identity: String,
    pub sources: DiskSources,
    pub requires: Requires,
    /// Selected for a version requirement, rather than a local path.
    pub fetched: bool,
}

impl Program {
    /// A program of `std` with every other field empty: callers set what
    /// differs and take the rest with `..Program::base(std)`.
    fn base(std: &'static hd_driver::StandardLibrary) -> Program {
        Program {
            std,
            host_packages: Vec::new(),
            c_tables: false,
            sources: DiskSources::default(),
            package: String::new(),
            entry: String::new(),
            requires: Vec::new(),
            dev_requires: Vec::new(),
            deps: Vec::new(),
            single_file: false,
            grants: None,
            entries: Vec::new(),
            target: hd_driver::WasmTarget::Wasm32,
        }
    }

    /// The program whose entry module is the package's file `file`.
    #[must_use]
    pub fn with_entry(self, file: &str) -> Program {
        Program {
            entry: module_below(file),
            ..self
        }
    }

    /// Whether a file of it held something else than when it was loaded.
    pub(crate) fn changed(&self) -> bool {
        let sources = std::iter::once(&self.sources).chain(self.deps.iter().map(|d| &d.sources));
        sources.into_iter().any(SourceSet::has_read_errors)
    }

    /// Narrows the sources to one program's (`hd_project::in_program`).
    pub fn only_program(&mut self, entry_file: &str) {
        self.sources
            .retain(|path| hd_project::in_program(entry_file, path));
    }

    /// The packages around the root, as the driver takes them.
    pub fn packages(&self) -> Packages<'_> {
        Packages {
            host_packages: self.host_packages.clone(),
            host_declaration_sources: std::iter::once(&self.sources as &dyn SourceSet)
                .chain(self.deps.iter().map(|d| &d.sources as &dyn SourceSet))
                .collect(),
            grants: self.grants.clone(),
            // Only `hd build` of a package with a C provider asks for them.
            c_tables: self.c_tables,
            // `HD_WAT` names every function of the module's text.
            instruction_origins: crate::asked::build::writes_text(),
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
            single_file: self.single_file,
            wasm_target: self.target,
            ..Packages::default()
        }
    }
}

fn read_requires(r: &mut Reader<'_>) -> Requires {
    (0..r.count())
        .map(|_| {
            (
                r.str().to_owned(),
                u16::try_from(r.u32()).unwrap_or(u16::MAX),
            )
        })
        .collect()
}

/// The programs of what the program `hd` loaded over the binary wire
/// (`selfhost/src/command/compile.hd:put_loaded`), with optional inline file
/// content hashes (`selfhost/src/command/contents.hd`). Without hashes each
/// file is read now.
pub(crate) fn read_programs(r: &mut Reader<'_>) -> Result<Vec<Result<Program, String>>, String> {
    let _span = hd_base::trace::span("phase", || "load package".to_owned());
    let raw_files: Vec<_> = (0..r.count())
        .map(|_| {
            (
                r.str().to_owned(),
                r.str().to_owned(),
                r.str().to_owned(),
                strings(r),
            )
        })
        .collect();
    let hashes: Option<Vec<Vec<Hash128>>> = flag(r).then(|| {
        (0..r.count())
            .map(|_| (0..r.count()).map(|_| r.hash()).collect())
            .collect()
    });
    let std = crate::stdlib::library()?;
    let files: Vec<(String, DiskSources)> = (0..)
        .zip(&raw_files)
        .map(|(i, (dir, name, src, paths))| {
            let held = hashes.as_ref().and_then(|c| c.get(i)).map(Vec::as_slice);
            (name.clone(), DiskSources::of(dir, src, paths, held))
        })
        .collect();
    let count = r.count();
    let mut programs = Vec::with_capacity(count);
    for _ in 0..count {
        if r.u8() != 0 {
            programs.push(Err(r.str().to_owned()));
            continue;
        }
        let at = r.u32() as usize;
        let (entries, requires, dev_requires) = (strings(r), read_requires(r), read_requires(r));
        let deps = (0..r.count())
            .map(|_| {
                let (di, identity, fetched, reqs) = (
                    r.u32() as usize,
                    r.str().to_owned(),
                    flag(r),
                    read_requires(r),
                );
                let (name, mut sources) = files
                    .get(di)
                    .cloned()
                    .ok_or_else(|| format!("malformed dep index {di}"))?;
                // A dependency is used through its library alone, so its
                // listing leaves out its tests and tasks (`cli.task.no-path`).
                sources.partial = true;
                Ok(DiskPackage {
                    name,
                    identity,
                    sources,
                    requires: reqs,
                    fetched,
                })
            })
            .collect::<Result<Vec<_>, String>>();
        let host_packages: Vec<_> = (0..r.count())
            .map(|i| hd_driver::HostPackage {
                package: u16::try_from(i).unwrap_or(u16::MAX),
                identity: r.str().to_owned(),
                versioned_source: text_owned(r),
                declarations: flag(r).then(|| HostDeclarations {
                    line: r.u32(),
                    providers: flag(r).then(|| {
                        (0..r.count())
                            .map(|_| HostProvider {
                                trait_path: r.str().to_owned(),
                                path: text_owned(r),
                                c: text_owned(r),
                                malformed: text_owned(r),
                                line: r.u32(),
                            })
                            .collect()
                    }),
                }),
                manifest: r.str().to_owned(),
            })
            .collect();
        let grants = Some([strings(r), strings(r)]);
        let target = text_owned(r);
        let base = Program::base(std);
        let built = (|| {
            let (package, sources) = files
                .get(at)
                .cloned()
                .ok_or_else(|| format!("malformed files index {at}"))?;
            Ok(Program {
                package,
                sources,
                host_packages,
                entry: "main".to_owned(),
                requires,
                dev_requires,
                deps: deps?,
                grants,
                entries,
                target: target
                    .as_deref()
                    .map_or(Ok(base.target), crate::asked::target)?,
                ..base
            })
        })();
        programs.push(built);
    }
    Ok(programs)
}

/// A single-file program that holds `bytes`: FILE on disk (`cli.file.run`)
/// when `target` is `Some`, or standard input (`cli.stdin.program`) as a
/// synthetic `main.hd` when `None`. Only that file is a source, and it may use
/// only std (`module.single-file.definition`).
pub(crate) fn load_single(
    target: Option<&Path>,
    bytes: &[u8],
    package: &str,
) -> Result<Program, String> {
    let (root, name, identity) = match target {
        Some(target) => {
            let root = target
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let name = target
                .file_name()
                .ok_or("not a file")?
                .to_string_lossy()
                .into_owned();
            // The set's name across runs is the file's real path, in a domain
            // of its own: a package whose directory holds the file is another
            // set.
            let identity = hd_run::canonicalize(target).ok().map(|real| {
                let mut h = StableHasher::new("disk-file");
                h.str(&real.to_string_lossy());
                h.finish()
            });
            (root.to_path_buf(), name, identity)
        }
        None => (
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            "main.hd".to_owned(),
            // One name for every standard input: a new text replaces its
            // last-run record instead of adding one.
            Some(StableHasher::new("disk-stdin").finish()),
        ),
    };
    let mut sources = DiskSources {
        root,
        identity,
        ..DiskSources::default()
    };
    sources.add_synthetic(&name, bytes);
    Ok(Program {
        sources,
        package: package.to_owned(),
        entry: module_below(&name),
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

/// Builds a package [`Program`] directly from values for unit tests that
/// exercise the driver/store without running the `hd` launcher.
#[cfg(test)]
pub(crate) fn test_package(root: &Path, name: &str, files: &[String]) -> Result<Program, String> {
    let mut sorted = files.to_vec();
    sorted.sort_stable();
    Ok(Program {
        package: name.to_owned(),
        sources: DiskSources::of(&root.to_string_lossy(), "src", &sorted, None),
        host_packages: vec![hd_driver::HostPackage {
            package: 0,
            identity: ".".to_owned(),
            versioned_source: None,
            declarations: None,
            manifest: "hd.toml".to_owned(),
        }],
        entry: "main".to_owned(),
        grants: Some([Vec::new(), Vec::new()]),
        ..Program::base(crate::stdlib::library()?)
    })
}

/// Builds a local dependency [`DiskPackage`] directly from values for unit
/// tests.
#[cfg(all(test, unix))]
pub(crate) fn test_dep(root: &Path, name: &str, identity: &str, files: &[String]) -> DiskPackage {
    let mut sorted = files.to_vec();
    sorted.sort_stable();
    let mut sources = DiskSources::of(&root.to_string_lossy(), "src", &sorted, None);
    sources.partial = true;
    DiskPackage {
        name: name.to_owned(),
        identity: identity.to_owned(),
        sources,
        requires: Vec::new(),
        fetched: false,
    }
}

/// The file `target` alone, for unit tests.
#[cfg(all(test, unix))]
pub(crate) fn load_file(target: &Path) -> Result<Program, String> {
    let bytes = std::fs::read(target).map_err(|e| e.to_string())?;
    load_single(Some(target), &bytes, "alone")
}

// Stamps exist only on Unix; elsewhere every file is read, as before.
#[cfg(all(test, unix))]
mod stamp_tests {
    use super::*;
    use hd_driver::{Goal, build_packages};
    use hd_testkit::Scratch;

    /// A file that holds something else than the program `hd` found stops the
    /// run, and nothing is kept of it.
    #[test]
    fn a_file_that_changed_since_the_load_is_an_error() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "disk-changed",
        );
        std::fs::create_dir_all(dir.join("src")).expect("src");
        let file = dir.join("src/lib.hd");
        std::fs::write(&file, "pub fn f() -> i32: 1\n").expect("write");
        let mut program = test_package(&dir, "shop", &["src/lib.hd".to_owned()]).expect("package");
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
        let place = hd_driver::CachePlace::new(Hash128(1), Hash128(2), false);
        crate::asked::cache_put(Some(place), &program, &store, b"answer");
        assert!(place.read(&store).is_none());
    }
}
