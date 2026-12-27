//! The compiler's and the engines' half of `hd test`
//! (`docs/compiler/engines-and-test-runner.md` §19): what the program `hd`
//! asks for while its driver and engines are in Rust. One job says what a
//! package's files hold, one builds the test programs that the program wants,
//! one keeps its plan of them, and one runs the cases that it chose, whose
//! results [`tested`] gives as they end, in the order the workers finish in.
//! The doc tests, the plan, the choice of the cases, their judgement, the
//! report, the records of `--affected` and the snapshot updates are hd's
//! (`selfhost/src/command/{test_plan,test}.hd`); `test_jobs.hd` there says what
//! each job holds.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_driver::{Executor, Goal, Host, ResultKey, TestCase};
use hd_project::{Grant, SourceSet as _};
use hd_stages::examples::{DocTest, Wants};

use crate::asked::put_text;
use crate::doc_include::Trace;
use crate::engine::{
    CaseRun, EngineKind, HostCase, ProgramLimits, Snapshot, TestEnv, TestProgram, TestPrograms,
    TestSession,
};
use crate::kept::{self, Holds};
use crate::report::{self, Diag};
use crate::{Wall, disk};

/// How the test programs of a command are built and run.
struct Options {
    /// `--filter PATTERN`, which a build also reads: a program without a
    /// selected case is not built.
    filter: Option<String>,
    jobs: usize,
    engine: EngineKind,
    release: bool,
}

/// One package that `hd test` tests.
struct Unit {
    /// Its program's, which the job before the next build may name too.
    number: usize,
    root: PathBuf,
    /// FILE, as discovery lists it.
    file: Option<String>,
    /// In workspace mode, the member's directory below the workspace root.
    member: Option<String>,
    /// Whether FILE is a single-file program (`FileIn::alone`), whose root
    /// is its directory.
    alone: bool,
    /// The grants of its tests and its tasks.
    grants: Vec<(String, Grant)>,
}

/// What every package of a command shares: its options, and across a
/// workspace the first build's interfaces.
struct Shared {
    options: Options,
    reuse: Option<hd_driver::Reuse>,
}

/// The command that the jobs of this process are for.
struct Command {
    shared: Arc<Shared>,
    /// The packages, each until it is built.
    units: Vec<Option<Unit>>,
    /// The one whose test programs are planned.
    making: Option<Making>,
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

fn put_texts<T: AsRef<str>>(w: &mut Writer, texts: &[T]) {
    w.len_of(texts);
    for text in texts {
        w.str(text.as_ref());
    }
}

fn small(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `tests`: holds the packages that the program has loaded, and how their
/// test programs are built. It answers with the path of this program.
pub(crate) fn hold(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let filter = text(r);
    let (engine, release) = (r.str().to_owned(), flag(r));
    let units: Vec<_> = (0..r.count())
        .map(|_| {
            let number = crate::asked::number(r);
            let unit = Unit {
                number,
                root: PathBuf::from(r.str()),
                file: text(r),
                member: text(r),
                alone: flag(r),
                grants: grants(r),
            };
            Ok(unit)
        })
        .collect::<Result<_, String>>()?;
    crate::asked::whole(r)?;
    let options = Options {
        filter,
        jobs: crate::default_jobs(),
        engine: crate::engine::parse(&engine)?,
        release,
    };
    // `hd` hashes its own program, which is the runner too.
    let hd = std::env::current_exe().map_or(String::new(), |hd| hd.to_string_lossy().into_owned());
    // cost: keep the first build's interfaces across the workspace.
    // Each program still checks its own keys and runs its own cases.
    let reuse = (units.len() > 1).then(hd_driver::Reuse::default);
    *COMMAND.lock().unwrap_or_else(PoisonError::into_inner) = Some(Command {
        shared: Arc::new(Shared { options, reuse }),
        units: units.into_iter().map(Some).collect(),
        making: None,
        package: None,
        events: None,
    });
    let mut out = Writer::default();
    out.str(&hd);
    Ok(out.bytes)
}

/// A package whose test programs the program `hd` plans, between `test build`
/// and `test keep`.
struct Making {
    at: u32,
    shared: Arc<Shared>,
    unit: Unit,
    loaded: disk::Program,
    key: Option<ResultKey>,
    /// What `test programs` built, and the bytes of what it was to build.
    made: Option<(Vec<u8>, disk::Program, Vec<Built>)>,
}

/// A package with its test programs built.
struct Package {
    shared: Arc<Shared>,
    unit: Unit,
    program: disk::Program,
    /// The package as it was loaded: a build gives `program` the files of
    /// its tests.
    loaded: disk::Program,
    /// What was built, as the program `hd` said it ([`Wanted`]).
    wanted: Vec<u8>,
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
        let mut program = self.loaded.clone();
        let store = hd_cache::DeferredStore::new(crate::disk_store());
        let wanted = Wanted::read(&self.wanted);
        make(&mut program, &self.unit, &self.shared, &wanted, &store)
            .1
            .into_iter()
            .zip(&self.built)
            .map(|(b, s)| if b.wasm == s.wasm { b.frames } else { None })
            .collect()
    }
}

/// `test build`: begins with the tests of a package. It answers with the
/// reports of its manifest, and without an error among them with what an
/// earlier run of the same inputs kept, or with what each source file holds.
///
/// A run whose sources and build options are unchanged takes the build half
/// that an earlier one stored (#1510): one lookup, no doc-test skim, no
/// per-module entry. The outcomes are never stored: they depend on
/// capabilities, not only on the sources.
pub(crate) fn build(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = r.u32();
    crate::asked::whole(r)?;
    // The package before has printed its reports.
    crate::join_publishing();
    let (shared, unit) = command(|command| {
        let ran = command.package.take().map(|(_, last)| last.unit.number);
        let stopped = command.making.take().map(|last| last.unit.number);
        ran.into_iter()
            .chain(stopped)
            .for_each(crate::asked::forget);
        let unit = command.units.get_mut(at as usize).and_then(Option::take);
        Ok((Arc::clone(&command.shared), unit))
    })?;
    let unit = unit.ok_or("internal: no such package to test")?;
    let loaded = crate::asked::loaded(unit.number)?;
    let mut out = Writer::default();
    out.bytes
        .extend(hd_driver::diagnostics::encode(&loaded.problems));
    if loaded.problems.iter().any(Diag::is_error) {
        out.u8(0);
        return Ok(out.bytes);
    }
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let key = build_key(&loaded, &unit, &shared.options);
    let stored = kept::read(&loaded, key, Holds::Program, &store).and_then(|b| Stored::read(&b));
    if let Some(stored) = stored {
        crate::publish_last(store);
        out.u8(1);
        out.blob(&stored.wanted);
        out.bytes.extend(stored.planned);
        let package = Arc::new(Package {
            shared,
            unit,
            program: loaded.clone(),
            loaded,
            wanted: stored.wanted,
            built: stored.built,
            again: OnceLock::new(),
        });
        command(|command| {
            command.package = Some((at, package));
            Ok(())
        })?;
        return Ok(out.bytes);
    }
    out.u8(2);
    // Each file's flags from its skim, read only for a changed file.
    let flags = hd_driver::source_flags(&loaded.package, &loaded.sources, &store);
    crate::publish_last(store);
    out.len_of(&flags);
    for file in &flags {
        out.str(&file.path);
        let held = [file.tests_block, file.fences, file.doc_includes];
        out.u8((0..)
            .zip(held)
            .map(|(bit, held)| u8::from(held) << bit)
            .sum());
    }
    let making = Making {
        at,
        shared,
        unit,
        loaded,
        key,
        made: None,
    };
    command(|command| {
        command.making = Some(making);
        Ok(())
    })?;
    Ok(out.bytes)
}

/// The package at `at`, between its jobs.
fn making(at: u32) -> Result<Making, String> {
    command(|command| {
        let making = command.making.take().filter(|making| making.at == at);
        making.ok_or("internal: the package has no plan to make".to_owned())
    })
}

/// `test programs`: builds what the program `hd` wants of a package, and
/// answers with what its plan needs of each program (`Made` of
/// `test_jobs.hd`).
pub(crate) fn programs(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let (at, wanted) = (r.u32(), r.blob().to_vec());
    crate::asked::whole(&r)?;
    let mut making = making(at)?;
    let store = crate::last_store();
    let mut program = making.loaded.clone();
    let (answer, built) = make(
        &mut program,
        &making.unit,
        &making.shared,
        &Wanted::read(&wanted),
        &store,
    );
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4): the program
    // `hd` prints the reports before it asks for a run or ends.
    crate::publish_last(store);
    making.made = Some((wanted, program, built));
    command(|command| {
        command.making = Some(making);
        Ok(())
    })?;
    Ok(answer)
}

/// `test keep`: stores the plan of the programs that `test programs` built,
/// whose cases run next.
pub(crate) fn keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = r.u32();
    let planned = r.rest().to_vec();
    let Making {
        shared,
        unit,
        loaded,
        key,
        made,
        ..
    } = making(at)?;
    let (wanted, program, built) = made.ok_or("internal: the package is not built")?;
    let stored = Stored {
        wanted,
        planned,
        built,
    };
    if key.is_some() {
        let store = crate::last_store();
        let trace = Trace::of(&loaded, &store, unit.file.as_deref());
        kept::write(
            &loaded,
            key,
            Holds::Program,
            &store,
            trace.as_ref(),
            &stored.bytes(),
        );
        crate::publish_last(store);
    }
    let package = Arc::new(Package {
        shared,
        unit,
        program,
        loaded,
        wanted: stored.wanted,
        built: stored.built,
        again: OnceLock::new(),
    });
    command(|command| {
        command.package = Some((at, package));
        Ok(())
    })?;
    Ok(Vec::new())
}

fn grants(r: &mut Reader<'_>) -> Vec<(String, Grant)> {
    (0..r.count())
        .map(|_| (r.str().to_owned(), grant(r)))
        .collect()
}

fn grant(r: &mut Reader<'_>) -> Grant {
    match r.u8() {
        0 => Grant::Deny,
        1 => Grant::All,
        _ => Grant::Scopes((0..r.count()).map(|_| r.str().to_owned()).collect()),
    }
}

/// What the program `hd` wants built (`Wanted` of `test_jobs.hd`).
struct Wanted {
    /// The files that no program holds.
    without: hd_base::HashSet<String>,
    docs: Vec<DocProgram>,
}

/// A doc test's program.
struct DocProgram {
    path: String,
    text: String,
    source: Arc<DocSource>,
}

/// Where the lines of a doc test come from (`cli.test.doc.source`).
struct DocSource {
    path: String,
    /// The files that they come from, below the package's directory.
    files: Vec<String>,
    /// The file and the line of each line.
    lines: Vec<(u32, u32)>,
}

impl DocSource {
    fn line(&self, line: u32) -> Option<(&str, u32)> {
        let &(file, line) = self.lines.get(line.checked_sub(1)? as usize)?;
        Some((self.files.get(file as usize)?, line))
    }
}

impl Wanted {
    fn read(bytes: &[u8]) -> Wanted {
        let r = &mut Reader::new(bytes);
        let without = (0..r.count()).map(|_| r.str().to_owned()).collect();
        let docs = (0..r.count()).map(|_| doc_program(r)).collect();
        Wanted { without, docs }
    }
}

fn doc_program(r: &mut Reader<'_>) -> DocProgram {
    let path = r.str().to_owned();
    let _name = r.str();
    let text = r.str().to_owned();
    let below = |r: &mut Reader<'_>| {
        let _listed = r.str();
        r.str().to_owned()
    };
    let files = (0..r.count()).map(|_| below(r)).collect();
    let line = |r: &mut Reader<'_>| {
        let from = (r.u32(), r.u32());
        let _shift = r.u32();
        from
    };
    let lines = (0..r.count()).map(|_| line(r)).collect();
    let _compile_fail = self::text(r);
    let source = Arc::new(DocSource {
        path: path.clone(),
        files,
        lines,
    });
    DocProgram { path, text, source }
}

/// The key of a package's test build: what the build reads besides the package,
/// the FILE, member and filter, the engine and the pipeline, and the program
/// `hd`, which makes the plan.
fn build_key(program: &disk::Program, unit: &Unit, o: &Options) -> Option<ResultKey> {
    let mut job = hd_base::StableHasher::new("test-build");
    for part in [&unit.file, &unit.member, &o.filter] {
        job.u8(u8::from(part.is_some()));
        job.str(part.as_deref().unwrap_or(""));
    }
    job.u8(u8::from(unit.alone));
    job.hash(hd_base::hash128(hd_stages::HD));
    let pipeline = crate::Pipeline::of(o.engine, o.release);
    job.str(&format!("{:?} {pipeline:?}", o.engine));
    program.key(&program.sources, job)
}

/// What a run keeps of a build without an error.
struct Stored {
    /// What was built ([`Wanted`]).
    wanted: Vec<u8>,
    /// The reports and the plan of the program `hd`, which reads them.
    planned: Vec<u8>,
    /// Without the frames, which are left to [`Package::frames`].
    built: Vec<Built>,
}

impl Stored {
    fn bytes(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.blob(&self.wanted);
        w.blob(&self.planned);
        w.len_of(&self.built);
        for b in &self.built {
            w.u8(u8::from(b.wasm.is_some()));
            if let Some(wasm) = &b.wasm {
                w.blob(wasm);
            }
            w.u8(u8::from(b.here));
            w.str(&b.file);
            w.str(&b.classes);
        }
        w.bytes
    }

    /// `None` when the bytes do not decode.
    fn read(bytes: &[u8]) -> Option<Stored> {
        let mut r = Reader::new(bytes);
        let (wanted, planned) = (r.blob().to_vec(), r.blob().to_vec());
        let built = (0..r.count())
            .map(|_| Built {
                wasm: flag(&mut r).then(|| r.blob().to_vec()),
                here: flag(&mut r),
                file: r.str().to_owned(),
                frames: None,
                classes: r.str().into(),
            })
            .collect();
        (r.ok() && r.at_end()).then_some(Stored {
            wanted,
            planned,
            built,
        })
    }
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
    /// The integration test file or the doc test, of the test root; empty
    /// for the unit tests.
    file: String,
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
    /// Where the lines of a doc test come from.
    doc: Option<Arc<DocSource>>,
    /// A workspace member's directory, which its files start with.
    member: Option<String>,
}

impl Frames {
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
                    Some(doc) if doc.path == file => {
                        let (file, line) = doc.line(line)?;
                        (file.to_owned(), line)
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

/// `flow.panic.report.fallback` and `.fix`: the panic site's integer type
/// is a literal's `usize` default; `local` is the binding it reads.
pub(crate) fn fallback_note(local: Option<&str>) -> String {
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

/// A doc test's program, added to the sources at `path`.
pub(crate) struct Doc {
    pub(crate) path: String,
    pub(crate) test: DocTest,
}

impl Doc {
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
    for read in sources.documentation(wants, &files) {
        match read {
            Ok(found) => out.extend(found.tests.iter().cloned()),
            Err(error) => errors.push((*error).clone()),
        }
    }
    if errors.is_empty() {
        let docs = out.into_iter().enumerate().map(|(n, test)| Doc {
            path: format!("tests/$doc{n}.hd"),
            test,
        });
        Ok(docs.collect())
    } else {
        report::relocate(&mut errors, |path| sources.display(path));
        Err(errors)
    }
}

/// The files that a package's builds read, each once.
#[derive(Default)]
struct Files {
    places: hd_base::HashMap<String, u32>,
    rows: Writer,
}

impl Files {
    /// The place of file `i` of `out`. The hash of its text is its skim's,
    /// else its text's.
    fn place(&mut self, out: &hd_driver::Output, i: usize) -> u32 {
        let file = &out.files[i];
        if let Some(at) = self.places.get(file) {
            return *at;
        }
        let at = small(self.places.len());
        self.places.insert(file.clone(), at);
        self.rows.str(file);
        let skimmed = out.source_hashes.get(i).copied().flatten();
        self.rows.hash(skimmed.unwrap_or_else(|| {
            hd_base::hash128(out.texts.get(i).map_or("", |text| text).as_bytes())
        }));
        at
    }
}

/// Builds what is `wanted` of the package `program`: the answer of `test
/// programs`, and the modules. The sources of `program` lose the files that no
/// program holds and gain the doc tests.
///
/// cost: the builds, and a step for each file and case of one.
fn make(
    program: &mut disk::Program,
    unit: &Unit,
    shared: &Shared,
    wanted: &Wanted,
    store: &dyn hd_cache::CacheStore,
) -> (Vec<u8>, Vec<Built>) {
    let o = &shared.options;
    // Every source file, which `[host]` resolves against, with those that no
    // test program holds.
    let every = program.sources.clone();
    program.sources.retain(|p| !wanted.without.contains(p));
    for doc in &wanted.docs {
        program.sources.add_synthetic(&doc.path, &doc.text);
    }
    let by_path: hd_base::HashMap<&str, _> = (wanted.docs.iter())
        .map(|doc| (doc.path.as_str(), &doc.source))
        .collect();
    let docs: Vec<String> = wanted.docs.iter().map(|doc| doc.path.clone()).collect();
    let tested = hd_driver::Tested {
        only: unit.file.as_deref(),
        docs: &docs,
        joined: unit.file.is_none(),
    };
    let specs = hd_driver::test_programs(&program.package, &program.sources, &tested, store);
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
    let mut files = Files::default();
    let mut answer = Writer::default();
    answer.len_of(&specs);
    let mut built: Vec<Built> = Vec::new();
    // The programs' modules, each kept once for their panic frames.
    let mut positions = hd_driver::PositionPool::default();
    for spec in specs {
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
            module: spec.module,
            filter: o.filter.clone(),
        };
        let mut out = hd_driver::build_packages(&host, &program.package, &packages, &goal);
        crate::note_built(&out);
        put_made(
            &mut answer,
            &mut files,
            &mut out,
            spec.file.as_deref(),
            program,
        );
        // Only a property case reads the classes, once per program.
        let property = out.tests.iter().any(|c| c.kind.starts_with("it_prop"));
        let positions = Arc::new(out.positions(&mut positions));
        let doc = spec.file.as_deref().and_then(|path| by_path.get(path));
        // The program, or each of its chunks (§19.1), with the same sources
        // and environment; each reads its own line table.
        let modules: Vec<Option<Vec<u8>>> = if out.chunks.is_empty() {
            vec![out.wasm]
        } else {
            out.chunks.into_iter().map(Some).collect()
        };
        answer.len_of(&modules);
        for wasm in modules {
            put_needs(&mut answer, wasm.as_deref().filter(|_| spec.here));
            let frames = Frames {
                positions: Arc::clone(&positions),
                table: OnceLock::new(),
                doc: doc.map(|doc| Arc::clone(doc)),
                member: unit.member.clone(),
            };
            let classes = match &wasm {
                Some(wasm) if property => frames.classes(wasm).into(),
                _ => Arc::default(),
            };
            built.push(Built {
                wasm,
                here: spec.here,
                file: spec.file.clone().unwrap_or_default(),
                frames: Some(frames),
                classes,
            });
        }
    }
    let mut all = Writer::default();
    all.u32(small(files.places.len()));
    all.bytes.extend(files.rows.bytes);
    all.bytes.extend(answer.bytes);
    (all.bytes, built)
}

/// What the compiler says of the program `file` besides its modules
/// (`Compiled` of `test_jobs.hd`).
fn put_made(
    w: &mut Writer,
    files: &mut Files,
    out: &mut hd_driver::Output,
    file: Option<&str>,
    program: &disk::Program,
) {
    put_text(w, file);
    let mut reports = report::from_output(out, program.as_written.as_deref());
    reports.append(&mut out.ungranted);
    w.bytes.extend(hd_driver::diagnostics::encode(&reports));
    w.hash(out.toolchain);
    w.hash(out.pipeline);
    w.len_of(&out.files);
    for i in 0..out.files.len() {
        w.u32(files.place(out, i));
    }
    // A program of its own reads all of its files.
    let own = if file.is_none() { out.files.len() } else { 0 };
    w.u32(small(own));
    for i in 0..own {
        let reached = out.uses.get(i).map_or(&[][..], Vec::as_slice);
        w.len_of(reached);
        for &file in reached {
            w.u32(small(file));
        }
    }
    w.len_of(&out.tests);
    for case in &out.tests {
        put_case(w, case);
    }
    let needs = if file.is_none() {
        &out.case_needs[..]
    } else {
        &[]
    };
    w.len_of(needs);
    for (file, names) in needs {
        w.str(file);
        put_texts(w, names);
    }
}

/// A case as the compiler finds it (`Case` of `test_jobs.hd`): the program `hd`
/// says where it is told, what it has recorded and where it runs.
fn put_case(w: &mut Writer, case: &TestCase) {
    // A split program's case runs in its chunk's.
    w.u32(case.chunk);
    for text in [&case.file, &case.name, &case.kind] {
        w.str(text);
    }
    w.u32(case.line);
    for text in [&case.ignore, &case.expect_panic] {
        put_text(w, text.as_deref());
    }
    w.u8(u8::from(case.run.is_some()));
    if let Some((test, init)) = case.run {
        w.u32(test);
        w.u32(init);
    }
    w.u8(0);
    w.str("");
    w.u32(0);
    put_text(w, None);
}

/// What the module `wasm` needs of the program that starts it (`Program` of
/// `test_jobs.hd`): the host traits, and the source paths of each package host
/// trait. No cases of a program without one run when a need is denied
/// (`cli.cap.total.test`).
fn put_needs(w: &mut Writer, wasm: Option<&[u8]>) {
    w.str("");
    put_text(w, None);
    let needs = wasm.map(|wasm| {
        let contract = crate::host_contract(wasm)?;
        let imports = hd_run::module_imports(wasm).map_err(|e| format!("the built module: {e}"))?;
        Ok::<_, String>((hd_run::needs(&imports), contract))
    });
    let (fault, needs, contract) = match needs {
        None => (None, Vec::new(), None),
        Some(Ok((needs, contract))) => (None, needs, contract),
        Some(Err(why)) => (Some(why), Vec::new(), None),
    };
    put_text(w, fault.as_deref());
    put_texts(w, &needs);
    let traits = contract.iter().flat_map(|c| &c.interfaces);
    let traits: Vec<_> = traits.filter(|i| !i.handle).collect();
    w.len_of(&traits);
    for interface in traits {
        put_texts(w, &interface.selectors);
    }
    w.u32(0);
}

/// The package's executables and tasks, which the program `hd` had built, for
/// the test runner's `Process` provider (`cli.test.process`,
/// `cli.test.process.tasks`).
fn children(r: &mut Reader<'_>, directory: &Path) -> Result<Vec<TestProgram>, String> {
    (0..r.count())
        .map(|_| {
            let name = r.str().to_owned();
            let wasm = crate::asked::module(r)?.wasm;
            #[cfg_attr(not(feature = "wasmtime"), expect(unused_variables))]
            let engine = crate::asked::engine(r)?;
            let table = grants(r);
            #[cfg_attr(not(feature = "wasmtime"), expect(unused_variables))]
            let (providers, c) = crate::asked::run::providers(r);
            Ok(TestProgram {
                name,
                wasm,
                grants: crate::caps::grants(&table, directory, &[]),
                providers,
                #[cfg(feature = "wasmtime")]
                c,
                #[cfg(feature = "wasmtime")]
                engine,
            })
        })
        .collect()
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
    flags: Vec<(String, Grant)>,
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
    // A durable run is Wasmtime's.
    #[cfg_attr(not(feature = "wasmtime"), expect(unused_variables))]
    let durable = flag(r);
    let limits = ProgramLimits {
        wall_ms: flag(r).then(|| r.u64()),
    };
    let flags = grants(r);
    let root = package.unit.root.clone();
    let children = flag(r).then(|| children(r, &root)).transpose()?;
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
    // cost: one thread for each run of test cases.
    std::thread::Builder::new()
        .stack_size(hd_sched::pool::WORKER_STACK)
        .spawn(move || {
            // The reports of the build are printed (`crate::publish_last`).
            crate::join_publishing();
            // The program has ended when nothing hears of the cases.
            let tell = |event: Writer| drop(tell.send(event.bytes));
            run_cases(&run, children, cases, &tell);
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
const FAILED: u8 = 2;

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

fn run_cases(
    run: &Run,
    children: Option<Vec<TestProgram>>,
    cases: Vec<Chosen>,
    tell: &dyn Fn(Writer),
) {
    if let Err(why) = try_run(run, children, cases, tell) {
        let mut event = Writer::default();
        event.u8(FAILED);
        event.str(&why);
        tell(event);
    }
}

/// What the cases of a run are run with.
fn try_run(
    run: &Run,
    children: Option<Vec<TestProgram>>,
    cases: Vec<Chosen>,
    tell: &dyn Fn(Writer),
) -> Result<(), String> {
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
    let programs = children
        .map(|children| TestPrograms::new(options.engine, children, root))
        .transpose()?;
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
            crate::caps::test_grants(&package.unit.grants, root, &run.flags, &temp)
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
        return crate::node::run_batch(
            &batch,
            options.jobs,
            root,
            &mut |program, position, case| {
                finish(program, running[program][position], &case);
            },
        );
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
        id.str(&program.file);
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
    error.map_or(Ok(()), Err)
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
    w
}

/// The job that builds the tests of `hd test FILE` for `engine` in the package
/// `root`, on this thread, which counts the builds (`crate::take_built`).
#[cfg(test)]
pub(crate) fn build_tests(root: &Path, file: &str, engine: &str, release: bool) {
    let program = disk::load_package(root).expect("package");
    let unit = Unit {
        number: crate::asked::keep(program),
        root: root.to_path_buf(),
        file: Some(file.to_owned()),
        member: None,
        alone: false,
        grants: Vec::new(),
    };
    let options = Options {
        filter: None,
        jobs: crate::default_jobs(),
        engine: crate::engine::parse(engine).expect("an engine"),
        release,
    };
    *COMMAND.lock().unwrap_or_else(PoisonError::into_inner) = Some(Command {
        shared: Arc::new(Shared {
            options,
            reuse: None,
        }),
        units: vec![Some(unit)],
        making: None,
        package: None,
        events: None,
    });
    build(&mut Reader::new(&0u32.to_le_bytes())).expect("begins");
    let mut wanted = Writer::default();
    wanted.u32(0);
    // Nothing is left out, and there is no doc test.
    wanted.blob(&[0; 8]);
    programs(Reader::new(&wanted.bytes)).expect("builds");
}

#[cfg(all(test, unix))]
mod stored_build_tests {
    use super::*;
    use hd_testkit::{CountingStore, Scratch};

    /// A package `shop` of `n` modules, each with a `tests:` block.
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
            std::fs::write(
                path,
                format!("pub fn v() -> i32: {i}\n\ntests:\n    it(\"v is {i}\"):\n        assert(v() == {i}, \"v\")\n"),
            )
            .expect("module");
        }
        dir
    }

    fn shared() -> Shared {
        Shared {
            options: Options {
                filter: None,
                jobs: crate::default_jobs(),
                engine: EngineKind::Node,
                release: false,
            },
            reuse: None,
        }
    }

    fn unit(root: &Path, file: Option<&str>) -> Unit {
        Unit {
            number: 0,
            root: root.to_path_buf(),
            file: file.map(str::to_owned),
            member: None,
            alone: file.is_some(),
            grants: Vec::new(),
        }
    }

    /// Cost Model (#1510): a warm `hd test` with nothing changed takes its
    /// build half with one lookup, at 1 module as at 40, and reads no source.
    #[test]
    fn a_warm_test_build_has_constant_lookups_at_any_size() {
        for n in [1, 40] {
            let dir = package(&format!("test-stored-build-{n}"), n);
            let load = || disk::load_package(&dir).expect("package");
            let cold = stored_and_read_back(&load, &unit(&dir, None));
            assert!(cold > n, "{n}: the build looks up");
        }
    }

    /// Cost Model (#1510): a warm `hd test FILE` of a single-file program
    /// takes its build half with one lookup too, though the file reaches std
    /// modules.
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
        let load = || disk::load_file(&dir.join("alone.hd")).expect("file");
        let cold = stored_and_read_back(&load, &unit(&dir, Some("alone.hd")));
        assert!(cold > 3, "the build looks up");
    }

    /// Builds the tests of `unit`, keeps them, and reads them back with one
    /// lookup: the lookups of the build.
    fn stored_and_read_back(load: &dyn Fn() -> disk::Program, unit: &Unit) -> usize {
        let shared = shared();
        let store = CountingStore::default();
        let find = |program: &disk::Program| {
            let key = build_key(program, unit, &shared.options);
            assert!(key.is_some(), "a key");
            (key, kept::read(program, key, Holds::Program, &store))
        };
        let (key, none) = find(&load());
        assert!(none.is_none(), "cold");
        let mut program = load();
        let wanted = vec![0; 8];
        let (_, built) = make(&mut program, unit, &shared, &Wanted::read(&wanted), &store);
        let cold = store.gets();
        assert!(built.iter().all(|b| b.frames.is_some()));
        let bytes = Stored {
            wanted,
            planned: vec![1],
            built,
        }
        .bytes();
        let trace = Trace::of(&load(), &store, unit.file.as_deref());
        kept::write(
            &program,
            key,
            Holds::Program,
            &store,
            trace.as_ref(),
            &bytes,
        );
        let program = load();
        store.reset();
        let read = find(&program).1.and_then(|kept| Stored::read(&kept));
        let read = read.expect("kept");
        assert_eq!(store.gets(), 1, "warm");
        assert_eq!(read.bytes(), bytes);
        assert!(read.built.iter().all(|b| b.frames.is_none()));
        cold
    }
}

#[cfg(test)]
mod tests {
    use super::{TempDirs, collapse};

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
