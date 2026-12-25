//! Plain hd stage cases under `tests/cases/<topic>/`, with separate
//! generated outputs under `tests/baselines/<topic>/` (#675).
//! Header comments select dumps/builds and optional virtual modules.
//! Subject comments narrow a dump; otherwise output is attributed to source
//! lines and interleaved below them. Blessing never rewrites source cases.
//! `# @package: NAME` names the case's root package (`app` by default).
//! `# @single-file: true` builds the case as a single-file program.
//! `# @target: wasm64` builds the case for that Wasm target (wasm32 by default).
//! `# @std-module: num.hd` checks a diagnostic case inside that std module.
//! The `functions` view lists the linked program's functions in link order.
//! `# @dependency: [KEY=]NAME [fetched]` begins a dependency package's `@file`s.

mod counts;
mod diagnostics;
mod inspection;
mod layout;
pub mod node_host;
mod own;
mod wat;
pub use wat::wat_for;

use hd_base::SliceSort as _;
use hd_driver::{Goal, Host, PositionPool};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

/// What the front stage gives of a unit `app` of the one module `text`
/// (`hd_driver::selfhost`): its interface entry's columns.
///
/// # Panics
/// The stage stops.
#[must_use]
pub fn unit_columns(text: &str) -> hd_stages::UnitColumns {
    use hd_stages::{Given, StageRunner as _};
    let job = format!(
        "goal entry\nunit app\nmodule app 0 {}\n{text}\nroots app app app none 0\nend\n",
        text.len()
    );
    let runner = &hd_stages::testing::embedded().runner;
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

/// One plain source case, with header-selected views and builds.
#[derive(Clone, Debug)]
pub struct Case {
    pub program: Program,
    pub dumps: Vec<String>,
    /// The builds each view shows, as `@build` writes them, `|` between
    /// two (`# @build: dev | release checked`); one `dev` build by default.
    pub builds: Vec<(String, Build)>,
}

/// A program's main module and optional additional virtual modules.
#[derive(Clone, Debug)]
pub struct Program {
    pub text: String,
    pub subject: (usize, usize),
    pub files: Vec<(String, String)>,
    /// The host capability traits of the `# @profile:` runtime profile.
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
#[derive(Clone)]
pub struct CaseDependency {
    pub key: String,
    pub name: String,
    pub fetched: bool,
    /// Its package index in the build: `i + 1` for the case's `i`th.
    index: u16,
    sources: hd_project::MemorySources,
    files: BTreeMap<String, String>,
}

impl std::fmt::Debug for CaseDependency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaseDependency")
            .field("key", &self.key)
            .field("name", &self.name)
            .field("fetched", &self.fetched)
            .field("files", &self.files)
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
        let span = subject(text)?;
        Ok(Self::with_subject(text, span))
    }

    /// The whole of `text` as the subject, rendered flat as a marked
    /// subject is: one view row after another, with no source lines and
    /// no subject comments read (`whole_view`).
    #[must_use]
    pub fn whole(text: &str) -> Self {
        Self::with_subject(text, Some((0, text.len())))
    }

    fn with_subject(text: &str, span: Option<(usize, usize)>) -> Self {
        Self {
            text: text.to_owned(),
            subject: span.unwrap_or((0, text.len())),
            files: Vec::new(),
            profile: None,
            helpers: Vec::new(),
            hosts: Vec::new(),
            c_hosts: Vec::new(),
            repl: None,
            fuel: None,
            main: None,
            entries: Vec::new(),
            filter: None,
            package: None,
            single_file: false,
            wasm_target: hd_driver::WasmTarget::Wasm32,
            std_module: None,
            deps: Vec::new(),
            marked: span.is_some(),
        }
    }

    #[must_use]
    pub fn inside(&self, lo: usize, hi: usize) -> bool {
        lo >= self.subject.0 && hi <= self.subject.1 && lo < hi
    }

    #[must_use]
    pub fn subject_text(&self) -> &str {
        &self.text[self.subject.0..self.subject.1]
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

/// Parses directives. `@dump`, `@build`, `@profile`, `@host`, `@fuel` and
/// `@helpers` belong in the header comments before the first line of code.
/// `@profile` names a conformance runtime profile
/// ([`crate::profile_traits`]) whose traits the case's main module
/// declares; `@host` lists the package host traits its manifest declares
/// (`module.host.package.marker`), and `@c-host` those it binds to a C
/// provider (`module.host.package.c-types`); `@helpers` selects functions the `wat`
/// view prints whole, by short runtime name or exact ordinary item path,
/// without following their calls, and `@helper` selects one item path
/// that holds spaces, as a method's does. A path matches whatever bounds
/// its generic parameters carry: `impl[T] List[T].any` names
/// `impl[T < Clone] List[T].any`. `@file` begins a virtual module;
/// subsequent lines belong to it until the next `@file`. Main defaults to
/// `main.hd`. `@repl: N` makes the case REPL input `N` of a session whose
/// earlier inputs each begin at `@input: K`, numbered 1 up, as `@file`
/// begins a module. The `tir` view checks the joined session; `wat`
/// builds the inputs in order and shows the final extension module.
/// `@fuel: N` gives the package `N` steps of fuel per item in the `tir`,
/// `diagnostics`, `spans`, `fixed`, `stdout`, `functions` and `tests` views.
/// `@main: PATH` names the file of the case's own text, `main.hd` by
/// default, for a case about package layout (`src/main.hd`); `@entry:
/// NAME` names an executable entry module (`src/NAME.hd`), as a manifest
/// does. `@filter: TEXT` keeps only the test cases whose names contain
/// `TEXT` in the `tests` view. `@package: NAME` names the root package as
/// its `hd.toml` does, `app` by default; `@single-file: true` builds it
/// as a single-file program. `@dependency: NAME` (a path dependency) or
/// `@dependency: NAME fetched` (one fetched for a version requirement)
/// begins a dependency package the root requires as `dep.NAME`, and
/// `KEY=NAME` requires a package named `NAME` as `dep.KEY`; the
/// `@file` modules after it, package-relative, are its files until the
/// next `@dependency`, so dependencies follow the root's own modules.
///
/// # Errors
/// Unknown directives/builds/views, `@dump` or `@build` after code,
/// duplicate modules, unsafe module paths, or missing dump directives.
pub fn parse(text: &str) -> Result<Case, String> {
    let mut dumps = Vec::new();
    let mut builds = Vec::new();
    let mut profile = None;
    let mut repl = None;
    let mut fuel = None;
    let mut main_path = None;
    let mut entries = Vec::new();
    let mut filter = None;
    let mut package = None;
    let mut single_file = false;
    let mut wasm_target = hd_driver::WasmTarget::Wasm32;
    let mut std_module = None;
    let mut deps: Vec<CaseDependency> = Vec::new();
    let mut dep_names = std::collections::BTreeSet::new();
    // The current dependency file, once `@file` follows `@dependency`.
    let mut dep_file: Option<String> = None;
    let mut inputs = 0u32;
    let mut helpers = Vec::new();
    let mut hosts = Vec::new();
    let mut c_hosts = Vec::new();
    let mut modules = BTreeMap::<String, String>::new();
    let mut current = "main.hd".to_owned();
    let mut declared = Vec::new();
    let mut header = true;
    for line in text.split_inclusive('\n') {
        let code = !line.trim().is_empty() && !line.trim_start().starts_with('#');
        header &= !code;
        if let Some(directive) = line.trim_start().strip_prefix("# @") {
            let (name, value) = directive
                .trim()
                .split_once(':')
                .ok_or("a directive needs `:`")?;
            let value = value.trim();
            if !header
                && matches!(
                    name,
                    "dump"
                        | "build"
                        | "profile"
                        | "host"
                        | "c-host"
                        | "helpers"
                        | "helper"
                        | "repl"
                        | "fuel"
                        | "main"
                        | "entry"
                        | "filter"
                        | "package"
                        | "single-file"
                        | "std-module"
                )
            {
                return Err(format!("`@{name}` after the header comments"));
            }
            match name {
                "dump" => {
                    for view in value.split_whitespace() {
                        if !matches!(
                            view,
                            "tokens"
                                | "tree"
                                | "tir"
                                | "own"
                                | "wat"
                                | "counts"
                                | "layout"
                                | "diagnostics"
                                | "fixed"
                                | "spans"
                                | "stdout"
                                | "functions"
                                | "tests"
                        ) {
                            return Err(format!("unknown dump `{view}`"));
                        }
                        if dumps.iter().any(|v| v == view) {
                            return Err(format!("duplicate dump `{view}`"));
                        }
                        dumps.push(view.to_owned());
                    }
                }
                "build" => {
                    if !builds.is_empty() {
                        return Err("a second `@build` line; write `|` between builds".to_owned());
                    }
                    for spec in value.split('|').map(str::trim) {
                        let build =
                            Build::parse(spec).ok_or_else(|| format!("unknown build `{spec}`"))?;
                        if builds.iter().any(|(_, b)| *b == build) {
                            return Err(format!("duplicate build `{spec}`"));
                        }
                        builds.push((spec.to_owned(), build));
                    }
                }
                "profile" => {
                    let module = hd_project::module_path("app", "main.hd");
                    profile = Some(
                        crate::profile_traits(value, &module)
                            .ok_or_else(|| format!("unknown profile `{value}`"))?,
                    );
                }
                "helpers" => helpers.extend(value.split_whitespace().map(str::to_owned)),
                // One item path that holds spaces, as a method's does.
                "helper" => helpers.push(value.to_owned()),
                "repl" => {
                    repl = Some(
                        value
                            .parse::<u32>()
                            .ok()
                            .filter(|n| *n > 1)
                            .ok_or_else(|| format!("invalid REPL input `{value}`"))?,
                    );
                }
                "fuel" => {
                    fuel = Some(
                        value
                            .parse::<u64>()
                            .map_err(|_| format!("invalid fuel `{value}`"))?,
                    );
                }
                "input" => {
                    let next = inputs + 1;
                    if repl.is_none_or(|n| next >= n) || value != next.to_string() {
                        return Err(format!(
                            "`@input: {value}` needs `@repl` after it and inputs numbered 1 up"
                        ));
                    }
                    inputs = next;
                    current = hd_project::repl_file(next);
                }
                "host" => hosts.extend(value.split_whitespace().map(str::to_owned)),
                "c-host" => c_hosts.extend(value.split_whitespace().map(str::to_owned)),
                "main" => {
                    if !module_path_ok(value) {
                        return Err(format!("invalid module path `{value}`"));
                    }
                    main_path = Some(value.to_owned());
                }
                "std-module" => {
                    if !module_path_ok(value) {
                        return Err(format!("invalid std module path `{value}`"));
                    }
                    std_module = Some(value.to_owned());
                }
                "entry" => entries.extend(value.split_whitespace().map(str::to_owned)),
                "filter" => filter = Some(value.to_owned()),
                "package" => {
                    if value.is_empty() || value.contains(char::is_whitespace) {
                        return Err(format!("invalid package name `{value}`"));
                    }
                    package = Some(value.to_owned());
                }
                "target" => {
                    wasm_target = hd_driver::WasmTarget::parse(value)
                        .ok_or_else(|| format!("`@target: {value}`; write `wasm32` or `wasm64`"))?;
                }
                "single-file" => {
                    if value != "true" {
                        return Err(format!("`@single-file: {value}`; write `true`"));
                    }
                    single_file = true;
                }
                "dependency" => {
                    let (dep, fetched) = match value.split_whitespace().collect::<Vec<_>>()[..] {
                        [dep] => (dep, false),
                        [dep, "fetched"] => (dep, true),
                        _ => ("", false),
                    };
                    let (dep, manifest) = dep.split_once('=').unwrap_or((dep, dep));
                    if dep.is_empty() || manifest.is_empty() {
                        return Err(format!(
                            "`@dependency: {value}`; write `[KEY=]NAME`, then `fetched` for a fetched package"
                        ));
                    }
                    if deps.last().is_some_and(|d| d.files.is_empty()) {
                        return Err("a `@dependency` with no `@file`".to_owned());
                    }
                    if !dep_names.insert(dep) {
                        return Err(format!("duplicate dependency `{dep}`"));
                    }
                    let index = u16::try_from(deps.len() + 1)
                        .map_err(|_| "more dependencies than a build holds".to_owned())?;
                    deps.push(CaseDependency {
                        key: dep.to_owned(),
                        name: manifest.to_owned(),
                        fetched,
                        index,
                        sources: hd_project::MemorySources::default(),
                        files: BTreeMap::new(),
                    });
                    dep_file = None;
                }
                "file" if let Some(dep) = deps.last_mut() => {
                    if !module_path_ok(value) {
                        return Err(format!("invalid module path `{value}`"));
                    }
                    if dep.files.insert(value.to_owned(), String::new()).is_some() {
                        return Err(format!("duplicate module `{value}` in `{}`", dep.name));
                    }
                    dep_file = Some(value.to_owned());
                }
                "file" => {
                    if !module_path_ok(value) {
                        return Err(format!("invalid module path `{value}`"));
                    }
                    if declared.iter().any(|n| n == value)
                        || modules.get(value).is_some_and(|t| {
                            t.lines()
                                .any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                        })
                    {
                        return Err(format!("duplicate module `{value}`"));
                    }
                    declared.push(value.to_owned());
                    value.clone_into(&mut current);
                }
                _ => return Err(format!("unknown directive `@{name}`")),
            }
            // Keep line numbers in the implicit main source; directives
            // remain ordinary comments, never compiler input flags.
            if current == "main.hd" && deps.is_empty() {
                modules.entry(current.clone()).or_default().push_str(line);
            }
        } else if let Some(dep) = deps.last_mut() {
            match dep_file.as_ref().and_then(|file| dep.files.get_mut(file)) {
                Some(text) => text.push_str(line),
                None if code => {
                    return Err(format!(
                        "code in dependency `{}` before its first `@file`",
                        dep.name
                    ));
                }
                None => {}
            }
        } else {
            modules.entry(current.clone()).or_default().push_str(line);
        }
    }
    if deps.last().is_some_and(|d| d.files.is_empty()) {
        return Err("a `@dependency` with no `@file`".to_owned());
    }
    for dep in &mut deps {
        for (name, text) in &dep.files {
            dep.sources.insert(name, text);
        }
    }
    if dumps.is_empty() {
        return Err("no `# @dump:` directive".to_owned());
    }
    if repl.is_some()
        && dumps
            .iter()
            .any(|dump| !matches!(dump.as_str(), "tir" | "wat"))
    {
        return Err("a REPL session case shows only `tir` and `wat` views".to_owned());
    }
    let main = modules.remove("main.hd").ok_or("no main.hd module")?;
    let mut program = Program::new(&main)?;
    program.files = modules.into_iter().collect();
    program.profile = profile;
    program.helpers = helpers;
    program.hosts = hosts;
    program.c_hosts = c_hosts;
    program.repl = repl;
    program.fuel = fuel;
    if (main_path.is_some()
        || !entries.is_empty()
        || package.is_some()
        || single_file
        || !deps.is_empty())
        && (repl.is_some()
            || program.profile.is_some()
            || dumps.iter().any(|d| {
                !matches!(
                    d.as_str(),
                    "diagnostics" | "fixed" | "spans" | "stdout" | "functions" | "tests"
                )
            }))
    {
        return Err(
            "an `@main`, `@entry`, `@package`, `@single-file` or `@dependency` case shows only the `diagnostics`, `fixed`, `spans`, `stdout`, `functions` and `tests` views, with no profile or REPL"
                .to_owned(),
        );
    }
    if main_path
        .as_ref()
        .is_some_and(|main| program.files.iter().any(|(name, _)| name == main))
    {
        return Err("`@main` names a module the case also declares with `@file`".to_owned());
    }
    program.main = main_path;
    program.entries = entries;
    program.package = package;
    program.single_file = single_file;
    program.wasm_target = wasm_target;
    program.deps = deps;
    if filter.is_some() && dumps.iter().any(|d| d != "tests") {
        return Err("a `@filter` case shows only the `tests` view".to_owned());
    }
    program.filter = filter;
    if fuel.is_some()
        && (repl.is_some()
            || dumps.iter().any(|d| {
                !matches!(
                    d.as_str(),
                    "tir" | "diagnostics" | "fixed" | "spans" | "stdout" | "functions" | "tests"
                )
            }))
    {
        return Err(
            "a `@fuel` case shows only the `tir`, `diagnostics`, `fixed`, `spans`, `stdout`, `functions` and `tests` views of a package"
                .to_owned(),
        );
    }
    if let Some(path) = &std_module {
        if builds.is_empty()
            || !builds.iter().all(|(_, b)| b.std)
            || dumps.iter().any(|d| d != "diagnostics")
        {
            return Err("`@std-module` requires only std diagnostic builds".to_owned());
        }
        let std = crate::std_sources();
        for file in
            std::iter::once(path.as_str()).chain(program.files.iter().map(|(p, _)| p.as_str()))
        {
            if hd_project::SourceSet::read(&std, file).is_none() {
                return Err(format!("no std module `{file}`"));
            }
        }
    }
    program.std_module = std_module;
    // A `std` build checks the case as std's `rt_tests/stage_case.hd`;
    // the `fixed` view applies its edits to the case's own file names.
    if builds.iter().any(|(_, b)| b.std) && dumps.iter().any(|d| d == "fixed") {
        return Err("a `std` build shows no `fixed` view".to_owned());
    }
    if builds.is_empty() {
        builds.push(("dev".to_owned(), Build::default()));
    }
    Ok(Case {
        program,
        dumps,
        builds,
    })
}

/// Whether `value` is a relative `.hd` path inside the case's package.
fn module_path_ok(value: &str) -> bool {
    let path = Path::new(value);
    !value.is_empty()
        && !value.contains('\\')
        && path.extension().is_some_and(|e| e == "hd")
        && path.components().all(|c| matches!(c, Component::Normal(_)))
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

/// The subject's byte span in a case's code, `None` when it has no marker.
fn subject(code: &str) -> Result<Option<(usize, usize)>, String> {
    // Each line's byte start and text, newline excluded.
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        lines.push((at, line.trim_end_matches(['\n', '\r'])));
        at += line.len();
    }
    let indent = |l: &str| l.len() - l.trim_start().len();
    let is_code = |l: &str| !l.trim().is_empty() && !l.trim_start().starts_with('#');
    for (k, (_, line)) in lines.iter().enumerate() {
        let t = line.trim_start();
        if let Some(carets) = t.strip_prefix('#')
            && carets.trim_start().starts_with('^')
            && carets.trim().chars().all(|c| c == '^')
        {
            let hash = indent(line);
            let first = if carets.starts_with('^') {
                hash
            } else {
                hash + 1 + (carets.len() - carets.trim_start().len())
            };
            let last = hash + 1 + carets.trim_end().len();
            let (start, above) = lines[..k]
                .iter()
                .rev()
                .find(|(_, l)| is_code(l))
                .copied()
                .ok_or("a caret line with no code above it")?;
            // Carets past the end of the line stop at it.
            return Ok(Some((
                start + first.min(above.len()),
                start + last.min(above.len()),
            )));
        }
        if t == "# subject" {
            let mut rest = lines[k + 1..].iter().filter(|(_, l)| is_code(l));
            let (start, first) = *rest.next().ok_or("`# subject` with no code after it")?;
            let depth = indent(first);
            let mut end = start + first.len();
            for (s, l) in rest {
                // An `else` at the subject's own depth continues it.
                let continues = l.trim_start().starts_with("else");
                if indent(l) < depth || (indent(l) == depth && !continues) {
                    break;
                }
                end = s + l.len();
            }
            return Ok(Some((start + depth, end)));
        }
    }
    Ok(None)
}

/// View `name` (`tokens` or `lexed`) of the whole of `text`, flat: the
/// text a ported syntax stage prints for a file (`selfhost/`, #3388), so
/// the equivalence harness compares it with the stage view's own
/// rendering. `None` for any other view.
#[must_use]
pub fn whole_view(name: &str, text: &str) -> Option<String> {
    let program = Program::whole(text);
    match name {
        "tokens" => Some(tokens(&program)),
        "lexed" => Some(lexed(text)),
        _ => None,
    }
}

/// The lexed view of a whole file, for the self-host harness (#3388):
/// every column of the lexer's `TokenBuf` but the run's symbols, and
/// every diagnostic with its fixes, one record per line. The self-hosted
/// lexer hands these columns to the driver (#3389), so each is compared.
#[must_use]
pub fn lexed(text: &str) -> String {
    let lexed = crate::lex(text.as_bytes());
    let t = &lexed.tokens;
    let mut out = String::new();
    for k in 0..t.len() {
        let _ = writeln!(out, "token {} {} {}", t.kind[k] as u8, t.start[k], t.end[k]);
    }
    for l in 0..t.line_start.len() {
        let _ = writeln!(
            out,
            "line {} {} {} {}",
            t.line_start[l],
            t.line_tok[l].raw(),
            t.line_indent[l],
            t.line_flags[l].0
        );
    }
    for word in &t.line_first {
        let _ = writeln!(out, "first {word}");
    }
    for c in 0..t.com_start.len() {
        let _ = writeln!(
            out,
            "comment {} {} {}",
            t.com_start[c], t.com_end[c], t.com_kind[c] as u8
        );
    }
    for r in &t.resync {
        let _ = writeln!(out, "resync {r}");
    }
    for d in &lexed.diagnostics {
        let _ = writeln!(
            out,
            "diagnostic {} {} {} {}",
            d.code.as_str(),
            d.primary.lo,
            d.primary.hi,
            d.message
        );
        for f in &d.fixes {
            let safety = match f.safety {
                hd_diag::FixSafety::Exact => "exact",
                hd_diag::FixSafety::Suggestion => "suggestion",
            };
            let _ = writeln!(out, "fix {safety} {}", f.message);
            for (span, edit) in &f.edits {
                let _ = writeln!(out, "edit {} {} {edit}", span.lo, span.hi);
            }
        }
    }
    out
}

/// The tokens view: each token inside the subject, its kind and text.
#[must_use]
pub fn tokens(p: &Program) -> String {
    let lexed = crate::lex(p.text.as_bytes());
    let t = &lexed.tokens;
    let mut out = Dump::new(p);
    for k in 0..t.kind.len() {
        let (lo, hi) = (t.start[k] as usize, t.end[k] as usize);
        if p.inside(lo, hi) {
            out.at(lo);
            let _ = writeln!(out, "{:?} {}", t.kind[k], &p.text[lo..hi]);
        }
    }
    out.finish()
}

/// The deepest level [`tree`] indents.
const INDENT_LEVELS: usize = 64;

/// The tree view: the outline of each largest syntax node inside the
/// subject, one node per line, indented by depth, with its own tokens.
/// Past [`INDENT_LEVELS`] a line starts with `@DEPTH` instead, so the view
/// is O(nodes): indenting a chain of n nested nodes would take n² bytes,
/// 200 MB at the grammar's nesting limit.
#[must_use]
pub fn tree(p: &Program) -> String {
    fn span(node: hd_syntax::NodeRef<'_>, parsed: &hd_syntax::Parse) -> Option<(usize, usize)> {
        let (lo, hi) = parsed.tree.span_tokens(node.index());
        let (lo, hi) = (lo.get()?, hi.get()?);
        Some((
            parsed.tokens.start[lo.idx()] as usize,
            parsed.tokens.end[hi.idx()] as usize,
        ))
    }
    fn walk(
        node: hd_syntax::NodeRef<'_>,
        depth: usize,
        parsed: &hd_syntax::Parse,
        p: &Program,
        out: &mut Dump<'_>,
    ) {
        let own = span(node, parsed);
        let inside = own.is_some_and(|(lo, hi)| p.inside(lo, hi));
        // A node with one child of its own span, or one outside the
        // subject, shows only what is under it.
        let mut children = node.children();
        let only = match (children.next(), children.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        };
        if !inside
            || only.is_some_and(|c| span(c, parsed) == own && node.direct_tokens().next().is_none())
        {
            for child in node.children() {
                walk(child, depth, parsed, p, out);
            }
            return;
        }
        out.at(own.expect("inside span").0);
        let own: Vec<&str> = node
            .direct_tokens()
            .map(|t| parsed.tokens.text(t, &p.text))
            .collect();
        if depth > INDENT_LEVELS {
            let _ = write!(out, "@{depth} {:?}", node.kind());
        } else {
            let _ = write!(out, "{}{:?}", "  ".repeat(depth), node.kind());
        }
        if !own.is_empty() {
            let _ = write!(out, " {}", own.join(" ").replace('\n', "\\n"));
        }
        out.push_str("\n");
        for child in node.children() {
            walk(child, depth + 1, parsed, p, out);
        }
    }
    let parsed = crate::parse(p.text.as_bytes());
    let mut out = Dump::new(p);
    if !parsed.tree.is_empty() {
        walk(parsed.tree.root(), 0, &parsed, p, &mut out);
    }
    for d in &parsed.diagnostics {
        let line = parsed.tokens.line_of(d.primary.lo);
        out.at(d.primary.lo as usize);
        let _ = writeln!(out, "diagnostic line {}: {}", line + 1, d.code.as_str());
    }
    out.finish()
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
        requires: p.deps.iter().map(|d| (d.key.clone(), d.index)).collect(),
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
            if let Some(original) = hd_project::SourceSet::read(&std, path) {
                let mut text = String::with_capacity(added.len() + 1 + original.len());
                text.push_str(added);
                text.push('\n');
                text.push_str(&crate::demote_module_doc(&String::from_utf8_lossy(
                    &original,
                )));
                std.insert(path, &text);
            }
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

/// Whether a view's output records a run that overran the host's limit.
fn timed_out(shown: &str) -> bool {
    shown
        .lines()
        .any(|line| line.starts_with(&format!("host failed: {}", node_host::TIMED_OUT)))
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
/// view this harness does not know.
#[must_use]
pub fn view(name: &str, build: Build, p: &Program) -> Option<String> {
    Some(match name {
        "layout" => layout::view(p, build),
        "counts" => counts::view(p, build),
        "tokens" => tokens(p),
        "tree" => tree(p),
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Build {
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

    /// The build of a view header's options, comma-separated in any
    /// order; `None` for an option this harness does not know.
    #[must_use]
    pub fn parse(opts: &str) -> Option<Build> {
        let mut build = Build::default();
        for opt in opts.split([',', ' ']).filter(|s| !s.is_empty()) {
            match opt {
                "v8" => build.target = hd_driver::EngineTarget::V8,
                "wasmtime" => build.target = hd_driver::EngineTarget::Wasmtime,
                "browser" => build.target = hd_driver::EngineTarget::Browser,
                "dev" => build.release = false,
                "release" => build.release = true,
                "std" => build.std = true,
                "program" => build.program = true,
                "checked" => build.checked = true,
                "tests" => build.tests = true,
                _ => return None,
            }
        }
        Some(build)
    }
}

/// A line diff of `expected` against `actual`: `-` for an expected line
/// that is missing, `+` for an actual line that was not expected, two
/// spaces for a kept line.
#[must_use]
pub fn diff(expected: &str, actual: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (expected.lines().collect(), actual.lines().collect());
    // Longest common subsequence, by suffix lengths.
    let mut l = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            l[i][j] = if a[i] == b[j] {
                l[i + 1][j + 1] + 1
            } else {
                l[i + 1][j].max(l[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, String::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            let _ = writeln!(out, "  {}", a[i]);
            i += 1;
            j += 1;
        } else if j < b.len() && (i == a.len() || l[i][j + 1] > l[i + 1][j]) {
            let _ = writeln!(out, "+ {}", b[j]);
            j += 1;
        } else {
            let _ = writeln!(out, "- {}", a[i]);
            i += 1;
        }
    }
    // Only the changed lines and two kept lines around each.
    let lines: Vec<&str> = out.lines().collect();
    let changed: Vec<bool> = lines.iter().map(|l| !l.starts_with("  ")).collect();
    let near = |k: usize| {
        (k.saturating_sub(2)..=(k + 2).min(lines.len().saturating_sub(1))).any(|m| changed[m])
    };
    let mut short = String::new();
    let mut gap = false;
    for (k, line) in lines.iter().enumerate() {
        if near(k) {
            if gap {
                short.push_str("  ...\n");
                gap = false;
            }
            short.push_str(line);
            short.push('\n');
        } else {
            gap = true;
        }
    }
    if gap {
        short.push_str("  ...\n");
    }
    short
}

/// What a crate's stage tests dump for a dump name, a build and a program.
pub type Views<'a> = dyn Fn(&str, Build, &Program) -> Option<String> + Sync + 'a;

/// Runs every `.hd` case recursively under `dir`, comparing each dump
/// with its mirrored baseline. `HD_BLESS=1` writes only baselines.
/// `HD_STAGE_ONLY` runs only the cases whose path under `dir` starts with
/// one of its comma-separated prefixes (`own/` or `own/a-case.hd`), as
/// `HD_CONFORMANCE_ONLY` does for conformance.
///
/// # Panics
/// Invalid cases, missing baselines, view differences, an empty directory,
/// or an `HD_STAGE_ONLY` that selects no case.
pub fn run_dir(dir: &Path, views: &Views<'_>) {
    let bless = std::env::var_os("HD_BLESS").as_deref() == Some(std::ffi::OsStr::new("1"));
    let only = std::env::var("HD_STAGE_ONLY").ok();
    let only: Option<Vec<&str>> = only
        .as_deref()
        .map(|only| only.split(',').filter(|part| !part.is_empty()).collect());
    run_cases(dir, views, bless, only.as_deref());
}

fn run_cases(dir: &Path, views: &Views<'_>, bless: bool, only: Option<&[&str]>) {
    fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
        let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        for entry in entries {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                collect(&path, files);
            } else if path.extension().is_some_and(|e| e == "hd") {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    collect(dir, &mut files);
    files.sort_stable();
    assert!(!files.is_empty(), "no `.hd` cases in {}", dir.display());
    // One pass over the case list: each kept path matches a prefix. The
    // slash form is the one cases.tsv and the HD_CONFORMANCE_ONLY names use.
    if let Some(only) = only {
        files.retain(|path| {
            let rel = path.strip_prefix(dir).unwrap_or(path);
            let rel = rel
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            only.iter().any(|prefix| rel.starts_with(prefix))
        });
        assert!(
            !files.is_empty(),
            "HD_STAGE_ONLY={} selects no case under {}",
            only.join(","),
            dir.display()
        );
    }
    let baseline_root = dir.parent().expect("tests directory").join("baselines");
    // Cases run on a pool of threads; results merge in file order, so the
    // failures read as a sequential run's.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<CaseResult>>> =
        files.iter().map(|_| std::sync::Mutex::new(None)).collect();
    // `HD_TEST_JOBS` caps the pool, as it does for conformance: the machine is
    // shared, and `RUST_TEST_THREADS` limits only libtest's own threads.
    let workers = std::env::var("HD_TEST_JOBS")
        .ok()
        .and_then(|jobs| jobs.parse::<usize>().ok())
        .filter(|&jobs| jobs >= 1)
        .or_else(|| {
            std::thread::available_parallelism()
                .ok()
                .map(std::num::NonZero::get)
        })
        .unwrap_or(4)
        .min(files.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    let result = run_case(dir, &baseline_root, path, views, bless);
                    *slots[i].lock().expect("case slot") = Some(result);
                }
            });
        }
    });
    let mut expected_baselines = std::collections::BTreeSet::new();
    let mut failures = Vec::new();
    for slot in slots {
        let result = slot.into_inner().expect("case slot").expect("case ran");
        expected_baselines.extend(result.baselines);
        failures.extend(result.failures);
    }
    // A baseline whose case or dump is gone: blessing deletes it. A run
    // that `HD_STAGE_ONLY` narrows sees only its own cases' baselines, so it
    // never judges, or deletes, the rest.
    let mut stack = if only.is_some() {
        Vec::new()
    } else {
        vec![baseline_root]
    };
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if !expected_baselines.contains(&path) {
                if bless {
                    std::fs::remove_file(&path)
                        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                } else {
                    failures.push(format!(
                        "{} has no case or dump; rerun with HD_BLESS=1 to delete it",
                        path.display()
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// One case's baselines, and the failures its dumps report.
struct CaseResult {
    baselines: Vec<PathBuf>,
    failures: Vec<String>,
}

fn run_case(
    dir: &Path,
    baseline_root: &Path,
    path: &Path,
    views: &Views<'_>,
    bless: bool,
) -> CaseResult {
    let mut baselines = Vec::new();
    let mut failures = Vec::new();
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let case = match parse(&text) {
        Ok(case) => case,
        Err(error) => {
            failures.push(format!("{}: {error}", path.display()));
            return CaseResult {
                baselines,
                failures,
            };
        }
    };
    let relative = path.strip_prefix(dir).expect("case under root");
    'dumps: for dump in &case.dumps {
        // One build shows its view alone; several each show theirs under
        // a header that names the build.
        let mut output = Some(String::new());
        for (spec, build) in &case.builds {
            // A view that panics fails its case, by name, and the run goes on.
            let shown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                views(dump, *build, &case.program)
            }));
            let shown = match shown {
                Ok(shown) => shown,
                Err(panic) => {
                    let what = (panic.downcast_ref::<String>().map(String::as_str))
                        .or_else(|| panic.downcast_ref::<&str>().copied())
                        .unwrap_or("a panic");
                    failures.push(format!("{} `{dump}` at {spec}: {what}", path.display()));
                    // Its baseline stays, even when blessing.
                    baselines.push(baseline_root.join(relative).with_extension(dump));
                    continue 'dumps;
                }
            };
            let (Some(out), Some(shown)) = (&mut output, shown) else {
                output = None;
                break;
            };
            // A program that ran past the host's limit hangs or is too
            // slow for a stage case: either is a failure, never a
            // baseline, so a hang cannot be blessed as the expected run
            // (#3152). Its baseline stays, even when blessing.
            if timed_out(&shown) {
                failures.push(format!(
                    "{} `{dump}` at {spec}: the program did not end within the host's limit",
                    path.display()
                ));
                baselines.push(baseline_root.join(relative).with_extension(dump));
                continue 'dumps;
            }
            if case.builds.len() > 1 {
                let _ = writeln!(out, "== @build: {spec}");
            }
            out.push_str(&shown);
        }
        let Some(output) = output else {
            failures.push(format!("{}: unknown dump `{dump}`", path.display()));
            continue;
        };
        let prefix = if dump == "wat" { ";;" } else { "#" };
        let actual = format!(
            "{prefix} Generated by HD_BLESS=1 from {}; do not edit.\n{output}",
            relative.to_string_lossy().replace('\\', "/")
        );
        let baseline = baseline_root.join(relative).with_extension(dump);
        baselines.push(baseline.clone());
        if bless {
            std::fs::create_dir_all(baseline.parent().expect("baseline directory"))
                .expect("create baseline directory");
            std::fs::write(&baseline, actual)
                .unwrap_or_else(|e| panic!("{}: {e}", baseline.display()));
        } else {
            match std::fs::read_to_string(&baseline) {
                Ok(expected) if expected == actual => {}
                Ok(expected) => failures.push(format!(
                    "{} differs; rerun with HD_BLESS=1 to accept:\n{}",
                    baseline.display(),
                    diff(&expected, &actual)
                )),
                Err(error) => failures.push(format!(
                    "{}: {error}; rerun with HD_BLESS=1 to create this baseline",
                    baseline.display()
                )),
            }
        }
    }
    inspection::forget();
    CaseResult {
        baselines,
        failures,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Build, Program, diff, functions, node_host, parse, program_wasm, shown_run, timed_out,
        tokens, without_cycle_report_in_json,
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
    fn headers_select_dumps_builds_and_modules() {
        let case = parse("# @dump: tir wat\n# @build: wasmtime release\n# @file: main.hd\nfn one() -> i32: +1\n# @file: other.hd\npub fn two() -> i32: +2\n").expect("case");
        assert_eq!(case.dumps, ["tir", "wat"]);
        assert_eq!(
            case.builds,
            [(
                "wasmtime release".to_owned(),
                Build::parse("wasmtime release").unwrap()
            )]
        );
        assert!(case.program.text.contains("fn one"));
        assert!(!case.program.text.contains("fn two"));
        assert_eq!(case.program.files[0].0, "other.hd");
        let case =
            parse("# @dump: stdout\n# @package: acme-shop\n# @single-file: true\n").expect("case");
        assert_eq!(case.program.package_name(), "acme-shop");
        assert!(case.program.single_file);
        let case = parse(
            "# @dump: stdout\nuse dep.money\n# @dependency: money fetched\n# lib\n# @file: src/lib.hd\npub fn one() -> i32: 1\n# @file: src/two.hd\npub fn two() -> i32: 2\n# @dependency: cash=money\n# @file: src/lib.hd\npub fn three() -> i32: 3\n",
        )
        .expect("case");
        assert_eq!(case.program.text, "# @dump: stdout\nuse dep.money\n");
        assert!(case.program.files.is_empty());
        let deps: Vec<_> = case
            .program
            .deps
            .iter()
            .map(|d| {
                (
                    d.key.as_str(),
                    d.name.as_str(),
                    d.fetched,
                    d.index,
                    d.files.len(),
                )
            })
            .collect();
        assert_eq!(
            deps,
            [
                ("money", "money", true, 1, 2),
                ("cash", "money", false, 2, 1)
            ]
        );
        assert!(case.program.deps[0].files["src/two.hd"].contains("fn two"));
        assert!(format!("{:?}", case.program.deps[1]).contains("fn three"));
        // A build's package index is a `u16`, and the root is 0.
        let many = |n: usize| {
            let mut text = "# @dump: stdout\n".to_owned();
            for i in 0..n {
                let _ = std::fmt::Write::write_fmt(
                    &mut text,
                    format_args!("# @dependency: d{i}\n# @file: a.hd\n"),
                );
            }
            parse(&text)
        };
        let fits = many(usize::from(u16::MAX)).map(|case| case.program.deps.len());
        assert_eq!(fits, Ok(65535));
        assert_eq!(
            many(usize::from(u16::MAX) + 1).err().as_deref(),
            Some("more dependencies than a build holds")
        );
        let case = parse("# @dump: stdout\n# @build: dev | release checked\n").expect("case");
        assert_eq!(
            case.builds,
            [
                ("dev".to_owned(), Build::default()),
                (
                    "release checked".to_owned(),
                    Build::parse("release,checked").unwrap()
                )
            ]
        );
        for bad in [
            "# @dump: typo\n",
            "# @dump: tir tir\n",
            "# @dump: tir\n# @build: fast\n",
            "# @dump: tir\n# @file: ../escape.hd\n",
            "# @dump: tir\n# @file: /absolute.hd\n",
            "# @dump: tir\n# @file: other.hd\nx := 1\n# @file: other.hd\n",
            "# @dunp: tir\n",
            "# @dump: tir\nx := 1\n# @dump: wat\n",
            "# @dump: tir\nx := 1\n# @build: release\n",
            "# @dump: tir\n# @build: dev | fast\n",
            "# @dump: tir\n# @build: dev | v8 dev\n",
            "# @dump: tir\n# @build: dev\n# @build: release\n",
            "# @dump: tests\nx := 1\n# @filter: name\n",
            "# @dump: tests diagnostics\n# @filter: name\n",
            "# @dump: diagnostics fixed\n# @build: std\n",
            "# @dump: stdout\n# @package:\n",
            "# @dump: stdout\n# @package: two words\n",
            "# @dump: stdout\n# @single-file: yes\n",
            "# @dump: tir\n# @package: acme-shop\n",
            "# @dump: wat\n# @single-file: true\n",
            "# @dump: stdout\n# @profile: tick\n# @package: acme-shop\n",
            "# @dump: stdout\nx := 1\n# @package: acme-shop\n",
            "# @dump: stdout\n# @dependency: money cached\n# @file: src/lib.hd\n",
            "# @dump: stdout\n# @dependency: money\n",
            "# @dump: stdout\n# @dependency: =money\n# @file: a.hd\n",
            "# @dump: stdout\n# @dependency: euro=\n# @file: a.hd\n",
            "# @dump: stdout\n# @dependency: money\n# @dependency: cash\n# @file: a.hd\n",
            "# @dump: stdout\n# @dependency: money\n# @file: a.hd\n# @dependency: money\n# @file: b.hd\n",
            "# @dump: stdout\n# @dependency: money\nx := 1\n# @file: a.hd\n",
            "# @dump: stdout\n# @dependency: money\n# @file: a.hd\n# @file: a.hd\n",
            "# @dump: stdout\n# @dependency: money\n# @file: ../a.hd\n",
            "# @dump: tir\n# @dependency: money\n# @file: a.hd\n",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn markers_select_subjects_and_no_marker_selects_the_whole_file() {
        let p = Program::new("fn f(p: P) -> i32:\n    p.x + 1\n    #^^\n").unwrap();
        assert_eq!(p.subject_text(), "p.x");
        let p = Program::new(
            "fn f() -> i32:\n    # subject\n    if true:\n        1\n    else:\n        2\n",
        )
        .unwrap();
        assert_eq!(
            p.subject_text(),
            "if true:\n        1\n    else:\n        2"
        );
        let p = Program::new("x := 1\ny := x + 2\n").unwrap();
        assert_eq!(p.subject_text(), p.text);
        let p = Program::new("y := x + 2\n#    ^^^^^\n").unwrap();
        assert_eq!(p.subject_text(), "x + 2");
    }

    #[test]
    fn whole_file_output_interleaves_both_source_lines() {
        let p = Program::new("x := 1\ny := 2\n").unwrap();
        let text = tokens(&p);
        assert!(text.starts_with("x := 1\n> Ident x\n"), "{text}");
        assert!(text.contains("y := 2\n> Ident y\n"), "{text}");
        let p = Program::new("x := 1\n#^^^^^\n").unwrap();
        assert!(!tokens(&p).contains("> "));
    }

    #[test]
    fn a_diff_marks_missing_and_new_lines() {
        assert_eq!(diff("a\nb\nc\n", "a\nc\nd\n"), "  a\n- b\n  c\n+ d\n");
    }
    #[test]
    fn a_run_past_the_host_limit_is_never_a_baseline() {
        let ran = format!(
            "== @build: dev\nhost failed: {} 60s\n",
            node_host::TIMED_OUT
        );
        assert!(timed_out(&ran));
        assert!(!timed_out(
            "exit: 0\n-- stdout\nthe run did not end within reason\n"
        ));
        assert!(!timed_out("host failed: node host crashed\n"));
    }

    #[test]
    fn blessing_changes_only_baselines_and_normal_runs_require_them() {
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(format!("hd-stage-bless-{}", std::process::id()));
        let _cleanup = Cleanup(root.clone());
        let cases = root.join("cases/topic");
        std::fs::create_dir_all(&cases).unwrap();
        let input = "# @dump: tokens tree wat\nx := 1\n";
        let source = cases.join("one.hd");
        std::fs::write(&source, input).unwrap();
        let dir = root.join("cases");
        let fake = |name: &str, _: Build, _: &Program| Some(format!("{name} output\n"));
        assert!(std::panic::catch_unwind(|| super::run_cases(&dir, &fake, false, None)).is_err());
        super::run_cases(&dir, &fake, true, None);
        assert!(
            std::fs::read_to_string(root.join("baselines/topic/one.wat"))
                .unwrap()
                .starts_with(";; Generated by HD_BLESS=1")
        );
        let baseline = root.join("baselines/topic/one.tokens");
        let first = std::fs::read(&baseline).unwrap();
        assert!(first.starts_with(b"# Generated by HD_BLESS=1"));
        super::run_cases(&dir, &fake, false, None);
        super::run_cases(&dir, &fake, true, None);
        assert_eq!(std::fs::read(&baseline).unwrap(), first);
        assert_eq!(std::fs::read_to_string(&source).unwrap(), input);
        std::fs::write(&baseline, "stale\n").unwrap();
        assert!(std::panic::catch_unwind(|| super::run_cases(&dir, &fake, false, None)).is_err());
        super::run_cases(&dir, &fake, true, None);
        let orphan = root.join("baselines/topic/gone.tokens");
        std::fs::write(&orphan, "orphan\n").unwrap();
        assert!(std::panic::catch_unwind(|| super::run_cases(&dir, &fake, false, None)).is_err());
        super::run_cases(&dir, &fake, true, None);
        assert!(!orphan.exists());
    }

    #[test]
    fn a_stage_filter_runs_and_blesses_only_its_cases() {
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(format!("hd-stage-only-{}", std::process::id()));
        let _cleanup = Cleanup(root.clone());
        for topic in ["kept", "other"] {
            std::fs::create_dir_all(root.join("cases").join(topic)).unwrap();
            std::fs::write(
                root.join("cases").join(topic).join("one.hd"),
                include_str!("stages/programs/one_token_dump.hd"),
            )
            .unwrap();
        }
        let dir = root.join("cases");
        let fake = |name: &str, _: Build, _: &Program| Some(format!("{name} output\n"));
        super::run_cases(&dir, &fake, true, None);
        // Another topic's stale baseline and an orphan: a filtered run
        // neither reports them nor, when blessing, rewrites or deletes them.
        let other = root.join("baselines/other/one.tokens");
        std::fs::write(&other, "stale\n").unwrap();
        let orphan = root.join("baselines/other/gone.tokens");
        std::fs::write(&orphan, "orphan\n").unwrap();
        super::run_cases(&dir, &fake, false, Some(&["kept/"]));
        super::run_cases(&dir, &fake, true, Some(&["kept/one.hd"]));
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "stale\n");
        assert!(orphan.exists());
        // The unfiltered run still judges both.
        assert!(std::panic::catch_unwind(|| super::run_cases(&dir, &fake, false, None)).is_err());
        // A filter that selects nothing fails rather than passing empty.
        assert!(
            std::panic::catch_unwind(|| super::run_cases(&dir, &fake, false, Some(&["missing/"])))
                .is_err()
        );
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
        // The run reports the case and goes on to the next.
        let root = std::env::temp_dir().join(format!("hd-stage-helper-{}", std::process::id()));
        std::fs::create_dir_all(root.join("cases")).unwrap();
        let text = include_str!("stages/programs/misspelt_helper.hd");
        std::fs::write(root.join("cases/a.hd"), text).unwrap();
        std::fs::write(root.join("cases/b.hd"), text).unwrap();
        let panics = |_: &str, _: Build, _: &Program| -> Option<String> { panic!("a view failed") };
        let run = std::panic::catch_unwind(|| {
            super::run_cases(&root.join("cases"), &panics, false, None);
        });
        let _ = std::fs::remove_dir_all(&root);
        let report = run.expect_err("both cases fail");
        let report = report.downcast_ref::<String>().expect("message");
        assert!(report.contains("a.hd `wat` at "), "{report}");
        assert!(report.contains("b.hd `wat` at "), "{report}");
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
