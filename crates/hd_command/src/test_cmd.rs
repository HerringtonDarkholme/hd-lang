//! The compiler's and the engines' half of `hd test`
//! (`docs/compiler/engines-and-test-runner.md` §19): what the program `hd`
//! asks for while its driver and engines are in Rust. One job loads what the
//! command line names, one builds a package's test programs, and one runs
//! the cases that the program chose, whose results [`tested`] gives as they
//! end, in the order the workers finish in. Which cases run, their judgement,
//! the report, the records of `--affected` and the snapshot updates are
//! `selfhost/src/command/test.hd`'s; `test_jobs.hd` there says what each job
//! holds.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_driver::{Executor, Goal, Host, TestCase};
use hd_project::{Grant, SourceSet as _};
use hd_stages::examples::{DocTest, Line, Wants};

use crate::affected;
use crate::caps::CapFlag;
use crate::engine::{
    CaseRun, EngineKind, HostCase, ProgramLimits, Snapshot, TestEnv, TestPrograms, TestSession,
};
use crate::report::{self, Diag, Reporter};
use crate::{Wall, disk};

/// How the test programs of a command are built and run.
struct Options {
    /// `--filter PATTERN`, which a build also reads: a program without a
    /// selected case is not built.
    filter: Option<String>,
    jobs: usize,
    engine: EngineKind,
    release: bool,
    /// FILE as the command line wrote it.
    file: Option<PathBuf>,
}

/// One package that `hd test` tests.
struct Unit {
    root: PathBuf,
    /// FILE, as discovery lists it.
    file: Option<String>,
    /// In workspace mode, the member's directory below the workspace root.
    member: Option<String>,
    /// Whether FILE is a single-file program (`FileIn::alone`), whose root
    /// is its directory.
    alone: bool,
}

/// What every package of a command shares: its options, and across a
/// workspace the first build's interfaces.
struct Shared {
    options: Options,
    reuse: Option<hd_driver::Reuse>,
}

type Loaded = Result<disk::Program, String>;

/// The command that the jobs of this process are for.
struct Command {
    shared: Arc<Shared>,
    /// The packages, each until it is built.
    units: Vec<Option<(Unit, Loaded)>>,
    /// The last one built, by its number.
    package: Option<(u32, Arc<Package>)>,
    /// The results of the cases that run.
    events: Option<mpsc::Receiver<Vec<u8>>>,
}

static COMMAND: Mutex<Option<Command>> = Mutex::new(None);

/// Runs `then` on the command of this process.
fn command<T>(then: impl FnOnce(&mut Command) -> Result<T, String>) -> Result<T, String> {
    let mut command = COMMAND.lock().unwrap_or_else(PoisonError::into_inner);
    then(command.as_mut().ok_or("internal: no test command")?)
}

fn flag(r: &mut Reader<'_>) -> bool {
    r.u8() == 1
}

fn text(r: &mut Reader<'_>) -> Option<String> {
    flag(r).then(|| r.str().to_owned())
}

fn put_text(w: &mut Writer, text: Option<&str>) {
    w.u8(u8::from(text.is_some()));
    if let Some(text) = text {
        w.str(text);
    }
}

fn put_texts<T: AsRef<str>>(w: &mut Writer, texts: &[T]) {
    w.len_of(texts);
    for text in texts {
        w.str(text.as_ref());
    }
}

fn small(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `tests`: loads what the command line names, and answers with the
/// packages, or with none when there is no package here.
pub(crate) fn load(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let file = text(r).map(PathBuf::from);
    let packages: Vec<String> = (0..r.count()).map(|_| r.str().to_owned()).collect();
    let filter = text(r);
    let (engine, release) = (r.str().to_owned(), flag(r));
    let settings = crate::asked::settings(r);
    crate::asked::whole(r)?;
    settings.set()?;
    let options = Options {
        filter,
        jobs: crate::default_jobs(),
        engine: crate::engine::parse(&engine)?,
        release,
        file,
    };
    let mut out = Writer::default();
    let Some(units) = units(options.file.as_deref(), &packages)? else {
        out.u8(0);
        return Ok(out.bytes);
    };
    out.u8(1);
    out.len_of(&units);
    for (unit, _) in &units {
        put_text(&mut out, unit.file.as_deref());
        put_text(&mut out, unit.member.as_deref());
    }
    // cost: keep the first build's interfaces across the workspace.
    // Each program still checks its own keys and runs its own cases.
    let reuse = (units.len() > 1).then(hd_driver::Reuse::default);
    *COMMAND.lock().unwrap_or_else(PoisonError::into_inner) = Some(Command {
        shared: Arc::new(Shared { options, reuse }),
        units: units.into_iter().map(Some).collect(),
        package: None,
        events: None,
    });
    Ok(out.bytes)
}

/// What `hd test` tests: FILE's module, the package of the working
/// directory, or in workspace mode every member (`cli.workspace.members`).
fn units(file: Option<&Path>, packages: &[String]) -> Result<Option<Vec<(Unit, Loaded)>>, String> {
    if let Some(file) = file {
        return Ok(Some(vec![unit_of(file)?]));
    }
    let found = disk::targets(packages)?;
    if let Some(members) = found.members {
        let programs = disk::load_members(&members)?;
        let units = members.into_iter().zip(programs);
        return Ok(Some(
            units
                .map(|(member, program)| {
                    let unit = Unit {
                        root: member.directory,
                        file: None,
                        member: Some(member.shown),
                        alone: false,
                    };
                    (unit, program)
                })
                .collect(),
        ));
    }
    Ok(found.package.map(|root| {
        let program = disk::load_package(&root);
        let unit = Unit {
            root,
            file: None,
            member: None,
            alone: false,
        };
        vec![(unit, program)]
    }))
}

fn unit_of(file: &Path) -> Result<(Unit, Loaded), String> {
    let full = hd_run::canonicalize(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let found = disk::file_in(&full)?;
    if let Some(root) = found.package.filter(|_| !found.alone) {
        let program = disk::load_package(&root);
        let unit = Unit {
            root,
            file: Some(found.listed),
            member: None,
            alone: false,
        };
        return Ok((unit, program));
    }
    let unit = Unit {
        root: full.parent().unwrap_or(Path::new(".")).to_path_buf(),
        file: full.file_name().map(|n| n.to_string_lossy().into_owned()),
        member: None,
        alone: true,
    };
    Ok((unit, load_alone(&full, file)))
}

/// The single-file program at `full`, whose diagnostics name it as the
/// command line does (`cli.diagnostic.file`), not by the canonical path its
/// root comes from.
fn load_alone(full: &Path, written: &Path) -> Loaded {
    let mut program = disk::load_file(full)?;
    program.as_written = Some(written.to_string_lossy().into_owned());
    Ok(program)
}

/// A package with its test programs built.
struct Package {
    shared: Arc<Shared>,
    unit: Unit,
    program: disk::Program,
    built: Vec<Built>,
    /// The frames of a stored build's programs, built again on the first
    /// panic that asks for them.
    again: OnceLock<Vec<Option<Frames>>>,
}

impl Package {
    /// What names the panics of program `p`. A program whose module differs
    /// when it is built again names none.
    fn frames(&self, p: usize) -> Option<&Frames> {
        let kept = self.built.get(p)?.frames.as_ref();
        kept.or_else(|| self.again.get_or_init(|| self.rebuilt()).get(p)?.as_ref())
    }

    fn rebuilt(&self) -> Vec<Option<Frames>> {
        let unit = &self.unit;
        let written = &self.shared.options.file;
        // `cli.file.check-test`, `cli.package.no-root`: a FILE outside any
        // package or under no root is tested as a single-file program, which
        // may use only std and whose declarations print under the file's stem
        // (`trait.typeid.name.single-file`), in its frames too.
        let loaded = match (unit.alone, &unit.file, written) {
            (true, Some(file), Some(written)) => load_alone(&unit.root.join(file), written),
            _ => disk::load_package(&unit.root),
        };
        let Ok(mut program) = loaded else {
            return Vec::new();
        };
        let store = hd_cache::DeferredStore::new(crate::disk_store());
        prepare(&mut program, unit, &self.shared, &store)
            .built
            .into_iter()
            .zip(&self.built)
            .map(|(b, s)| if b.wasm == s.wasm { b.frames } else { None })
            .collect()
    }
}

/// `test build`: builds the test programs of a package, and answers with its
/// reports and, without an error among them, its plan.
pub(crate) fn build(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = r.u32();
    crate::asked::whole(r)?;
    // The package before has printed its reports.
    crate::join_publishing();
    let (shared, unit) = command(|command| {
        command.package = None;
        let unit = command.units.get_mut(at as usize).and_then(Option::take);
        Ok((Arc::clone(&command.shared), unit))
    })?;
    let (unit, loaded) = unit.ok_or("internal: no such package to test")?;
    let mut program = loaded?;
    let mut diags = program.problems.clone();
    let mut out = Writer::default();
    let failed = |out: &mut Writer, diags: &[Diag]| {
        out.bytes.extend(hd_driver::diagnostics::encode(diags));
        let failed = diags.iter().any(Diag::is_error);
        out.u8(u8::from(!failed));
        failed
    };
    if diags.iter().any(Diag::is_error) {
        failed(&mut out, &diags);
        return Ok(out.bytes);
    }
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let mut head = Writer::default();
    put_head(&mut head, &program, &unit, &shared.options);
    // A warm run whose sources and build options are unchanged takes the
    // build half a run of the same inputs stored (#1510): one lookup, no
    // doc-test skim, no per-module entry. The outcomes are never stored:
    // they depend on capabilities, not only on the sources.
    let stored = stored_build(&program, &unit, &shared.options, &store);
    let hit = stored.and_then(|(key, client)| decode_prepared(&key.read(&store, client)?));
    let prep = hit.unwrap_or_else(|| {
        let prep = prepare(&mut program, &unit, &shared, &store);
        if let Some((key, client)) = stored
            && !prep.diags.iter().any(Diag::is_error)
        {
            key.write(&store, client, &encode_prepared(&prep));
        }
        prep
    });
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4): the program
    // `hd` prints the reports before it asks for a run or ends.
    crate::publish_last(store);
    diags.extend(prep.diags);
    if !failed(&mut out, &diags) {
        out.bytes.extend(head.bytes);
        out.bytes.extend(prep.plan);
        let package = Arc::new(Package {
            shared,
            unit,
            program,
            built: prep.built,
            again: OnceLock::new(),
        });
        command(|command| {
            command.package = Some((at, package));
            Ok(())
        })?;
    }
    Ok(out.bytes)
}

/// What the program reads of a package besides its stored plan: where it is,
/// the grants of its tests, its source files, and the hash of what builds
/// and runs them.
fn put_head(w: &mut Writer, program: &disk::Program, unit: &Unit, o: &Options) {
    w.str(&unit.root.to_string_lossy());
    w.u8(u8::from(program.single_file));
    let table = program.test_capabilities();
    w.len_of(&table);
    for (key, grant) in &table {
        w.str(key);
        match grant {
            Grant::Deny => w.u8(0),
            Grant::All => w.u8(1),
            Grant::Scopes(scopes) => {
                w.u8(2);
                put_texts(w, scopes);
            }
        }
    }
    let mut sources = Vec::new();
    // Outside a package no record is kept, so nothing asks for them.
    if !program.single_file {
        let listed = program.sources.list();
        sources.extend(listed.iter().map(|e| program.sources.display(&e.path)));
    }
    put_texts(w, &sources);
    w.hash(affected::toolchain(program, o.engine));
}

fn grant(r: &mut Reader<'_>) -> Grant {
    match r.u8() {
        0 => Grant::Deny,
        1 => Grant::All,
        _ => Grant::Scopes((0..r.count()).map(|_| r.str().to_owned()).collect()),
    }
}

/// A package's test programs as [`prepare`] builds them.
struct Prepared {
    diags: Vec<Diag>,
    /// What the program `hd` reads of them ([`Plan`]).
    plan: Vec<u8>,
    built: Vec<Built>,
}

/// What `hd` reads of a package's test programs, as `Plan` of
/// `selfhost/src/command/test_jobs.hd`. A warm run hands it on as it is
/// stored, so only the program reads it.
#[derive(Default)]
struct Plan {
    programs: List,
    cases: List,
    records: List,
    /// The records by their ids.
    by_id: hd_base::HashMap<String, u32>,
}

/// A list on the wire, written as its elements come.
#[derive(Default)]
struct List {
    len: u32,
    items: Writer,
}

impl List {
    /// The writer of one more element.
    fn push(&mut self) -> &mut Writer {
        self.len += 1;
        &mut self.items
    }
}

/// Where a test program's record gets a source hash from
/// (`cli.test.fingerprint`).
enum Source {
    Hash(hd_base::Hash128),
    /// The environment variables of the run.
    Environment,
    /// Every source file of the package, which a program that starts the
    /// package's executables and tasks reads (`cli.test.process`).
    Every,
}

impl Plan {
    fn finish(self) -> Vec<u8> {
        let mut out = Writer::default();
        for list in [self.programs, self.cases, self.records] {
            out.u32(list.len);
            out.bytes.extend(list.items.bytes);
        }
        out.bytes
    }

    /// The program `built`, whose cases may run only when nothing that it
    /// needs is denied (`cli.cap.total.test`): the host traits it needs, the
    /// source paths of each package host trait, and `rows`, the traits that
    /// its cases' rows name, with the file of each.
    fn program(&mut self, built: &Built, rows: &[(String, String)]) {
        let w = self.programs.push();
        w.str(&built.program);
        let wasm = built.wasm.as_deref().filter(|_| built.here);
        let needs = wasm.map(|wasm| {
            let contract = crate::host_contract(wasm)?;
            let imports =
                hd_run::module_imports(wasm).map_err(|e| format!("the built module: {e}"))?;
            Ok::<_, String>((hd_run::needs(&imports), contract))
        });
        let (needs, contract) = match needs {
            None => (Vec::new(), None),
            Some(Ok(found)) => found,
            Some(Err(why)) => {
                put_text(w, Some(&why));
                return;
            }
        };
        put_text(w, None);
        put_texts(w, &needs);
        let traits = contract.iter().flat_map(|c| &c.interfaces);
        let traits: Vec<_> = traits.filter(|i| !i.handle).collect();
        w.len_of(&traits);
        for interface in traits {
            put_texts(w, &interface.selectors);
        }
        w.len_of(rows);
        for (need, file) in rows {
            w.str(need);
            w.str(file);
        }
    }

    /// The case `case` of the program at `program`, `file` as reports name
    /// it. `fixed` is the outcome of one that never runs: `Err` with why it
    /// failed.
    fn case(
        &mut self,
        program: usize,
        case: &TestCase,
        file: &str,
        fixed: Option<Result<(), &str>>,
        (snapshots, record, here): (&str, u32, Option<&str>),
    ) {
        let w = self.cases.push();
        w.u32(small(program));
        for text in [file, &case.name, &case.kind] {
            w.str(text);
        }
        w.u32(case.line);
        for text in [&case.ignore, &case.expect_panic, &case.unsupported] {
            put_text(w, text.as_deref());
        }
        w.u8(u8::from(case.run.is_some()));
        if let Some((test, init)) = case.run {
            w.u32(test);
            w.u32(init);
        }
        w.u8(u8::from(fixed.is_some()));
        if let Some(fixed) = fixed {
            put_text(w, fixed.err());
        }
        w.str(snapshots);
        w.u32(record);
        put_text(w, here);
    }

    /// The number of the record `id`, made by `sources` and `cases` when it
    /// has none yet. `whole` says whether its cases read the package's files
    /// (`affected.hd`).
    fn record(
        &mut self,
        id: String,
        whole: bool,
        sources: impl FnOnce() -> Vec<Source>,
        cases: &[&TestCase],
    ) -> u32 {
        if let Some(at) = self.by_id.get(&id) {
            return *at;
        }
        let at = self.records.len;
        let w = self.records.push();
        w.str(&id);
        self.by_id.insert(id, at);
        let sources = sources();
        w.len_of(&sources);
        for source in &sources {
            match source {
                Source::Hash(hash) => {
                    w.u8(0);
                    w.hash(*hash);
                }
                Source::Environment => w.u8(1),
                Source::Every => w.u8(2),
            }
        }
        w.u8(u8::from(whole));
        w.hash(affected::cases(cases));
        at
    }
}

/// The key of a package's stored test build (#1510): the inputs of a test
/// role check over its sources, and what the build reads besides them,
/// the FILE, member and filter, the engine and pipeline, and the
/// manifest's text (executables, `caps::required`), which a single-file
/// program has none of.
fn stored_build(
    program: &disk::Program,
    unit: &Unit,
    o: &Options,
    store: &dyn hd_cache::CacheStore,
) -> Option<(hd_driver::ResultKey, hd_base::Hash128)> {
    let clock = Wall(Instant::now());
    let host = Host {
        std: program.std,
        render_tir: &[],
        sources: &program.sources,
        store,
        clock: &clock,
        executor: crate::executor(),
    };
    let pipeline = crate::Pipeline::of(o.engine, o.release);
    let packages = hd_driver::Packages {
        target: pipeline.target,
        level: pipeline.level,
        features: pipeline.features,
        ..program.packages()
    };
    let key = hd_driver::result_key(&host, &program.package, &packages, &Goal::CheckTests)?;
    let mut client = hd_base::StableHasher::new("cli-test-build-v6");
    let file = unit.file.as_deref();
    client.hash(crate::doc_include::fingerprint(program, store, &key, file)?);
    // The stored diagnostics name a single file as written.
    for part in [
        file,
        unit.member.as_deref(),
        o.filter.as_deref(),
        program.as_written.as_deref(),
    ] {
        match part {
            Some(text) => {
                client.u8(1);
                client.str(text);
            }
            None => client.u8(0),
        }
    }
    client.u8(u8::from(unit.alone));
    client.str(&format!("{:?} {:?}", o.engine, pipeline));
    match crate::manifest_text(program) {
        Some(text) => client.hash(hd_base::hash128(&text)),
        None => client.u8(0),
    }
    Some((key, client.finish()))
}

/// `prep` as stored bytes, without its frames.
fn encode_prepared(prep: &Prepared) -> Vec<u8> {
    let mut w = Writer::default();
    w.blob(&hd_driver::diagnostics::encode(&prep.diags));
    w.blob(&prep.plan);
    w.len_of(&prep.built);
    for b in &prep.built {
        w.u8(u8::from(b.wasm.is_some()));
        if let Some(wasm) = &b.wasm {
            w.blob(wasm);
        }
        w.u8(u8::from(b.here));
        w.str(&b.program);
        w.str(&b.classes);
    }
    w.bytes
}

/// [`encode_prepared`]'s bytes, back; `None` when they do not decode.
/// Each program's frames are left to [`Package::frames`].
fn decode_prepared(bytes: &[u8]) -> Option<Prepared> {
    let mut r = Reader::new(bytes);
    let diags = hd_driver::diagnostics::decode(r.blob())?;
    let plan = r.blob().to_vec();
    let built = (0..r.count())
        .map(|_| Built {
            wasm: flag(&mut r).then(|| r.blob().to_vec()),
            here: flag(&mut r),
            program: r.str().to_owned(),
            frames: None,
            classes: r.str().into(),
        })
        .collect();
    (r.ok() && r.at_end()).then_some(Prepared { diags, plan, built })
}

/// What a chunk of a test program is worth on `engine` (§19.1). Only V8 does
/// work per defined function in each case's instance, which a chunk saves.
/// Wasmtime's instances cost the same in a program of any size, so there a
/// chunk would only collect, link and compile the shared code again.
fn chunk_price(engine: crate::engine::EngineKind) -> Option<hd_driver::ChunkPrice> {
    match engine {
        crate::engine::EngineKind::Node => Some(hd_driver::ChunkPrice::MEASURED),
        crate::engine::EngineKind::Wasmtime => None,
    }
}

/// One program of a test run (`docs/compiler/engines-and-test-runner.md` §19.1): the
/// unit-test program, an integration test file (`module.test.integration`)
/// or a doc test (`module.test.doc.program`), each built on its own.
struct Built {
    wasm: Option<Vec<u8>>,
    /// Whether it holds integration tests or a doc test, which run with the
    /// package directory as their working directory and a closed standard
    /// input (`cli.test.env.cwd`, `cli.test.env.stdin`); a unit test has
    /// none.
    here: bool,
    /// The program a refusal names: an integration test file or a doc
    /// test, relative to the package directory; empty for the unit tests.
    program: String,
    /// What names its panics' frames, when it was built.
    frames: Option<Frames>,
    /// Its frame classes (`LineTable::classes`), which a property
    /// failure's origin reads (`std-testing.prop.origin`): computed when a
    /// property case is built, and stored with the build.
    classes: Arc<str>,
}

/// What names one program's panic frames (`cli.test.report.frame`): its
/// sources' positions, and its line table, read on the program's first
/// trap and shared by every case after it (`crates/hd_wasm/DESIGN.md` §15.9, Q2).
pub(crate) struct Frames {
    positions: std::sync::Arc<hd_driver::Positions>,
    table: std::sync::OnceLock<Option<hd_run::frames::LineTable>>,
    /// A doc test's program: its path, and the source line of each of its
    /// lines (`cli.test.doc.source`) and how far right of it the line sits
    /// (`cli.test.doc.update-prefix`).
    doc: Option<(String, Vec<Line>)>,
    /// A workspace member's directory, which its files start with.
    member: Option<String>,
}

impl Frames {
    /// The frames of a program that is no doc test and no workspace
    /// member's: `hd FILE` and `hd run` (`flow.panic.report`).
    pub(crate) fn new(positions: hd_driver::Positions) -> Self {
        Self {
            positions: std::sync::Arc::new(positions),
            table: std::sync::OnceLock::new(),
            doc: None,
            member: None,
        }
    }

    /// A trap's frames as `FILE:LINE FUNCTION` lines, panic site first,
    /// each function named as hd names it. A frame outside compiled hd
    /// code, or in a body the run did not check, is left out, and repeated
    /// frames are collapsed ([`collapse`]). When the panic site is an
    /// operation whose integer type is a literal's `usize` default, a
    /// `note:` line follows (`flow.panic.report.fallback`).
    pub(crate) fn lines(
        &self,
        wasm: &[u8],
        raw: &[(u32, u32)],
        src: &disk::DiskSources,
    ) -> Vec<String> {
        if raw.is_empty() {
            return Vec::new();
        }
        let Some(table) = self
            .table
            .get_or_init(|| hd_run::frames::LineTable::parse(wasm).ok())
        else {
            return Vec::new();
        };
        let anchors = table.anchor(raw);
        let note = anchors
            .first()
            .and_then(|a| self.positions.fallback(&a.item, a.inst))
            .map(fallback_note);
        let lines: Vec<String> = anchors
            .into_iter()
            // A `@track_caller` function's frames are left out, so the
            // list names its caller (`fn.caller.frames`).
            .filter(|a| !self.positions.hidden(&a.item))
            .filter_map(|a| {
                let (file, line) = self.positions.line(&a.item, a.inst)?;
                let (file, line) = match &self.doc {
                    Some((path, lines)) if path == file => {
                        let origin = line.checked_sub(1).and_then(|i| lines.get(i as usize))?;
                        (src.display(&origin.file), origin.line)
                    }
                    _ => (src.display(file), line),
                };
                let file = match &self.member {
                    Some(m) => format!("{m}/{file}"),
                    None => file,
                };
                Some(format!("{file}:{line} {}", self.positions.name(&a.item)))
            })
            .collect();
        let mut lines = collapse(&lines);
        lines.extend(note);
        lines
    }
}

impl Frames {
    /// The program's frame classes (`LineTable::classes`), which a
    /// property failure's origin reads (`std-testing.prop.origin`); empty
    /// when it has no line table.
    fn classes(&self, wasm: &[u8]) -> String {
        self.table
            .get_or_init(|| hd_run::frames::LineTable::parse(wasm).ok())
            .as_ref()
            .map_or_else(String::new, |table| {
                table.classes(|item| self.positions.hidden(item))
            })
    }
}

impl Frames {
    /// The `hd.positions` section of a module `hd build` writes: each row
    /// of its line table resolved to the file, line and function name a
    /// frame prints, so the written module stands alone
    /// (`crates/hd_mono/DESIGN.md` "Positions"). A function the run did
    /// not check, or a `@track_caller` function's (`fn.caller.frames`), is
    /// left out, and a row it cannot resolve has line 0.
    pub(crate) fn positions_section(&self, wasm: &[u8], src: &disk::DiskSources) -> Vec<u8> {
        let Ok(table) = hd_run::frames::LineTable::parse(wasm) else {
            return Vec::new();
        };
        let (mut funcs, mut inlined) = (Vec::new(), Vec::new());
        for (f, item, rows) in table.functions() {
            // The function's body, found once for all of its rows.
            let body = self.positions.body(&item);
            if body.as_ref().is_some_and(hd_driver::BodyAt::hidden) {
                continue;
            }
            // A row's own frame is its last; an inlined copy's come first.
            let at: Vec<Option<(&str, u32)>> = rows
                .iter()
                .map(|r| r.last().and_then(|a| body.as_ref()?.line(a.inst)))
                .collect();
            let Some(&(file, _)) = at.iter().flatten().next() else {
                continue;
            };
            for (k, row) in rows.iter().enumerate().filter(|(_, r)| r.len() > 1) {
                let frames = row[..row.len() - 1].iter().map(|a| {
                    // Line 0 leaves an inlined `@track_caller` frame out.
                    let (file, line) = (!self.positions.hidden(&a.item))
                        .then(|| self.positions.line(&a.item, a.inst))
                        .flatten()
                        .unwrap_or(("", 0));
                    (src.display(file), self.positions.name(&a.item), line)
                });
                inlined.push(((f, u32::try_from(k).unwrap_or(u32::MAX)), frames.collect()));
            }
            let lines = at.iter().map(|x| x.map_or(0, |(_, l)| l)).collect();
            funcs.push((f, src.display(file), self.positions.name(&item), lines));
        }
        hd_run::frames::positions_section(&funcs, &inlined)
    }
}

/// `flow.panic.report.fallback` and `.fix`: the panic site's integer type
/// is a literal's `usize` default; `local` is the binding it reads.
fn fallback_note(local: Option<&str>) -> String {
    match local {
        Some(name) => format!(
            "note: `{name}` fell back to `usize` (no signed literal); write a signed literal such as `+1`, or annotate its type as in `let {name}: i32 = ...`"
        ),
        None => "note: this integer type fell back to `usize` (no signed literal); write a signed literal such as `+1`, or annotate a type such as `i32`".to_owned(),
    }
}

/// The longest cycle of frames [`collapse`] looks for.
const FRAME_CYCLE: usize = 8;

/// Frames with each run of repeats printed once: a frame repeated right
/// after itself, then `... frame repeated N more times`; a cycle of up to
/// [`FRAME_CYCLE`] frames repeated right after itself (A B A B), then
/// `... last K frames repeated N more times`. So a recursion that never
/// ends reports a few lines. At each frame the cycle that covers the most
/// frames wins, the shorter on a tie.
pub(crate) fn collapse(frames: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < frames.len() {
        // The best cycle at `i`: its length, its repeats after the first.
        let mut best = (1, 0);
        for k in 1..=FRAME_CYCLE.min((frames.len() - i) / 2) {
            let block = &frames[i..i + k];
            let repeats = frames[i + k..]
                .chunks_exact(k)
                .take_while(|c| *c == block)
                .count();
            if repeats > 0 && k * (repeats + 1) > best.0 * (best.1 + 1) {
                best = (k, repeats);
            }
        }
        let (k, repeats) = best;
        out.extend_from_slice(&frames[i..i + k]);
        if repeats > 0 {
            let what = if k == 1 {
                "frame".to_owned()
            } else {
                format!("last {k} frames")
            };
            let times = if repeats == 1 { "time" } else { "times" };
            out.push(format!("... {what} repeated {repeats} more {times}"));
        }
        i += k * (repeats + 1);
    }
    out
}

/// The `<module>` part of a snapshot file's path for a case in `file`
/// (`std-testing.snapshot-file.module`, `.module.root`): its module path
/// below the package, `tests.<name>` under the test root, and `pkg` for
/// `src/lib.hd`.
fn snapshot_module(file: &str) -> String {
    let below = hd_project::module_below(file);
    if below.is_empty() {
        "pkg".to_owned()
    } else {
        below
    }
}

/// A doc test's program, added to the sources at `path`.
pub(crate) struct Doc {
    pub(crate) path: String,
    /// The source file it came from, as the package lists it.
    pub(crate) file: String,
    pub(crate) test: DocTest,
}

impl Doc {
    fn source(&self, program_line: usize) -> &str {
        program_line
            .checked_sub(1)
            .and_then(|i| self.test.lines.get(i))
            .map_or(self.file.as_str(), |o| o.file.as_ref())
    }
    /// The source line of a line of the program (`cli.test.doc.source`).
    fn line(&self, program_line: usize) -> usize {
        program_line
            .checked_sub(1)
            .and_then(|i| self.test.lines.get(i))
            .map_or(1, |o| o.line as usize)
    }

    /// Moves a diagnostic of the program to the source file and the `##`
    /// lines it came from (`cli.test.doc.source`): its start and end lines
    /// map alike. Its columns and its fixes name the program's text, so
    /// they go.
    pub(crate) fn relocate(&self, d: &mut report::Diag) {
        if d.file.as_deref() == Some(self.path.as_str()) {
            let start = d
                .line
                .and_then(|line| self.test.lines.get(line.saturating_sub(1)));
            let end = d
                .end_line
                .and_then(|line| self.test.lines.get(line.saturating_sub(1)));
            d.file = start.map(|o| o.file.to_string());
            d.line = start.map(|o| o.line as usize);
            d.end_line = end
                .filter(|end| start.is_some_and(|start| start.file == end.file))
                .map(|o| o.line as usize);
            d.column = None;
            d.end_column = None;
            d.fixes.clear();
        }
    }
}

/// The doc tests of the package's source files, or of FILE's module
/// (`cli.test.doc.default`), each as a synthetic integration-view module
/// under the test root (`crates/hd_tir/DESIGN.md` §4.13.9). Only a listed
/// file whose flags show a fence is read (`hd_driver::source_flags`).
pub(crate) fn doc_tests(
    sources: &disk::DiskSources,
    flags: &[hd_driver::SourceFlags],
    file: Option<&str>,
    wants: Wants,
) -> Result<Vec<Doc>, Vec<report::Diag>> {
    let listed: hd_base::HashSet<String> = sources.list().into_iter().map(|e| e.path).collect();
    let files: Vec<_> = flags
        .iter()
        .filter(|f| {
            (f.fences || f.doc_includes)
                && f.path.starts_with("src/")
                && file.is_none_or(|only| only == f.path)
                && listed.contains(&f.path)
        })
        .filter_map(|f| Some((f.path.clone(), sources.text(&f.path)?)))
        .collect();
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let read = sources.documentation(wants, &files);
    for ((file, _), read) in files.iter().zip(read) {
        match read {
            Ok(found) => out.extend(found.tests.iter().map(|test| (file.clone(), test.clone()))),
            Err(error) => errors.push((*error).clone()),
        }
    }
    if errors.is_empty() {
        let docs = out.into_iter().enumerate().map(|(n, (file, test))| Doc {
            path: format!("tests/$doc{n}.hd"),
            file,
            test,
        });
        Ok(docs.collect())
    } else {
        report::relocate(&mut errors, |path| sources.display(path));
        Err(errors)
    }
}

/// [`Prepared`] of the package `program`: its test programs, built;
/// `program`'s sources lose the untested entry modules and gain the doc
/// tests.
///
/// cost: the builds; each case, and each file of a build, is looked at once
/// for the records, beside each record's own files.
fn prepare(
    program: &mut disk::Program,
    unit: &Unit,
    shared: &Shared,
    store: &dyn hd_cache::CacheStore,
) -> Prepared {
    let o = &shared.options;
    let file = unit.file.as_deref();
    // `cli.test.tasks.no-tests`: a task or an executable's entry module
    // without a `tests:` block gets no test build.
    let entries: Vec<String> = (program.executables.iter())
        .map(|e| e.file.clone())
        .collect();
    // Each file's flags from its skim, read only for a changed file.
    let flags = hd_driver::source_flags(&program.package, &program.sources, store);
    let untested: Vec<String> = flags
        .iter()
        .filter(|f| {
            let p = &f.path;
            let task = p
                .strip_prefix("tasks/")
                .is_some_and(|rest| !rest.contains('/'));
            (task || entries.contains(p))
                && file != Some(p.as_str())
                && !f.tests_block
                && !f.fences
                && !f.doc_includes
        })
        .map(|f| f.path.clone())
        .collect();
    // Every source file, which `[host]` resolves against, with the untested
    // executables a test program leaves out.
    let every = program.sources.clone();
    program.sources.retain(|p| !untested.iter().any(|u| u == p));
    let integration_file = hd_driver::integration_test_file;
    let docs = if file.is_some_and(integration_file) {
        Vec::new()
    } else {
        match doc_tests(&program.sources, &flags, file, Wants::DocTests) {
            Ok(docs) => docs,
            Err(diags) => {
                return Prepared {
                    diags,
                    plan: Plan::default().finish(),
                    built: Vec::new(),
                };
            }
        }
    };
    for d in &docs {
        program.sources.add_synthetic(&d.path, &d.test.program);
    }
    let by_path: hd_base::HashMap<_, _> = docs.iter().map(|d| (d.path.as_str(), d)).collect();
    let is_doc = |path: &str| by_path.contains_key(path);
    let plans = if file.is_none() {
        hd_driver::joined_test_programs(&program.package, &program.sources, &is_doc, store)
    } else {
        hd_driver::test_programs(&program.package, &program.sources, file, &is_doc, store)
    };
    let specs: Vec<_> = plans
        .into_iter()
        .map(|t| {
            let doc = t.file.as_deref().and_then(|p| by_path.get(p).copied());
            (t, doc)
        })
        .collect();
    let clock = Wall(Instant::now());
    let executor = if o.jobs == 1 {
        Executor::Serial(hd_sched::SerialOrder::Priority)
    } else {
        Executor::Pool(o.jobs)
    };
    let pipeline = crate::Pipeline::of(o.engine, o.release);
    // On Node, each case runs in its chunk's program (§19.1).
    let local = hd_driver::Reuse::default();
    let mut packages = hd_driver::Packages {
        reuse: (shared.reuse.as_ref()).or_else(|| (specs.len() > 1).then_some(&local)),
        target: pipeline.target,
        level: pipeline.level,
        features: pipeline.features,
        test_chunks: chunk_price(o.engine),
        ..program.packages()
    };
    packages.host_declaration_sources[0] = &every;
    let package = &program.package;
    // A case's file as reports name it: below its member's directory.
    let shown = |file: &str| {
        let file = program.sources.display(file);
        match &unit.member {
            Some(member) => format!("{member}/{file}"),
            None => file,
        }
    };
    let mut plan = Plan::default();
    let mut built: Vec<Built> = Vec::new();
    // The programs' modules, each kept once for their panic frames.
    let mut positions = hd_driver::PositionPool::default();
    let mut diags: Vec<Diag> = Vec::new();
    // What `diags` say: programs that share a module report it alike.
    let mut told: hd_base::HashSet<Vec<u8>> = hd_base::HashSet::default();
    for (spec, doc) in &specs {
        let path = &spec.file;
        // Whether its cases include integration test cases or a doc test,
        // which run in the package directory (Test Environments).
        let integration = path.is_some() || spec.keep.iter().any(|k| integration_file(k));
        // The file whose environment a case gets, as `Args.program` shows it.
        let env_file = |case: &TestCase| -> Option<String> {
            match (path, doc) {
                (Some(_), Some(d)) => Some(program.sources.display(&d.file)),
                (Some(p), None) => Some(program.sources.display(p)),
                (None, _) => {
                    integration_file(&case.file).then(|| program.sources.display(&case.file))
                }
            }
        };
        let sources = program.sources.for_test(&spec.keep);
        let host = Host {
            std: program.std,
            render_tir: &[],
            sources: sources.as_ref(),
            store,
            clock: &clock,
            executor,
        };
        let goal = Goal::Tests {
            module: spec.module.clone(),
            filter: o.filter.clone(),
        };
        let mut out = hd_driver::build_packages(&host, package, &packages, &goal);
        crate::note_built(&out);
        let mut found = report::from_output(&out, program.as_written.as_deref());
        found.extend(crate::caps::required(program, &out));
        // `cli.test.program`: the program of a doc test or an integration
        // test file, else one per module of the unit-test program.
        let (doc_record, case_records) = {
            let read = affected::Build::new(&out, &sources);
            // The program, or every chunk of it.
            let wasms = || out.wasm.iter().chain(&out.chunks).map(Vec::as_slice);
            let starts = integration && wasms().any(starts_programs);
            // A program that can read environment variables
            // (`std.host.Env`) depends on them, which the run hashes.
            let env = integration && wasms().any(|w| imports(w, "hd:Env"));
            // Only an integration test file or a doc test reads the
            // package's files, its environment and its programs.
            let whole = |own: hd_base::Hash128| {
                let mut sources = vec![Source::Hash(own)];
                sources.extend(starts.then_some(Source::Every));
                sources.extend(env.then_some(Source::Environment));
                sources.extend(doc.map(|d| {
                    let mut h = hd_base::StableHasher::new("hd-doc-test");
                    h.str(&format!("{:?}", d.test.compile_fail));
                    Source::Hash(h.finish())
                }));
                sources
            };
            let program_id = match (path, doc) {
                (_, Some(d)) => Some(d.test.name.clone()),
                (Some(p), None) => Some(format!("test {p}")),
                (None, None) => None,
            };
            let all: Vec<&TestCase> = out.tests.iter().collect();
            let mut by_file: hd_base::HashMap<&str, Vec<&TestCase>> = hd_base::HashMap::default();
            if program_id.is_none() {
                for case in &out.tests {
                    by_file.entry(&case.file).or_default().push(case);
                }
            }
            let whole_record = |plan: &mut Plan, id: &String| {
                plan.record(id.clone(), true, || whole(read.all()), &all)
            };
            let doc_record = program_id
                .as_ref()
                .filter(|_| doc.is_some_and(|d| d.test.compile_fail.is_some()))
                .map(|id| whole_record(&mut plan, id));
            let case_records: Vec<u32> = out
                .tests
                .iter()
                .map(|case| match &program_id {
                    Some(id) => whole_record(&mut plan, id),
                    // An integration test file's cases keep the record of
                    // the program it was before it joined the unit tests'.
                    None if integration_file(&case.file) => plan.record(
                        format!("test {}", case.file),
                        true,
                        || whole(read.module(&case.file)),
                        &by_file[case.file.as_str()],
                    ),
                    None => plan.record(
                        format!("unit {}", case.file),
                        false,
                        || vec![Source::Hash(read.module(&case.file))],
                        &by_file[case.file.as_str()],
                    ),
                })
                .collect();
            (doc_record, case_records)
        };
        // `module.test.doc.compile-fail`: it never runs, and passes only
        // when compiling it reports its code.
        if let Some(d) = doc
            && let Some(code) = &d.test.compile_fail
        {
            if o.filter
                .as_ref()
                .is_some_and(|f| !d.test.name.contains(f.as_str()))
            {
                continue;
            }
            let reported = found
                .iter()
                .any(|x| x.code.is_some_and(|c| c.as_str() == code));
            let why = (!reported).then(|| {
                format!("the doc test does not compile with `{code}`, as its `# error:` line says")
            });
            let case = TestCase {
                module: String::new(),
                file: String::new(),
                line: u32::try_from(d.line(1)).unwrap_or(u32::MAX),
                name: d.test.name.clone(),
                kind: "it".to_owned(),
                ignore: None,
                expect_panic: None,
                unsupported: None,
                run: None,
                chunk: 0,
            };
            plan.case(
                built.len(),
                &case,
                &shown(d.source(1)),
                Some(why.as_deref().map_or(Ok(()), Err)),
                (
                    &snapshot_module(&d.file),
                    doc_record.unwrap_or_default(),
                    None,
                ),
            );
            let program = Built {
                wasm: None,
                here: false,
                program: String::new(),
                frames: None,
                classes: Arc::default(),
            };
            plan.program(&program, &[]);
            built.push(program);
            continue;
        }
        if let Some(d) = doc {
            for x in &mut found {
                d.relocate(x);
            }
        }
        report::relocate(&mut found, |f| sources.display(f));
        for x in found {
            if told.insert(report::said(&x)) {
                diags.push(x);
            }
        }
        let mut property = false;
        // Each capability an integration test case's row names, with the
        // case's file (`cli.cap.total.test`).
        let mut rows = Vec::new();
        if path.is_none() {
            for need in &out.entry_capabilities {
                let hd_driver::CapabilityEntry::Test(_) = &need.entry else {
                    continue;
                };
                let Some(f) = out.files.get(need.span.file.idx()) else {
                    continue;
                };
                if integration_file(f) {
                    for s in &need.selectors {
                        rows.push((s.clone(), program.sources.display(f)));
                    }
                }
            }
        }
        for (mut case, record) in std::mem::take(&mut out.tests).into_iter().zip(case_records) {
            property |= case.kind.starts_with("it_prop");
            let here = env_file(&case);
            if let Some(d) = doc {
                d.source(case.line as usize).clone_into(&mut case.file);
                case.line = u32::try_from(d.line(case.line as usize)).unwrap_or(u32::MAX);
            }
            plan.case(
                // A split program's case runs in its chunk's.
                built.len() + case.chunk as usize,
                &case,
                &shown(&case.file),
                None,
                (&snapshot_module(&case.file), record, here.as_deref()),
            );
        }
        // A doc test's file is the source file of its block.
        let named = match (path, doc) {
            (Some(_), Some(d)) => d.file.clone(),
            (Some(p), None) => p.clone(),
            (None, _) => String::new(),
        };
        let positions = Arc::new(out.positions(&mut positions));
        // The program, or each of its chunks (§19.1), with the same sources
        // and environment; each reads its own line table.
        let programs: Vec<Option<Vec<u8>>> = if out.chunks.is_empty() {
            vec![out.wasm]
        } else {
            out.chunks.into_iter().map(Some).collect()
        };
        for wasm in programs {
            let frames = Frames {
                positions: Arc::clone(&positions),
                table: OnceLock::new(),
                doc: doc.map(|d| (d.path.clone(), d.test.lines.clone())),
                member: unit.member.clone(),
            };
            // Only a property case reads the classes, once per program.
            let classes = match &wasm {
                Some(wasm) if property => frames.classes(wasm).into(),
                _ => Arc::default(),
            };
            let program = Built {
                wasm,
                here: integration,
                program: program.sources.display(&named),
                frames: Some(frames),
                classes,
            };
            plan.program(&program, &rows);
            built.push(program);
        }
    }
    if let Some(m) = &unit.member {
        for d in &mut diags {
            if let Some(f) = &mut d.file {
                *f = format!("{m}/{f}");
            }
        }
    }
    Prepared {
        diags,
        plan: plan.finish(),
        built,
    }
}

/// Whether a test program can start the package's executables and tasks
/// (`cli.test.process`): it imports `Process`.
fn starts_programs(wasm: &[u8]) -> bool {
    imports(wasm, "hd:Process")
}

/// Whether a test program imports from the host module `module`. A module
/// whose imports cannot be read counts as one that does.
fn imports(wasm: &[u8], module: &str) -> bool {
    hd_run::module_imports(wasm).map_or(true, |i| i.iter().any(|(m, _)| m == module))
}

/// The package's executables and tasks, built for the test runner's
/// `Process` provider (`cli.test.process`, `.process.tasks`). Each gets
/// the package's `[capabilities]` table and no flags, as `hd run NAME`
/// would (`cli.cap.source.hd-run.entry`). Each child's contract chooses its
/// engine independently of the test module (`cli.host.package.native-cli-choice`).
fn build_programs(
    root: &Path,
    (engine, release): (crate::engine::EngineKind, bool),
    rep: &mut report::Reporter,
) -> Result<TestPrograms, ExitCode> {
    let choice = crate::engine::Choice {
        kind: engine,
        named: false,
    };
    let pipeline = crate::Pipeline::for_run(choice, release);
    let mut list = Vec::new();
    // `program` of the tests has its own entry and sources.
    let program = disk::load_package(root).map_err(|e| rep.fail(&e))?;
    for r in program.executables.iter().chain(&program.tasks) {
        let mut p = program.clone().with_entry(&r.file);
        p.only_program(&r.file);
        // `cli.profile.test`: the executables a test run builds are checked.
        let wasm = crate::compile(&p, (hd_driver::BuildProfile::Checked, pipeline), rep)?;
        let grants = crate::caps::grants(
            &p.execution_capabilities(),
            p.package_dir.as_deref().unwrap_or(root),
            &[],
        );
        let contract = crate::host_contract(&wasm).map_err(|e| rep.fail(&e))?;
        let (tables, mut c) = crate::host_c_tables(&wasm).map_err(|e| rep.fail(&e))?;
        // A Node session runs every child on Node, which binds no C
        // provider; a Wasmtime session's children may bind theirs.
        if engine == crate::engine::EngineKind::Node {
            c.clear();
        }
        let kind = choice
            .for_module(contract.as_ref(), &c)
            .map_err(|e| rep.fail(&e))?;
        let refused = |refusal: crate::node::Refusal, rep: &mut report::Reporter| {
            rep.diag(&refusal.diag());
            rep.finish(crate::HD_FAILURE)
        };
        // A child whose every root trait has a C provider runs on
        // Wasmtime, with its libraries (`cli.host.c.file`).
        let providers = crate::node::select(
            kind,
            contract.as_ref(),
            &tables,
            crate::node::ProviderSource::Package(Some(&p)),
            &grants,
        )
        .map_err(|r| refused(r, rep))?;
        list.push(crate::engine::TestProgram {
            name: r.name.clone(),
            wasm,
            grants,
            providers: providers.0,
            #[cfg(feature = "wasmtime")]
            c: providers.1,
            #[cfg(feature = "wasmtime")]
            engine: kind,
        });
    }
    TestPrograms::new(engine, list, root).map_err(|e| rep.fail(&e))
}

/// The temporary directories of one test program's run
/// (`cli.test.env.temp-dir`): a fresh root of this process below the
/// system's temporary directory, and in it one directory per case, which
/// the host makes on the case's first `temp_dir` call
/// (`std-testing.runner.temp-dir`). No other case, in this run or another,
/// shares one. A case's directory is removed once the case ends, and the
/// root with whatever is left when the run ends
/// (`cli.test.env.temp-dir.removed`).
pub(crate) struct TempDirs(PathBuf);

impl TempDirs {
    pub(crate) fn new() -> Result<TempDirs, String> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let base = std::env::temp_dir();
        loop {
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = base.join(format!("hd-test-{}-{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => {
                    let real = hd_run::canonicalize(&dir).unwrap_or(dir);
                    return Ok(TempDirs(real));
                }
                // A leftover of an earlier process with the same id.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{}: {e}", dir.display())),
            }
        }
    }

    /// The directory of the case at `index`.
    pub(crate) fn case(&self, index: usize) -> PathBuf {
        self.0.join(index.to_string())
    }

    /// Removes the directory of a case that ended, passed or failed.
    pub(crate) fn end(&self, index: usize) {
        let _ = std::fs::remove_dir_all(self.case(index));
    }
}

impl Drop for TempDirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A case that `hd` chose to run, and the program it is in.
struct Chosen {
    program: usize,
    case: hd_run::case::TestCase,
    /// The file that its `Args.program` returns, for a case of an integration
    /// test or a doc test, which runs with the package's grants
    /// (`cli.test.env.args.program`, `cli.test.env.unit`).
    here: Option<String>,
}

/// What a run holds besides its cases.
struct Run {
    package: Arc<Package>,
    limits: ProgramLimits,
    #[cfg(feature = "wasmtime")]
    durable: bool,
    table: Vec<(String, Grant)>,
    flags: Vec<CapFlag>,
}

/// `test run`: starts to run the chosen cases, whose results [`tested`]
/// gives.
pub(crate) fn run(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = r.u32();
    let package = command(|command| {
        let package = command.package.as_ref().filter(|(k, _)| *k == at);
        Ok(Arc::clone(
            &package.ok_or("internal: the package is not built")?.1,
        ))
    })?;
    let (update, shrink_fresh) = (flag(r), flag(r));
    let durable = flag(r);
    if durable && let Some(why) = crate::durable_cmd::refusal(package.shared.options.engine, false)
    {
        return Err(why);
    }
    let limits = ProgramLimits {
        wall_ms: flag(r).then(|| r.u64()),
    };
    let flags = (0..r.count())
        .map(|_| CapFlag {
            key: r.str().to_owned(),
            grant: grant(r),
            text: String::new(),
        })
        .collect();
    let root = package.unit.root.clone();
    let cases = (0..r.count())
        .map(|_| {
            let program = r.u32() as usize;
            let (test, init) = (r.u32(), r.u32());
            let (kind, expect_panic) = (r.str().to_owned(), text(r));
            let seed = flag(r).then(|| r.u64().cast_signed());
            let (module, slug) = (r.str(), r.str().to_owned());
            let snapshot = Snapshot {
                folder: format!("__snapshots__/{module}"),
                regressions: format!("__regressions__/{module}"),
                root: root.clone(),
                slug,
                update,
            };
            let here = text(r);
            let case = hd_run::case::TestCase {
                test,
                init,
                kind,
                expect_panic,
                frames: Arc::default(),
                temp_dir: None,
                seed,
                shrink_fresh,
                snapshot: Some(snapshot),
            };
            Chosen {
                program,
                case,
                here,
            }
        })
        .collect::<Vec<_>>();
    crate::asked::whole(r)?;
    let run = Run {
        table: package.program.test_capabilities(),
        package,
        limits,
        #[cfg(feature = "wasmtime")]
        durable,
        flags,
    };
    let (tell, events) = mpsc::channel();
    command(|command| {
        command.events = Some(events);
        Ok(())
    })?;
    std::thread::Builder::new()
        .stack_size(hd_sched::pool::WORKER_STACK)
        .spawn(move || {
            // The reports of the build are printed (`crate::publish_last`).
            crate::join_publishing();
            // The program has ended when nothing hears of the cases.
            let tell = |event: Writer| drop(tell.send(event.bytes));
            run_cases(&run, cases, &tell);
            let mut end = Writer::default();
            end.u8(END);
            tell(end);
        })
        .map_err(|e| format!("cannot start the tests: {e}"))?;
    Ok(Vec::new())
}

/// The kinds of the events of a run (`test_jobs.hd`).
const END: u8 = 0;
const CASE: u8 = 1;
const REPORTS: u8 = 2;
const STOPPED: u8 = 3;
const FAILED: u8 = 4;

/// `tested`: what happened in the run since the last one, waiting until
/// something has.
pub(crate) fn tested(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    crate::asked::whole(r)?;
    let events = command(|command| Ok(command.events.take()))?;
    let events = events.ok_or("internal: no cases run")?;
    let mut out = Vec::new();
    let mut last = events.recv();
    // A run that ends without its last event panicked, and said so.
    let mut ended = last.is_err();
    while let Ok(event) = last {
        ended = event.first() == Some(&END);
        out.extend(event);
        last = events.try_recv().map_err(|_| mpsc::RecvError);
    }
    if out.is_empty() {
        return Err("internal: the run of the tests ended".to_owned());
    }
    if !ended {
        command(|command| {
            command.events = Some(events);
            Ok(())
        })?;
    }
    Ok(out)
}

/// `test source`: a source file of the package that ran, as the run compiled
/// it, and where it is, for a snapshot update.
pub(crate) fn source(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let file = r.str().to_owned();
    crate::asked::whole(r)?;
    let package = command(|command| {
        let package = command.package.as_ref();
        Ok(package.map(|(_, package)| Arc::clone(package)))
    })?;
    let package = package.ok_or("internal: no package is built")?;
    let sources = &package.program.sources;
    let mut out = Writer::default();
    let text = sources.read(&file);
    put_text(
        &mut out,
        text.as_deref().map(String::from_utf8_lossy).as_deref(),
    );
    out.str(&sources.disk_path(&file).to_string_lossy());
    Ok(out.bytes)
}

/// Why a run stopped before its cases ended.
enum Stop {
    Failed(String),
    /// The reports before it say why.
    Reported,
}

impl From<String> for Stop {
    fn from(why: String) -> Self {
        Stop::Failed(why)
    }
}

fn run_cases(run: &Run, cases: Vec<Chosen>, tell: &dyn Fn(Writer)) {
    let mut event = Writer::default();
    match try_run(run, cases, tell) {
        Ok(()) => return,
        Err(Stop::Reported) => event.u8(STOPPED),
        Err(Stop::Failed(why)) => {
            event.u8(FAILED);
            event.str(&why);
        }
    }
    tell(event);
}

/// What the cases of a run are run with.
fn try_run(run: &Run, cases: Vec<Chosen>, tell: &dyn Fn(Writer)) -> Result<(), Stop> {
    let package = &*run.package;
    let (options, built, root) = (&package.shared.options, &package.built, &package.unit.root);
    // Per program: its cases, and each one's place in the command's order.
    let mut running: Vec<Vec<usize>> = built.iter().map(|_| Vec::new()).collect();
    for (i, chosen) in cases.iter().enumerate() {
        let program = running.get_mut(chosen.program);
        program
            .ok_or("internal: a case of no program".to_owned())?
            .push(i);
    }
    // `cli.test.builds-executables`: when an integration test or a doc
    // test can start a program, the package's executables and tasks are
    // built first, for the runner's `Process` provider.
    let starts = built.iter().zip(&running).any(|(b, running)| {
        b.here && !running.is_empty() && b.wasm.as_deref().is_some_and(starts_programs)
    });
    let programs = if starts {
        let mut rep = Reporter::keeping();
        let programs = build_programs(root, (options.engine, options.release), &mut rep);
        let reports = rep.kept();
        if !reports.is_empty() {
            let mut event = Writer::default();
            event.u8(REPORTS);
            event.bytes.extend(hd_driver::diagnostics::encode(&reports));
            tell(event);
        }
        Some(programs.map_err(|_| Stop::Reported)?)
    } else {
        None
    };
    // The property engine (`std.testing.engine`), built once per toolchain
    // and kept in the cache, when a property case runs.
    let property = if cases.iter().any(|c| c.case.seed.is_some()) {
        let clock = Wall(Instant::now());
        let none = hd_project::MemorySources::default();
        let store = hd_cache::DeferredStore::new(crate::disk_store());
        let host = Host {
            std: package.program.std,
            render_tir: &[],
            sources: &none,
            store: &store,
            clock: &clock,
            executor: crate::executor(),
        };
        Some(hd_driver::engine_wasm(
            &host,
            hd_driver::OptLevel::Optimized,
        )?)
    } else {
        None
    };
    let temps: Vec<TempDirs> = built
        .iter()
        .map(|_| TempDirs::new())
        .collect::<Result<_, _>>()?;
    let mut expected: Vec<Option<String>> = Vec::with_capacity(cases.len());
    let mut host_cases: Vec<Vec<HostCase>> = built.iter().map(|_| Vec::new()).collect();
    for (i, chosen) in cases.into_iter().enumerate() {
        let Chosen {
            program,
            mut case,
            here,
        } = chosen;
        let temp = temps[program].case(i);
        let grants = if here.is_some() {
            crate::caps::test_grants(&run.table, root, &run.flags, &temp)
        } else {
            hd_run::Grants::default()
        };
        case.temp_dir = Some(temp);
        case.frames = Arc::clone(&built[program].classes);
        expected.push(case.expect_panic.clone());
        host_cases[program].push(HostCase {
            case,
            program: here.unwrap_or_default(),
            grants,
        });
    }
    let finish = |p: usize, i: usize, c: &CaseRun| {
        if c.last() {
            temps[p].end(i);
        }
        tell(ended(package, p, i, c, expected[i].as_deref()));
    };
    if options.engine == EngineKind::Node {
        let children = match &programs {
            Some(TestPrograms::Node(children)) => Some(children),
            None => None,
            Some(TestPrograms::Wasmtime(_)) => {
                return Err("internal: Wasmtime child programs on Node".to_owned())?;
            }
        };
        let batch = built
            .iter()
            .zip(&host_cases)
            .enumerate()
            .filter(|(_, (_, cases))| !cases.is_empty())
            .map(|(program, (prog, cases))| {
                Ok(crate::node::BatchProgram {
                    program,
                    wasm: prog.wasm.as_deref().ok_or(NOT_BUILT)?,
                    env: crate::node::TestEnv {
                        cwd: prog.here.then_some(&**root),
                        programs: children.filter(|_| prog.here),
                        wall_ms: run.limits.wall_ms,
                        engine: property.as_deref(),
                    },
                    cases,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        return Ok(crate::node::run_batch(
            &batch,
            options.jobs,
            root,
            &mut |program, position, case| {
                finish(program, running[program][position], &case);
            },
        )?);
    }
    let level = crate::level_of(options.release);
    let session = TestSession::new(
        options.engine,
        level,
        options.jobs,
        programs.as_ref(),
        property.as_deref(),
    )?;
    let mut prepared = Vec::with_capacity(built.len());
    // Stable across body edits. A chunk move can change which pack
    // we search, never which native code Cranelift accepts.
    let mut stable = hd_base::StableHasher::new("test-package");
    stable.bytes(root.as_os_str().as_encoded_bytes());
    let stable = stable.finish();
    for (chunk, (program, running)) in built.iter().zip(&running).enumerate() {
        if running.is_empty() {
            prepared.push(None);
            continue;
        }
        let wasm = program.wasm.as_deref().ok_or(NOT_BUILT.to_owned())?;
        let mut id = hd_base::StableHasher::new("test-chunk");
        id.hash(stable);
        id.str(&program.program);
        id.u64(chunk as u64);
        prepared.push(Some(session.prepare(wasm, program.here, id.finish())?));
    }
    // Every program's cases form one queue, in program then source
    // order, shared by up to `jobs` workers: an atomic index, as in
    // rayon's and Go's test runners. A package of many small test
    // programs uses every worker (#2634), and a worker that drew a
    // slow case does not keep cases others could run (#2633). No case
    // has a known duration to sort by. The program `hd` prints the results
    // in case order whichever worker ends first.
    let envs: Vec<TestEnv<'_>> = built
        .iter()
        .map(|prog| TestEnv {
            cwd: prog.here.then_some(&**root),
            programs: programs.as_ref().filter(|_| prog.here),
            #[cfg(feature = "wasmtime")]
            durable: run.durable,
        })
        .collect();
    let queue: Vec<(usize, usize)> = (host_cases.iter().enumerate())
        .flat_map(|(p, cases)| (0..cases.len()).map(move |k| (p, k)))
        .collect();
    let index_of: Vec<hd_base::HashMap<u32, usize>> = (running.iter().zip(&host_cases))
        .map(|(running, cases)| {
            let tests = cases.iter().map(|c| c.case.test);
            tests.zip(running.iter().copied()).collect()
        })
        .collect();
    let taken = AtomicUsize::new(0);
    let take = || queue.get(taken.fetch_add(1, Ordering::Relaxed)).copied();
    let workers = options.jobs.min(queue.len()).max(1);
    let (tx, rx) = mpsc::channel::<Result<(usize, usize, CaseRun), String>>();
    let mut error = None;
    std::thread::scope(|s| {
        for _ in 0..workers {
            let tx = tx.clone();
            let (envs, session, host_cases, prepared, take, index_of) =
                (&envs, &session, &host_cases, &prepared, &take, &index_of);
            let mut builder = std::thread::Builder::new();
            if let Some(size) = options.engine.worker_stack(level) {
                builder = builder.stack_size(size);
            }
            let worker = builder.spawn_scoped(s, move || {
                // One session run per stretch of one program's cases;
                // the first case of another program starts the next.
                let mut first = take();
                while let Some((p, k)) = first.take() {
                    let Some(ready) = &prepared[p] else { break };
                    let start = std::cell::Cell::new(Some(k));
                    let other = std::cell::Cell::new(None);
                    let next = || {
                        if let Some(k) = start.take() {
                            return Some(k);
                        }
                        match take()? {
                            (q, k) if q == p => Some(k),
                            item => {
                                other.set(Some(item));
                                None
                            }
                        }
                    };
                    let r = session.run(
                        ready,
                        &envs[p],
                        &host_cases[p],
                        &next,
                        run.limits,
                        &mut |c: CaseRun| {
                            if let Some(&i) = index_of[p].get(&c.test) {
                                let _ = tx.send(Ok((p, i, c)));
                            }
                        },
                    );
                    if let Err(e) = r {
                        let _ = tx.send(Err(e));
                    }
                    first = other.take();
                }
            });
            if let Err(spawn_error) = worker {
                error.get_or_insert_with(|| format!("cannot start a test worker: {spawn_error}"));
            }
        }
        drop(tx);
        for msg in rx {
            match msg {
                Ok((p, i, c)) => finish(p, i, &c),
                Err(e) => {
                    error.get_or_insert(e);
                }
            }
        }
    });
    Ok(error.map_or(Ok(()), Err)?)
}

const NOT_BUILT: &str = "internal: a test program was not built";

/// The event of a finished case, or of a row of it: the case at `i` of the
/// chosen ones, in program `p`, which expects the panic `expected`.
fn ended(package: &Package, p: usize, i: usize, c: &CaseRun, expected: Option<&str>) -> Writer {
    let mut w = Writer::default();
    w.u8(CASE);
    w.u32(small(i));
    w.u8(u8::from(c.row.is_some()));
    if let Some((row, rows)) = c.row {
        w.u32(row);
        w.u32(rows);
    }
    w.u64(c.status.cast_unsigned());
    w.u8(u8::from(c.trapped));
    w.str(&c.stderr);
    for text in [
        &c.failure,
        &c.skipped,
        &c.input,
        &c.shrink,
        &c.overruns,
        &c.notice,
    ] {
        put_text(&mut w, text.as_deref());
    }
    w.u8(u8::from(c.panic.is_some()));
    if let Some(panic) = &c.panic {
        w.str(&panic.category);
        w.str(&panic.message);
    }
    // Only a report shows the frames. A stored build finds them by building
    // again, so a panic that the case expects does not ask.
    let shown = c.trapped
        && c.failure.is_none()
        && (expected.is_none() || expected != c.panic.as_ref().map(|p| p.category.as_str()));
    let frames = match (&package.built[p].wasm, shown) {
        (Some(wasm), true) => (package.frames(p))
            .map_or_default(|f| f.lines(wasm, &c.frames, &package.program.sources)),
        _ => Vec::new(),
    };
    put_texts(&mut w, &frames);
    let snapshots: Vec<&str> = c.snapshots.iter().map(|r| r.text.as_str()).collect();
    put_texts(&mut w, &snapshots);
    if !snapshots.is_empty() {
        put_origin(&mut w, package.frames(p));
    }
    w
}

/// Where the lines of a program come from: 0 when nothing says, 1 for the
/// package's own files, and 2 for a doc test, with its path and the source
/// of each of its lines (`cli.test.doc.source`).
fn put_origin(w: &mut Writer, frames: Option<&Frames>) {
    let Some(frames) = frames else {
        w.u8(0);
        return;
    };
    let Some((path, lines)) = &frames.doc else {
        w.u8(1);
        return;
    };
    w.u8(2);
    w.str(path);
    w.len_of(lines);
    for line in lines {
        w.str(&line.file);
        w.u32(line.line);
        w.u8(u8::from(line.comment));
        w.u32(line.shift.cast_unsigned());
    }
}

/// The jobs of `hd test FILE` with `flags`, on this thread, which counts the
/// builds (`crate::take_built`): its first program is built, and one case of
/// it runs, or stops at a program that it could start.
#[cfg(test)]
pub(crate) fn build_and_run(file: &str, flags: &[&str]) {
    let mut job = Writer::default();
    put_text(&mut job, Some(file));
    job.u32(0);
    put_text(&mut job, None);
    job.str(flags[1]);
    job.u8(u8::from(flags.contains(&"--release")));
    put_text(&mut job, None);
    job.u64(0);
    load(&mut Reader::new(&job.bytes)).expect("loads");
    build(&mut Reader::new(&0u32.to_le_bytes())).expect("builds");
    let package = command(|command| Ok(command.package.take())).expect("a command");
    let run = Run {
        package: package.expect("a built package").1,
        limits: ProgramLimits::default(),
        #[cfg(feature = "wasmtime")]
        durable: false,
        table: Vec::new(),
        flags: Vec::new(),
    };
    let chosen = Chosen {
        program: 0,
        case: hd_run::case::TestCase::default(),
        here: Some(file.to_owned()),
    };
    run_cases(&run, vec![chosen], &|_| ());
}

#[cfg(all(test, unix))]
mod stored_build_tests {
    use super::*;
    use hd_testkit::{CountingStore, Scratch};

    /// A package `shop` of `n` modules, each with a `tests:` block, and a
    /// doc test in the first.
    fn package(name: &str, n: usize) -> Scratch {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            name,
        );
        std::fs::create_dir_all(dir.join("src")).expect("src");
        std::fs::write(dir.join("hd.toml"), "[package]\nname = \"shop\"\n").expect("toml");
        for i in 0..n {
            let path = dir.join(format!("src/f{i}/m.hd"));
            std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
            let doc = if i == 0 {
                "## ```hd\n## use pkg.f0.m.{v}\n## assert(v() == 0, \"zero\")\n## ```\n"
            } else {
                ""
            };
            std::fs::write(
                path,
                format!("{doc}pub fn v() -> i32: {i}\n\ntests:\n    it(\"v is {i}\"):\n        assert(v() == {i}, \"v\")\n"),
            )
            .expect("module");
        }
        std::thread::sleep(disk::SETTLE + std::time::Duration::from_millis(200));
        dir
    }

    fn shared() -> Shared {
        Shared {
            options: Options {
                filter: None,
                jobs: crate::default_jobs(),
                engine: EngineKind::Node,
                release: false,
                file: None,
            },
            reuse: None,
        }
    }

    fn unit(root: &Path, file: Option<&str>) -> Unit {
        Unit {
            root: root.to_path_buf(),
            file: file.map(str::to_owned),
            member: None,
            alone: file.is_some(),
        }
    }

    /// Cost Model (#1510): a warm `hd test` with nothing changed takes its
    /// build half with one lookup beside the set's stamp table, at 1
    /// module as at 40: the programs, the
    /// cases and the fingerprints' source parts, as the build made them.
    #[test]
    fn a_warm_test_build_has_constant_lookups_at_any_size() {
        for n in [1, 40] {
            let dir = package(&format!("test-stored-build-{n}"), n);
            // Stamp table, include-source list, stored test build: fixed at
            // either width, with no source/Markdown reads when no includes
            // exist.
            let load = || disk::load_package(&dir).expect("package");
            let (cold, prep) = stored_and_read_back(&load, &unit(&dir, None), 3);
            assert!(cold > n, "{n}: the build looks up");
            // The programs come first, then the count of the cases: each
            // module's and the doc test.
            let cases = small(n + 1).to_le_bytes();
            assert!(prep.plan.windows(4).any(|w| w == cases), "{n}");
        }
    }

    /// Cost Model (#1510): a warm `hd test FILE` of a single-file program
    /// takes its build half with one lookup beside its stamp table too,
    /// though the file reaches
    /// std modules.
    #[test]
    fn a_warm_single_file_test_build_is_one_lookup() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "test-stored-single-file",
        );
        std::fs::write(
            dir.join("alone.hd"),
            include_str!("tests/programs/test_cmd/a_warm_single_file_test_build_is_one_lookup.hd"),
        )
        .expect("file");
        std::thread::sleep(disk::SETTLE + std::time::Duration::from_millis(200));
        let load = || disk::load_file(&dir.join("alone.hd")).expect("file");
        let (cold, _) = stored_and_read_back(&load, &unit(&dir, Some("alone.hd")), 2);
        assert!(cold > 3, "the build looks up");
    }

    /// Builds the tests of `unit`, stores them, and reads them back with
    /// `warm` lookups: the lookups of the build, and what it made.
    fn stored_and_read_back(
        load: &dyn Fn() -> disk::Program,
        unit: &Unit,
        warm: usize,
    ) -> (usize, Prepared) {
        let shared = shared();
        let store = CountingStore::default();
        let find = || stored_build(&load(), unit, &shared.options, &store).expect("a key");
        let (key, client) = find();
        assert!(key.read(&store, client).is_none(), "cold");
        let prep = prepare(&mut load(), unit, &shared, &store);
        let cold = store.gets();
        assert!(prep.built.iter().all(|b| b.frames.is_some()));
        let bytes = encode_prepared(&prep);
        key.write(&store, client, &bytes);
        store.reset();
        let (key, client) = find();
        let read = decode_prepared(&key.read(&store, client).expect("stored")).expect("decodes");
        assert_eq!(store.gets(), warm, "warm");
        assert_eq!(encode_prepared(&read), bytes);
        assert!(read.built.iter().all(|b| b.frames.is_none()));
        (cold, prep)
    }
}

#[cfg(test)]
mod tests {
    use super::{TempDirs, collapse};

    /// All roots reach the same helper. Only one discovery is needed
    /// for those roots, and the unused helper must never be included.
    #[test]
    fn integration_test_files_join_the_unit_tests_program() {
        use hd_project::{MemorySources, SourceEntry, SourceSet};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        struct Counted(MemorySources, AtomicUsize);
        impl SourceSet for Counted {
            fn list(&self) -> Vec<SourceEntry> {
                self.1.fetch_add(1, Ordering::Relaxed);
                self.0.list()
            }
            fn read(&self, path: &str) -> Option<Arc<[u8]>> {
                self.0.read(path)
            }
        }
        hd_testkit::install_parser();
        for n in [1, 64, 512] {
            let mut sources = MemorySources::named("shop");
            sources.insert("src/lib.hd", "");
            for i in 0..n {
                sources.insert(&format!("tests/t{i}.hd"), "use self.common.{expected}\n");
            }
            let store = hd_cache::MemoryStore::default();
            let mut counted = Counted(sources, AtomicUsize::new(0));
            let plan = |s: &Counted| hd_driver::joined_test_programs("shop", s, &|_| false, &store);
            assert_eq!(plan(&counted)[0].keep.len(), n + 1);
            assert_eq!(counted.1.swap(0, Ordering::Relaxed), 1);
            counted.0.insert("tests/common/mod.hd", "");
            counted.0.insert("tests/unread/mod.hd", "");
            let joined = plan(&counted);
            assert_eq!(counted.1.load(Ordering::Relaxed), 2);
            assert_eq!(joined.len(), 1);
            assert!(joined[0].file.is_none());
            assert_eq!(joined[0].keep.len(), n + 2);
            assert!(joined[0].keep.iter().any(|f| f == "tests/common/mod.hd"));
            assert!(!joined[0].keep.iter().any(|f| f == "tests/unread/mod.hd"));
        }
    }

    #[test]
    fn repeated_frames_collapse_into_a_count() {
        let frames = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(collapse(&frames("a b c")), frames("a b c"));
        assert_eq!(
            collapse(&frames("p a a a a t")),
            ["p", "a", "... frame repeated 3 more times", "t"]
        );
        assert_eq!(
            collapse(&frames("a a b")),
            ["a", "... frame repeated 1 more time", "b"]
        );
        assert_eq!(
            collapse(&frames("x a b a b a b a t")),
            [
                "x",
                "a",
                "b",
                "... last 2 frames repeated 2 more times",
                "a",
                "t"
            ]
        );
        // The cycle covers more frames than the repeat inside it.
        assert_eq!(
            collapse(&frames("a a b a a b a a b")),
            ["a", "a", "b", "... last 3 frames repeated 2 more times"]
        );
        let deep = vec!["f".to_owned(); 20_000];
        assert_eq!(
            collapse(&deep),
            ["f", "... frame repeated 19999 more times"]
        );
    }

    /// `cli.test.env.temp-dir`, `.temp-dir.removed`.
    #[test]
    fn each_case_has_its_own_directory_removed_when_it_ends() {
        let dirs = TempDirs::new().expect("a root");
        let other = TempDirs::new().expect("another root");
        assert_ne!(dirs.case(0), dirs.case(1));
        assert_ne!(dirs.case(0), other.case(0));
        std::fs::create_dir_all(dirs.case(0).join("deep")).expect("made");
        std::fs::write(dirs.case(0).join("deep/f"), "x").expect("written");
        std::fs::create_dir_all(dirs.case(1)).expect("made");
        dirs.end(0);
        assert!(!dirs.case(0).exists());
        assert!(dirs.case(1).exists());
        let root = dirs.0.clone();
        drop(dirs);
        assert!(!root.exists());
    }
}
