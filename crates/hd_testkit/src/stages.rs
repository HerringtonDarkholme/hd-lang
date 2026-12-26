//! Plain hd stage cases under `tests/cases/<topic>/`, with separate
//! generated outputs under `tests/baselines/<topic>/` (#675).
//! The runner is hd (`selfhost/src/cases`): it reads a case's header, makes
//! the `tokens` and `tree` views, and compares, shows and blesses the
//! baselines. [`cases`] runs it. This module makes the views that need a
//! stage still in Rust, each of a [`Program`] as a [`Build`].

mod cases;
mod counts;
mod diagnostics;
mod inspection;
mod layout;
pub mod node_host;
mod own;
mod wat;
pub use cases::{parse, run_dir, whole_view};
pub use wat::wat_for;

use hd_base::SliceSort as _;
use hd_driver::{Goal, Host, PositionPool};
use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Deserializer, de::Error as _};

/// What the front stage gives of a unit `app` of the one module `text`
/// (`hd_driver::selfhost`): its interface entry's columns.
///
/// # Panics
/// The stage stops.
#[must_use]
pub fn unit_columns(text: &str) -> hd_stages::UnitColumns {
    use hd_stages::Given;
    let job = format!(
        "goal entry\nunit app\nmodule app 0 {}\n{text}\nroots app app app none 0\nend\n",
        text.len()
    );
    let runner = &hd_driver::selfhost::embedded().runner;
    let mut front = runner.front().unwrap_or_else(|why| panic!("{why}"));
    let none = Given::Unit(Box::default());
    let mut serve = |request: &[u8]| match request {
        // Its unit, whether it is usable, a test's and published, and the
        // package outside that has it.
        b"place app" => b"app 1 0 - -".to_vec(),
        _ if request.starts_with(b"place ") => b"- 0 0 - -".to_vec(),
        _ => b"-".to_vec(),
    };
    match front.run(job.into_bytes(), none, &mut serve) {
        Ok(Given::Unit(columns)) => *columns,
        Ok(Given::Syntax(_)) => unreachable!("ruled out: the job began with a unit's columns"),
        Err(why) => panic!("{why}"),
    }
}

/// One plain source case, with header-selected views and builds
/// (`selfhost/src/cases/case.hd`, whose JSON this and its parts read).
#[derive(Clone, Debug, Deserialize)]
pub struct Case {
    pub program: Program,
    pub dumps: Vec<String>,
    /// The builds each view shows, as `@build` writes them, `|` between
    /// two (`# @build: dev | release checked`); one `dev` build by default.
    pub builds: Vec<(String, Build)>,
}

/// A program's main module and optional additional virtual modules.
#[derive(Clone, Debug, Deserialize)]
pub struct Program {
    pub text: String,
    pub subject: (usize, usize),
    pub files: Vec<(String, String)>,
    /// The host capability traits of the `# @profile:` runtime profile.
    #[serde(deserialize_with = "profile")]
    pub profile: Option<Vec<String>>,
    /// Functions the `wat` view prints whole: short runtime names without
    /// `rt:` and `#k`, or exact ordinary item paths
    /// (`# @helpers: enc std/rt.hash/hash_integer`).
    pub helpers: Vec<String>,
    /// The `@host` traits the case's package declares in its manifest's
    /// `[host]` (`# @host: main.Surface`), each package-relative.
    pub hosts: Vec<String>,
    /// The `@host` traits its manifest binds to a C provider
    /// (`# @c-host: main.Disk`, an entry `{ c = "stage" }`, or
    /// `main.Disk=hd_disk` for another library).
    pub c_hosts: Vec<String>,
    /// For a REPL session case (`# @repl: N`): the number of the input the
    /// case's own text is. Its earlier inputs are the `@input` modules.
    pub repl: Option<u32>,
    /// The fuel of each body and header goal of the case's package
    /// (`# @fuel: N`), smaller than `Fuel::BODY_DEFAULT`, so a small case
    /// reaches `item-too-complex` (`fn.limit.complexity.error`) at a chosen
    /// step. The `tir`, `diagnostics`, `spans`, `fixed`, `stdout`,
    /// `functions` and `tests` views build with it (`Packages::body_fuel`).
    pub fuel: Option<u64>,
    /// The file that holds the case's own text when it is not `main.hd`
    /// (`# @main: src/main.hd`), for a case about package layout.
    pub main: Option<String>,
    /// The package's executable entry modules, by path below `src/`
    /// (`# @entry: tool`), as a manifest's `[[bin]]` names them.
    pub entries: Vec<String>,
    /// The `tests` view's name filter (`# @filter: TEXT`): only the cases
    /// whose names contain it, as `hd test --filter` selects
    /// (`cli.test.filter`).
    pub filter: Option<String>,
    /// The root package's name, as its `hd.toml` writes it
    /// (`# @package: acme-shop`); `app` by default.
    pub package: Option<String>,
    /// Whether the root package is a single-file program
    /// (`# @single-file: true`), whose declarations print under the
    /// file's stem (`trait.typeid.name.single-file`).
    pub single_file: bool,
    /// The Wasm target the case builds for (`# @target: wasm64`).
    #[serde(deserialize_with = "wasm_target")]
    pub wasm_target: hd_driver::WasmTarget,
    /// A diagnostic-only std build prepends the case to this existing
    /// module, so inherent implementations can be tested in their home.
    pub std_module: Option<String>,
    /// The dependency packages the case declares
    /// (`# @dependency: money fetched`), which the root requires by name.
    pub deps: Vec<CaseDependency>,
    marked: bool,
}

/// A dependency package of a case: the key the root requires it by and
/// its source writes after `dep.`, its manifest name, whether it was
/// fetched for a version requirement (`module.dbg.own-code`) or is a path
/// dependency, and its package-relative files.
#[derive(Clone, Deserialize)]
pub struct CaseDependency {
    pub key: String,
    pub name: String,
    pub fetched: bool,
    #[serde(rename = "files", deserialize_with = "sources")]
    sources: hd_project::MemorySources,
}

fn sources<'de, D: Deserializer<'de>>(from: D) -> Result<hd_project::MemorySources, D::Error> {
    let mut sources = hd_project::MemorySources::default();
    for (path, text) in Vec::<(String, String)>::deserialize(from)? {
        sources.insert(&path, &text);
    }
    Ok(sources)
}

/// The host traits of the profile that a header names.
fn profile<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Vec<String>>, D::Error> {
    let Some(name) = Option::<String>::deserialize(from)? else {
        return Ok(None);
    };
    let module = hd_project::module_path("app", "main.hd");
    let traits = crate::profile_traits(&name, &module);
    traits
        .ok_or_else(|| D::Error::custom(format!("unknown profile `{name}`")))
        .map(Some)
}

fn wasm_target<'de, D: Deserializer<'de>>(from: D) -> Result<hd_driver::WasmTarget, D::Error> {
    let name = String::deserialize(from)?;
    hd_driver::WasmTarget::parse(&name)
        .ok_or_else(|| D::Error::custom(format!("unknown Wasm target `{name}`")))
}

fn engine<'de, D: Deserializer<'de>>(from: D) -> Result<hd_driver::EngineTarget, D::Error> {
    let name = String::deserialize(from)?;
    match &name[..] {
        "v8" => Ok(hd_driver::EngineTarget::V8),
        "wasmtime" => Ok(hd_driver::EngineTarget::Wasmtime),
        "browser" => Ok(hd_driver::EngineTarget::Browser),
        _ => Err(D::Error::custom(format!("unknown engine `{name}`"))),
    }
}

impl std::fmt::Debug for CaseDependency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaseDependency")
            .field("key", &self.key)
            .field("name", &self.name)
            .field("fetched", &self.fetched)
            .finish_non_exhaustive()
    }
}

impl Program {
    /// Reads valid hd with optional subject comments. Without a marker,
    /// the subject is the whole file.
    ///
    /// # Errors
    /// An invalid or empty subject marker.
    pub fn new(text: &str) -> Result<Self, String> {
        cases::program(text)
    }

    #[must_use]
    pub fn inside(&self, lo: usize, hi: usize) -> bool {
        lo >= self.subject.0 && hi <= self.subject.1 && lo < hi
    }

    /// The file that holds the case's own text: `main.hd`, or `repl#N`
    /// for REPL input `N`.
    fn main_file(&self) -> String {
        match (&self.repl, &self.main) {
            (Some(n), _) => hd_project::repl_file(*n),
            (None, Some(main)) => main.clone(),
            (None, None) => "main.hd".to_owned(),
        }
    }

    /// The root package's name: `@package`'s, or `app`.
    fn package_name(&self) -> &str {
        self.package.as_deref().unwrap_or("app")
    }

    fn sources(&self) -> hd_project::MemorySources {
        let mut sources = hd_project::MemorySources::default();
        sources.insert(&self.main_file(), &self.text);
        for (name, text) in &self.files {
            sources.insert(name, text);
        }
        sources
    }
}

/// A view's output, either a flat marked excerpt or rows attributed to
/// source starts. The same rendering walk serves both modes; no per-line
/// recompilation and no synthetic source origins.
struct Dump<'a> {
    program: &'a Program,
    at: usize,
    flat: String,
    rows: BTreeMap<usize, String>,
}

impl<'a> Dump<'a> {
    fn new(program: &'a Program) -> Self {
        Self {
            program,
            at: 0,
            flat: String::new(),
            rows: BTreeMap::new(),
        }
    }

    fn at(&mut self, offset: usize) {
        let offset = offset.min(self.program.text.len());
        self.at = self.program.text.as_bytes()[..offset]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1);
    }

    fn push_str(&mut self, text: &str) {
        let _ = self.write_str(text);
    }

    fn finish(self) -> String {
        if self.program.marked {
            return self.flat;
        }
        let mut out = String::new();
        let mut at = 0;
        let mut rows = self.rows.into_iter().peekable();
        for line in self.program.text.split_inclusive('\n') {
            out.push_str(line.trim_end_matches('\n'));
            out.push('\n');
            let end = at + line.len();
            while rows.peek().is_some_and(|(pos, _)| *pos < end) {
                let (_, text) = rows.next().expect("peeked row");
                for l in text.lines() {
                    let _ = writeln!(out, "> {l}");
                }
            }
            at = end;
        }
        for (_, text) in rows {
            for line in text.lines() {
                let _ = writeln!(out, "> {line}");
            }
        }
        out
    }
}

impl std::fmt::Write for Dump<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.flat.push_str(text);
        self.rows.entry(self.at).or_default().push_str(text);
        Ok(())
    }
}

/// The store every view of a test run shares, so that std is prepared once per
/// build setting instead of once per view.
fn shared_store() -> &'static hd_cache::MemoryStore {
    static STORE: std::sync::OnceLock<hd_cache::MemoryStore> = std::sync::OnceLock::new();
    STORE.get_or_init(hd_cache::MemoryStore::default)
}

/// The TIR view: the checked TIR of each body of the program's own
/// package, keeping the instructions whose source lies inside the
/// subject, after the body's path; then the build's diagnostics.
#[must_use]
pub fn tir(p: &Program) -> String {
    let src = p.sources();
    let host = Host {
        render_tir: &["app/*"],
        ..crate::serial_host(&src, shared_store())
    };
    let built = match p.repl {
        // The session through input `n`, built as one run, as a host
        // rebuilds a session (`Packages::inputs_from`).
        Some(n) => {
            let session = hd_driver::Session::linked();
            let packages = hd_driver::Packages {
                session: Some(&session),
                inputs_from: Some(1),
                ..hd_driver::Packages::default()
            };
            hd_driver::build_packages(&host, "app", &packages, &Goal::ReplInput { input: n })
        }
        None => hd_driver::build_packages(
            &host,
            "app",
            &hd_driver::Packages {
                body_fuel: p.fuel,
                ..hd_driver::Packages::default()
            },
            &Goal::Analyze,
        ),
    };
    let main_file = p.main_file();
    let mut pool = PositionPool::default();
    let positions = built.positions(&mut pool);
    let mut out = Dump::new(p);
    for (item, text) in &built.tir_text {
        let mut lines = Vec::new();
        for line in text.lines() {
            let Some(rest) = line.trim_start().strip_prefix('%') else {
                continue;
            };
            let Some(k) = rest.split(' ').next().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            if let Some((file, lo, hi)) = positions.span(item, k)
                && file == main_file
                && p.inside(lo as usize, hi as usize)
            {
                lines.push((lo as usize, line.trim()));
            }
        }
        if !lines.is_empty() {
            out.at(lines
                .iter()
                .map(|(lo, _)| *lo)
                .min()
                .expect("kept instructions"));
            let _ = writeln!(out, "{item}");
            // The locals the kept instructions name, as the body declares
            // them, so a reader sees their names and types.
            for local in text.lines().filter_map(|l| l.trim().strip_prefix("local ")) {
                let id = local.split(' ').next().unwrap_or_default();
                if lines
                    .iter()
                    .any(|(_, l)| l.split([' ', ']', '[']).any(|w| w == id))
                {
                    let _ = writeln!(out, "  local {local}");
                }
            }
            for (lo, l) in lines {
                out.at(lo);
                let _ = writeln!(out, "  {l}");
            }
        }
    }
    let rendered = built.render();
    if !rendered.trim().is_empty() {
        out.at(p.text.len());
        let _ = writeln!(out, "{}", rendered.trim_end());
    }
    out.finish()
}

/// The root package's manifest host registrations, shared by linked and
/// inspection builds. One manifest over the header bytes, parsed once; an
/// empty header allocates nothing.
fn host_packages(p: &Program, package: &str) -> Vec<hd_driver::HostPackage> {
    if p.hosts.is_empty() && p.c_hosts.is_empty() {
        Vec::new()
    } else {
        let manifest: String = std::iter::once("[host]\n".to_owned())
            .chain(
                p.hosts
                    .iter()
                    .map(|t| format!("\"{t}\" = \"provider.ts\"\n")),
            )
            .chain(p.c_hosts.iter().map(|t| {
                // `TRAIT=LIBRARY` names the library; `stage` by default.
                let (t, library) = t.split_once('=').unwrap_or((t, "stage"));
                format!("\"{t}\" = {{ c = \"{library}\" }}\n")
            }))
            .collect();
        vec![hd_driver::HostPackage {
            package: 0,
            identity: package.to_owned(),
            versioned_source: None,
            declarations: crate::manifest(&manifest).host,
            manifest: "hd.toml".to_owned(),
        }]
    }
}

/// The packages of a `diagnostics`, `spans`, `fixed`, `stdout`,
/// `functions` or `tests` build of `p` as `build`: the case's `@fuel`,
/// `@profile`, `@entry`, `@single-file`, `@host` and `@dependency` packages, and
/// `@build`'s level (`release` runs the optimized pipeline, and a
/// program gets the release profile), engine target and checked runtime.
/// Every build verifies the ownership passes' output
/// (`Packages::verify_own`), as a debug-built compiler always does, so a
/// test run of a release-built harness (CI's) checks the same. It costs
/// only the case package's whole-result reuse, which a case never repeats.
fn packages(p: &Program, build: Build) -> hd_driver::Packages<'_> {
    let mut packages = hd_driver::Packages {
        host_packages: host_packages(p, if build.std { "std" } else { p.package_name() }),
        requires: (p.deps.iter().zip(1..))
            .map(|(d, index)| (d.key.clone(), index))
            .collect(),
        deps: p
            .deps
            .iter()
            .map(|d| hd_driver::Dependency {
                name: d.name.clone(),
                identity: format!("stage-case/{}", d.key),
                sources: &d.sources,
                requires: Vec::new(),
                fetched: d.fetched,
            })
            .collect(),
        body_fuel: p.fuel,
        profile: p.profile.clone(),
        entries: p.entries.clone(),
        checked: build.checked,
        single_file: p.single_file,
        wasm_target: p.wasm_target,
        verify_own: true,
        target: build.target,
        ..hd_driver::Packages::default()
    };
    if build.release {
        packages.level = hd_driver::OptLevel::Optimized;
        packages.build_profile = hd_driver::BuildProfile::Release;
    }
    packages
}

/// The diagnostics view: every diagnostic of the case's `Analyze` build,
/// as `severity: file:line:column: code: message`, in source order, each
/// followed by its fix-its' edits ([`diagnostics::render`]). With
/// `@build: tests` it checks the `tests:` blocks too (`Goal::CheckTests`,
/// as `hd check --tests` does).
#[must_use]
pub fn diagnostics(p: &Program, build: Build) -> String {
    diagnostics::render(&check(p, build, &p.sources()))
}

/// The supplied std's sources with the case of `p` added as the std module
/// [`own::STD_CASE`]: what a `std` build compiles, so the case may use the
/// runtime modules (`module.rt.std-only`).
fn std_with_case(p: &Program) -> hd_project::MemorySources {
    let mut std = crate::std_sources();
    if let Some(path) = &p.std_module {
        // Cost: one copy of each selected module, only for this fixture.
        // Keeping the case first preserves its diagnostic source offsets.
        for (path, added) in std::iter::once((path.as_str(), p.text.as_str())).chain(
            p.files
                .iter()
                .map(|(path, text)| (path.as_str(), text.as_str())),
        ) {
            let original = hd_project::SourceSet::read(&std, path)
                .unwrap_or_else(|| panic!("no std module `{path}`"));
            let mut text = String::with_capacity(added.len() + 1 + original.len());
            text.push_str(added);
            text.push('\n');
            text.push_str(&crate::demote_module_doc(&String::from_utf8_lossy(
                &original,
            )));
            std.insert(path, &text);
        }
    } else {
        std.insert(own::STD_CASE, &p.text);
    }
    std
}

/// The `diagnostics` view's build of `p` as `build`, from `src`: the
/// case's own sources, or the `fixed` view's edited ones.
/// A `std` build checks the case as std's module `rt_tests.stage_case`,
/// beside the supplied std sources, so it may use the runtime modules
/// (`module.rt.std-only`).
fn check(p: &Program, build: Build, src: &hd_project::MemorySources) -> hd_driver::Output {
    let in_std;
    let (sources, package) = if build.std {
        in_std = std_with_case(p);
        (&in_std, "std")
    } else {
        (src, p.package_name())
    };
    let host = crate::serial_host(sources, shared_store());
    let mut packages = packages(p, build);
    packages.std_leaf = build
        .std
        .then_some(p.std_module.as_deref().unwrap_or(own::STD_CASE));
    let goal = if build.tests {
        Goal::CheckTests
    } else {
        Goal::Analyze
    };
    hd_driver::build_packages(&host, package, &packages, &goal)
}

/// The tests view: the `tests:` blocks built as `hd test` builds them
/// (`Goal::Tests`, with the case's `@filter`), as the build's diagnostics, then the test plan, one
/// case per line (`kind "name" file:line`, with its `ignore`, expected
/// panic or reason it cannot run), then, when the build has no errors,
/// each result record of the runnable cases from the shared Node host
/// ([`node_host::run_tests`]), after its case's name.
#[must_use]
pub fn tests(p: &Program, at: Build) -> String {
    let src = p.sources();
    let host = crate::serial_host(&src, shared_store());
    let packages = packages(p, at);
    let goal = Goal::Tests {
        module: None,
        filter: p.filter.clone(),
    };
    let built = hd_driver::build_packages(&host, p.package_name(), &packages, &goal);
    let mut out = diagnostics::render(&built);
    let _ = writeln!(out, "-- plan");
    for case in &built.tests {
        let _ = write!(
            out,
            "{} {:?} {}:{}",
            case.kind, case.name, case.file, case.line
        );
        for (label, value) in [
            ("ignore", &case.ignore),
            ("expect panic", &case.expect_panic),
            ("cannot run", &case.unsupported),
        ] {
            if let Some(value) = value {
                let _ = write!(out, "; {label}: {value}");
            }
        }
        out.push('\n');
    }
    let runs: Vec<_> = built
        .tests
        .iter()
        .filter(|case| case.ignore.is_none())
        .filter_map(|case| case.run.map(|run| (case, run)))
        .collect();
    if built.diags.has_errors() || runs.is_empty() {
        return out;
    }
    let Some(wasm) = &built.wasm else {
        out.push_str("-- no program\n");
        return out;
    };
    let list: Vec<String> = runs
        .iter()
        .map(|(case, (test, init))| format!("{test}:{init}:{}", case.kind))
        .collect();
    let _ = writeln!(out, "-- results");
    match node_host::run_tests(wasm, &list.join(","), RUN_LIMIT) {
        Ok(ran) if ran.exit == 0 => {
            for line in String::from_utf8_lossy(&ran.stdout).lines() {
                // `{"test":N,...}`: the case's export index, then the rest.
                let parsed = line.strip_prefix("{\"test\":").and_then(|rest| {
                    let (index, rest) = rest.split_once(',')?;
                    Some((index.parse::<u32>().ok()?, rest))
                });
                match parsed.and_then(|(index, rest)| {
                    runs.iter()
                        .find(|(_, (test, _))| *test == index)
                        .map(|(case, _)| (case, rest))
                }) {
                    Some((case, rest)) => {
                        let rest = without_cycle_report_in_json(rest);
                        let _ = writeln!(out, "{}: {{{rest}", case.name);
                    }
                    None => {
                        let _ = writeln!(out, "{line}");
                    }
                }
            }
        }
        Ok(ran) => out.push_str(&shown_run(&ran.exit.to_string(), &ran.stdout, &ran.stderr)),
        Err(error) => {
            let _ = writeln!(out, "host failed: {error}");
        }
    }
    out
}

/// The stdout view: the program built from `main` on the dev pipeline (or
/// as `@build` says) and run on the default host, as its exit status, standard output and
/// standard error; or its diagnostics when it does not build. Every run of
/// the test process goes to one long-lived Node host ([`node_host`]),
/// which reports what a lone `node host/run.ts` run of the program would.
#[must_use]
pub fn stdout(p: &Program, build: Build) -> String {
    let wasm = match program_wasm(p, build) {
        Ok(wasm) => wasm,
        Err(failed) => return failed,
    };
    match node_host::run(&wasm, &[], RUN_LIMIT) {
        Ok(ran) => shown_run(&ran.exit.to_string(), &ran.stdout, &ran.stderr),
        Err(error) => format!("host failed: {error}\n"),
    }
}

/// How long one `stdout` case's program may run on the shared host. A
/// stage program runs in milliseconds; one that overruns fails alone.
const RUN_LIMIT: std::time::Duration = std::time::Duration::from_mins(1);

/// The program of `p` built from `main` as `build` says (the dev pipeline
/// by default), or the `stdout` view's text for a build that fails.
///
/// # Errors
/// The build reports diagnostics or writes no Wasm.
pub fn program_wasm(p: &Program, at: Build) -> Result<Vec<u8>, String> {
    let built = link(p, at, packages(p, at))?;
    Ok(built.wasm.expect("a linked program has Wasm"))
}

/// The program of `p` linked from its `main` with `packages`, or the
/// `stdout` view's text for a build that fails. A `std` build links the
/// `main` of the std module [`own::STD_CASE`] in the `std` package, as the
/// `diagnostics` view checks it.
fn link(
    p: &Program,
    at: Build,
    mut packages: hd_driver::Packages<'_>,
) -> Result<hd_driver::Output, String> {
    let in_std;
    let src;
    let (sources, package) = if at.std {
        in_std = std_with_case(p);
        packages.std_leaf = Some(own::STD_CASE);
        (&in_std, "std")
    } else {
        src = p.sources();
        (&src, p.package_name())
    };
    let host = crate::serial_host(sources, shared_store());
    let built = hd_driver::build_packages(
        &host,
        package,
        &packages,
        &Goal::Program {
            entry: at.module().into(),
        },
    );
    if built.wasm.is_some() && built.diags.is_empty() {
        Ok(built)
    } else {
        Err(format!("build failed\n{}", diagnostics::render(&built)))
    }
}

/// The functions view: every function the program linked from `main`
/// defines, in link order, by its debug name, then an instance's type
/// arguments in brackets. It reads the build's instruction origins
/// (`Packages::instruction_origins`), which a release build without a
/// name section still records, and never parses the Wasm.
#[must_use]
pub fn functions(p: &Program, at: Build) -> String {
    let mut packages = packages(p, at);
    packages.instruction_origins = true;
    let built = match link(p, at, packages) {
        Ok(built) => built,
        Err(failed) => return failed,
    };
    // By function index: the order the module defines them.
    let mut linked: Vec<_> = built.instruction_origins.iter().collect();
    linked.sort_stable_by_key(|f| f.index);
    let mut out = String::new();
    for f in linked {
        out.push_str(&f.name);
        if !f.type_args.is_empty() {
            let _ = write!(out, " [{}]", f.type_args.join(", "));
        }
        out.push('\n');
    }
    out
}

/// The `stdout` view's text of a run: its exit status, then each
/// non-empty stream.
///
/// A checked build's stderr ends with the `cycles freed:` summary only
/// when the `checked-report` cargo feature is on. CI's workspace test
/// enables it through `hd_command`, and `cargo test -p <crate>` does not, so the
/// line is left out: a baseline never depends on feature unification.
/// Leaks and double frees still fail the checked run itself.
#[must_use]
pub fn shown_run(exit: &str, stdout: &[u8], stderr: &[u8]) -> String {
    let mut out = format!("exit: {exit}\n");
    let stderr = without_cycle_report(stderr);
    for (name, bytes) in [("stdout", stdout), ("stderr", &stderr[..])] {
        let text = String::from_utf8_lossy(bytes);
        if !text.is_empty() {
            let _ = writeln!(out, "-- {name}");
            out.push_str(&text);
            if !text.ends_with('\n') {
                out.push_str("\n<no newline at end>\n");
            }
        }
    }
    out
}

/// `stderr` without the checked report's `cycles freed:` lines.
fn without_cycle_report(stderr: &[u8]) -> Vec<u8> {
    stderr
        .split_inclusive(|&b| b == b'\n')
        .filter(|line| !line.starts_with(b"cycles freed: "))
        .flatten()
        .copied()
        .collect()
}

/// A test result's JSON fields with the checked report's `cycles freed:`
/// lines removed from its `"stderr"` string, for the reason [`shown_run`]
/// gives (#2049's checked dispatch case: CI's every-feature build wrote the
/// report into each case's stderr).
fn without_cycle_report_in_json(fields: &str) -> String {
    const KEY: &str = "\"stderr\":\"";
    let Some(at) = fields.find(KEY) else {
        return fields.to_owned();
    };
    let start = at + KEY.len();
    let bytes = fields.as_bytes();
    let mut end = start;
    while end < bytes.len() && bytes[end] != b'"' {
        end += if bytes[end] == b'\\' { 2 } else { 1 };
    }
    let end = end.min(fields.len());
    let kept: String = fields[start..end]
        .split_inclusive("\\n")
        .filter(|line| !line.starts_with("cycles freed: "))
        .collect();
    format!("{}{kept}{}", &fields[..start], &fields[end..])
}

/// The output of view `name` for `p` built as `build`, or `None` for a
/// view that Rust does not make.
#[must_use]
pub fn view(name: &str, build: Build, p: &Program) -> Option<String> {
    Some(match name {
        "layout" => layout::view(p, build),
        "counts" => counts::view(p, build),
        "tir" => tir(p),
        "own" => own::view(p, build),
        "wat" => wat_for(p, build),
        "diagnostics" => diagnostics(p, build),
        "fixed" => diagnostics::fixed(p, build),
        "spans" => diagnostics::spans(p, build),
        "stdout" => stdout(p, build),
        "functions" => functions(p, build),
        "tests" => tests(p, build),
        _ => return None,
    })
}

/// The build a view shows: its engine target (`v8`, the default,
/// `wasmtime` or `browser`) and its level (`dev`, the default, or
/// `release`: the optimized pipeline and the release profile, as
/// `--release` builds). `std` builds the case as module `std.rt_tests.stage_case`
/// of the standard library, which may use the runtime modules
/// (`module.rt.std-only`); every view but `tests` reads it.
/// `checked` links the checked runtime (`crates/hd_wasm/DESIGN.md`
/// §23.24), whose walks mark buffers, as checked conformance runs do.
/// `program` links from `pub fn main`, including the runtime helpers a
/// fixture build leaves out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Build {
    #[serde(deserialize_with = "engine")]
    pub target: hd_driver::EngineTarget,
    pub release: bool,
    pub std: bool,
    pub checked: bool,
    /// Link a complete program, runtime helpers included.
    pub program: bool,
    /// The `diagnostics`, `spans` and `fixed` views check the `tests:`
    /// blocks too, and the Wasm views show the test program, built as
    /// `hd test` builds it.
    pub tests: bool,
}

impl Build {
    /// The module the case's `main` is in: [`own::STD_CASE_MODULE`] for a
    /// `std` build.
    fn module(self) -> &'static str {
        if self.std {
            own::STD_CASE_MODULE
        } else {
            "main"
        }
    }

    fn goal(self) -> Goal {
        if self.tests {
            return Goal::Tests {
                module: None,
                filter: None,
            };
        }
        let module = self.module().to_owned();
        if self.program {
            Goal::Program { entry: module }
        } else {
            Goal::Fixture {
                modules: vec![module],
            }
        }
    }
}

/// What a crate's stage tests dump for a dump name, a build and a program.
pub type Views<'a> = dyn Fn(&str, Build, &Program) -> Option<String> + Sync + 'a;

#[cfg(test)]
mod tests {
    use super::{
        Build, Program, functions, parse, program_wasm, shown_run, without_cycle_report_in_json,
    };

    #[test]
    fn a_test_result_shows_the_same_text_with_and_without_the_checked_report() {
        let bare = r#""status":0,"trapped":false,"stdout":"","stderr":""}"#;
        let report = r#""status":0,"trapped":false,"stdout":"","stderr":"cycles freed: 0 closure envs, 0 objects\n"}"#;
        assert_eq!(without_cycle_report_in_json(report), bare);
        // A panic's own stderr stays, around the report; an escaped quote
        // inside it does not end the string.
        let with = r#""status":101,"stderr":"panic: \"boom\"\ncycles freed: 0 objects\n"}"#;
        assert_eq!(
            without_cycle_report_in_json(with),
            r#""status":101,"stderr":"panic: \"boom\"\n"}"#
        );
        // A line that only mentions the words is program output.
        let text = r#""stderr":"no cycles freed: here\n"}"#;
        assert_eq!(without_cycle_report_in_json(text), text);
        assert_eq!(
            without_cycle_report_in_json(r#""status":0}"#),
            r#""status":0}"#
        );
    }

    #[test]
    fn a_run_shows_the_same_text_with_and_without_the_checked_report() {
        let report = "cycles freed: 0 closure envs, 0 local cells, 0 frames, 0 waker/all nodes, 0 list/map buffers, 0 list/map headers, 0 objects\n";
        // Only the report on stderr: no stderr section at all.
        assert_eq!(
            shown_run("0", b"hi\n", report.as_bytes()),
            shown_run("0", b"hi\n", b"")
        );
        // A panic's own stderr stays, around the report.
        let with = format!("panic: boom\n{report}");
        assert_eq!(
            shown_run("101", b"", with.as_bytes()),
            "exit: 101\n-- stderr\npanic: boom\n"
        );
        // A line that only mentions the words is program output.
        let text = b"no cycles freed: here\n";
        assert_eq!(
            shown_run("0", b"", text),
            "exit: 0\n-- stderr\nno cycles freed: here\n"
        );
    }

    /// A `std` build links the case as std's module, so a program only std
    /// may write builds (#2324); the ordinary build refuses it.
    #[test]
    fn a_std_build_links_the_case_in_the_std_package() {
        let case = Program::new(include_str!("stages/programs/std_only_use.hd")).expect("case");
        let ordinary = Build::default();
        let std = Build {
            std: true,
            ..ordinary
        };
        let refused = program_wasm(&case, ordinary).expect_err("only std may use it");
        assert!(refused.contains("std-only-use"), "{refused}");
        program_wasm(&case, std).expect("the std build links");
        let linked = functions(&case, std);
        assert!(linked.contains("rt_tests.stage_case"), "{linked}");
        assert!(!functions(&case, ordinary).contains("rt_tests.stage_case"));
    }

    #[test]
    fn a_helper_selector_names_an_emitted_function_or_fails_its_case() {
        let failed = |text: &str| {
            let case = parse(text).expect("case");
            let (_, build) = case.builds[0];
            let panic = std::panic::catch_unwind(|| super::wat_for(&case.program, build))
                .expect_err("an unknown selector fails");
            panic.downcast_ref::<String>().expect("message").clone()
        };
        let misspelt = failed(include_str!("stages/programs/misspelt_helper.hd"));
        assert!(
            misspelt.contains("`@helper app/main/valeu` names no function")
                && misspelt.contains("near: app/main/value"),
            "{misspelt}"
        );
        // A release build asks its dev build before it fails.
        let unknown = failed(include_str!("stages/programs/unknown_helper.hd"));
        assert!(
            unknown.contains("`@helper no/such/helper` names no function this build or its dev build emits; no emitted function's name is near"),
            "{unknown}"
        );
    }
    #[test]
    fn virtual_modules_reach_every_compiler_view_without_leaking_their_spans() {
        let case = parse("# @dump: tir own wat counts layout\n# @file: main.hd\nuse pkg.other.answer\n\nfn result() -> i32: answer()\n\n# @file: other.hd\npub fn answer() -> i32: +42\n").unwrap();
        let (_, dev) = case.builds[0];
        let built = super::inspection::build(&case.program, dev);
        assert!(!built.diags.has_errors(), "{}", built.render());
        for view in ["tir", "own", "wat", "counts", "layout"] {
            let out = super::view(view, dev, &case.program).unwrap();
            assert!(out.contains("fn result()"), "{view}: {out}");
            assert!(!out.contains("pub fn answer()"), "{view}: {out}");
        }
    }
}
