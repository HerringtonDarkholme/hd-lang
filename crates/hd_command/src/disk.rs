//! Disk `SourceSet` and loaded packages as `hd_driver` takes them.
//! `selfhost/src/deps/program.hd` loads packages and sends them over the binary
//! wire (`selfhost/src/command/compile.hd:put_loaded`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap, SliceSort as _, StableHasher};
use hd_driver::{CacheVerification, Dependency, Packages};
use hd_project::{
    HostDeclarations, HostProvider, SourceEntry, SourceSet, content_stamp, module_below,
};

use crate::asked::{flag, strings, text_owned};

pub(crate) const TOOLCHAIN: &str = env!("CARGO_PKG_VERSION");

/// The `.hd` files under a root, read on demand. A custom `[source] root` is
/// listed under `src/` and mapped back to disk by `display` / `disk_path`.
#[derive(Clone, Default)]
pub struct DiskSources {
    root: PathBuf,
    files: Vec<SourceEntry>,
    src: Option<String>,
    synthetic: Vec<(String, Arc<[u8]>)>,
    identity: Option<Hash128>,
    partial: bool,
    held: Arc<HashMap<String, Hash128>>,
    read: Arc<std::sync::Mutex<HashMap<String, Arc<[u8]>>>>,
    changed: Arc<OnceLock<String>>,
}

impl DiskSources {
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let before = self.files.len();
        self.files.retain(|e| keep(&e.path));
        self.partial |= self.files.len() < before;
    }

    pub(crate) fn for_test(&self, paths: &[String]) -> std::borrow::Cow<'_, Self> {
        if paths.iter().eq(self.files.iter().map(|e| &e.path)) {
            return std::borrow::Cow::Borrowed(self);
        }
        let keep: hd_base::HashSet<_> = paths.iter().map(String::as_str).collect();
        let mut sources = self.clone();
        sources.retain(|p| keep.contains(p));
        std::borrow::Cow::Owned(sources)
    }

    pub fn add_synthetic(&mut self, path: &str, text: impl AsRef<[u8]>) {
        let text = text.as_ref();
        self.files.push(SourceEntry {
            path: path.to_owned(),
            stamp: content_stamp(text),
        });
        self.files.sort_stable_by(|a, b| a.path.cmp(&b.path));
        self.synthetic.push((path.to_owned(), Arc::from(text)));
    }

    pub fn set_text(&mut self, path: &str, text: &str) {
        if let Some(e) = self.files.iter_mut().find(|e| e.path == path) {
            e.stamp = content_stamp(text.as_bytes());
        }
        self.synthetic.retain(|(p, _)| p != path);
        self.synthetic
            .push((path.to_owned(), Arc::from(text.as_bytes())));
    }

    pub fn remove_synthetic(&mut self, path: &str) {
        self.files.retain(|e| e.path != path);
        self.synthetic.retain(|(p, _)| p != path);
    }

    pub fn display(&self, path: &str) -> String {
        match (&self.src, path.strip_prefix("src/")) {
            (Some(dir), Some(rest)) => format!("{dir}/{rest}"),
            _ => path.to_owned(),
        }
    }

    pub fn disk_path(&self, path: &str) -> PathBuf {
        self.root.join(self.display(path))
    }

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
        sources.files = paths
            .iter()
            .enumerate()
            .map(|(i, path)| SourceEntry {
                path: path.clone(),
                stamp: held
                    .and_then(|h| h.get(i).copied())
                    .unwrap_or_else(|| content_stamp(&sources.read(path).unwrap_or_default())),
            })
            .collect();
        sources.held = Arc::new(
            sources
                .files
                .iter()
                .map(|e| (e.path.clone(), e.stamp))
                .collect(),
        );
        sources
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
        if self
            .held
            .get(path)
            .is_some_and(|h| *h != content_stamp(&bytes))
        {
            let _ = self.changed.set(self.display(path));
        }
        if let Ok(mut m) = self.read.lock() {
            m.insert(path.to_owned(), Arc::clone(&bytes));
        }
        Some(bytes)
    }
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

pub(crate) fn read_regular(path: &Path) -> Option<Vec<u8>> {
    std::fs::metadata(path)
        .is_ok_and(|m| m.is_file())
        .then(|| std::fs::read(path).ok())
        .flatten()
}

pub type Requires = Vec<(String, u16)>;

#[derive(Clone)]
pub struct Program {
    pub std: &'static hd_driver::StandardLibrary,
    pub host_packages: Vec<hd_driver::HostPackage>,
    pub c_tables: bool,
    pub sources: DiskSources,
    pub package: String,
    pub entry: String,
    pub requires: Requires,
    pub dev_requires: Requires,
    pub deps: Vec<DiskPackage>,
    pub single_file: bool,
    pub grants: Option<[Vec<String>; 2]>,
    pub entries: Vec<String>,
    pub target: hd_driver::WasmTarget,
}

#[derive(Clone)]
pub struct DiskPackage {
    pub name: String,
    pub identity: String,
    pub sources: DiskSources,
    pub requires: Requires,
    pub fetched: bool,
}

impl Program {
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

    #[must_use]
    pub fn with_entry(self, file: &str) -> Program {
        Program {
            entry: module_below(file),
            ..self
        }
    }

    pub(crate) fn changed(&self) -> bool {
        std::iter::once(&self.sources)
            .chain(self.deps.iter().map(|d| &d.sources))
            .any(SourceSet::has_read_errors)
    }

    pub fn only_program(&mut self, entry_file: &str) {
        self.sources
            .retain(|path| hd_project::in_program(entry_file, path));
    }

    pub fn packages(&self) -> Packages<'_> {
        Packages {
            host_packages: self.host_packages.clone(),
            host_declaration_sources: std::iter::once(&self.sources as &dyn SourceSet)
                .chain(self.deps.iter().map(|d| &d.sources as &dyn SourceSet))
                .collect(),
            grants: self.grants.clone(),
            c_tables: self.c_tables,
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

/// Decodes binary `Loaded` (with optional inline content hashes) directly into
/// `Program`s in one pass.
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
    let files: Vec<(String, DiskSources)> = raw_files
        .iter()
        .enumerate()
        .map(|(i, (dir, name, src, paths))| {
            let held = hashes.as_ref().and_then(|c| c.get(i)).map(Vec::as_slice);
            (name.clone(), DiskSources::of(dir, src, paths, held))
        })
        .collect();
    let mut programs = Vec::with_capacity(r.count());
    for _ in 0..programs.capacity() {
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

/// A single-file program (on disk when `target` is `Some`, or stdin when `None`).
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

pub(crate) fn no_package(cwd: &Path) -> Result<Program, String> {
    Ok(Program {
        sources: DiskSources {
            root: cwd.to_path_buf(),
            ..DiskSources::default()
        },
        package: "repl".to_owned(),
        ..Program::base(crate::stdlib::library()?)
    })
}

/// Lightweight local-package loader for Rust unit tests.
#[cfg(test)]
pub(crate) fn load_package(root: &Path) -> Result<Program, String> {
    fn walk(base: &Path, sub: &str, out: &mut Vec<String>) {
        for e in std::fs::read_dir(base.join(sub))
            .into_iter()
            .flatten()
            .flatten()
        {
            let rel = format!("{sub}/{}", e.file_name().to_string_lossy());
            if e.path().is_dir() {
                walk(base, &rel, out);
            } else if Path::new(&rel)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("hd"))
            {
                out.push(rel);
            }
        }
    }
    type Parsed = (
        String,
        Vec<(String, PathBuf)>,
        Option<HostDeclarations>,
        Vec<String>,
    );
    fn parse(dir: &Path) -> Result<Parsed, String> {
        let text = std::fs::read_to_string(dir.join("hd.toml")).map_err(|e| e.to_string())?;
        let (mut name, mut sec, mut deps, mut caps) = (String::new(), "", Vec::new(), Vec::new());
        let mut host: Option<(u32, Vec<HostProvider>)> = None;
        for (i, raw) in text.lines().enumerate() {
            let (line, n) = (raw.trim(), u32::try_from(i + 1).unwrap_or(u32::MAX));
            if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                sec = s.trim();
                if sec == "host" {
                    host = Some((n, Vec::new()));
                }
            } else if let Some((k, v)) = line.split_once('=').filter(|_| !line.starts_with('#')) {
                let (k, v) = (k.trim().trim_matches('"'), v.trim());
                match sec {
                    "package" if k == "name" => name = v.trim_matches('"').to_owned(),
                    "dependencies" => {
                        if let Some(p) = v.split("path").nth(1).and_then(|s| s.split('"').nth(1)) {
                            deps.push((k.to_owned(), dir.join(p)));
                        }
                    }
                    "host" => {
                        if let Some((_, list)) = &mut host {
                            list.push(HostProvider {
                                trait_path: k.to_owned(),
                                path: Some(v.trim_matches('"').to_owned()),
                                c: None,
                                malformed: None,
                                line: n,
                            });
                        }
                    }
                    "capabilities" => caps.push(k.to_owned()),
                    _ => {}
                }
            }
        }
        Ok((
            name,
            deps,
            host.map(|(line, p)| HostDeclarations {
                providers: Some(p),
                line,
            }),
            caps,
        ))
    }
    let std = crate::stdlib::library()?;
    let (package, dep_specs, root_host, caps) = parse(root)?;
    let mut files = Vec::new();
    for sub in ["src", "tests", "tasks"] {
        walk(root, sub, &mut files);
    }
    files.sort_stable();
    let sources = DiskSources::of(&root.to_string_lossy(), "src", &files, None);
    let (mut requires, mut deps) = (Vec::new(), Vec::new());
    let mut host_packages = vec![hd_driver::HostPackage {
        package: 0,
        identity: ".".to_owned(),
        versioned_source: None,
        declarations: root_host,
        manifest: "hd.toml".to_owned(),
    }];
    for (i, (key, dir)) in dep_specs.into_iter().enumerate() {
        let idx = u16::try_from(i + 1).unwrap_or(u16::MAX);
        let (dep_name, _, dep_host, _) = parse(&dir)?;
        let mut dep_files = Vec::new();
        walk(&dir, "src", &mut dep_files);
        dep_files.sort_stable();
        let mut dep_sources = DiskSources::of(&dir.to_string_lossy(), "src", &dep_files, None);
        dep_sources.partial = true;
        let rel = format!(
            "../{}",
            dir.file_name().unwrap_or_default().to_string_lossy()
        );
        requires.push((key, idx));
        deps.push(DiskPackage {
            name: dep_name,
            identity: rel.clone(),
            sources: dep_sources,
            requires: Vec::new(),
            fetched: false,
        });
        host_packages.push(hd_driver::HostPackage {
            package: idx,
            identity: rel.clone(),
            versioned_source: None,
            declarations: dep_host,
            manifest: format!("{rel}/hd.toml"),
        });
    }
    Ok(Program {
        package,
        sources,
        host_packages,
        entry: "main".to_owned(),
        requires,
        deps,
        grants: Some([caps, Vec::new()]),
        ..Program::base(std)
    })
}

#[cfg(all(test, unix))]
pub(crate) fn load_file(target: &Path) -> Result<Program, String> {
    load_single(
        Some(target),
        &std::fs::read(target).map_err(|e| e.to_string())?,
        "alone",
    )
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
        assert_eq!(
            program.grants,
            Some([vec!["Process".to_owned()], Vec::new()]),
            "a dependency's grants are not the root's"
        );
        let hosts = program.packages().host_packages;
        assert_eq!(hosts.len(), 3);
        assert!(hosts[0].declarations.is_none());
        assert_eq!(hosts[0].identity, ".");
        assert_ne!(hosts[1].identity, hosts[2].identity);
        for (i, name) in [(1, "left"), (2, "right")] {
            assert_eq!(hosts[i].package, u16::try_from(i).unwrap());
            assert_eq!(hosts[i].identity, format!("../{name}"));
            assert!(hosts[i].versioned_source.is_none());
            assert!(
                hosts[i].manifest.ends_with(&format!("{name}/hd.toml"))
                    || hosts[i].manifest.ends_with(&format!("{name}\\hd.toml"))
            );
            let declarations = hosts[i].declarations.as_ref().unwrap();
            assert_eq!(declarations.line, 3);
            let [provider] = &declarations.providers.as_ref().unwrap()[..] else {
                panic!("one provider");
            };
            assert_eq!(provider.trait_path, "Server");
            assert_eq!(provider.line, 4);
            assert_eq!(provider.path.as_deref(), Some("provider.mjs"));
        }
    }
}

#[cfg(all(test, unix))]
mod stamp_tests {
    use super::*;
    use hd_driver::{Goal, build_packages};
    use hd_testkit::Scratch;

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
