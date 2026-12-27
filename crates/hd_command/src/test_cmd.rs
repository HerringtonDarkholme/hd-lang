//! The compiler's and the engines' half of `hd test`
//! (`docs/compiler/engines-and-test-runner.md` §19): what the program `hd`
//! asks for while its driver and engines are in Rust. One job says what a
//! package's files hold, one builds the test programs that the program wants,
//! one keeps its plan of them, and two say what names their panics.
//! `test_run.rs` runs their cases. All else is hd's
//! (`selfhost/src/command/{test_plan,test,test_run}.hd`); `test_jobs.hd` and
//! `test_run.hd` there say what each job holds.

#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_driver::{Executor, Goal, Host, TestCase};
use hd_project::SourceSet as _;

use crate::asked::put_text;
use crate::engine::EngineKind;
use crate::report;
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
}

static COMMAND: Mutex<Option<Command>> = Mutex::new(None);

/// Runs `then` on the command of this process.
fn command<T>(then: impl FnOnce(&mut Command) -> Result<T, String>) -> Result<T, String> {
    let mut command = COMMAND.lock().unwrap_or_else(PoisonError::into_inner);
    then(command.as_mut().ok_or("internal: no test command")?)
}

pub(crate) fn flag(r: &mut Reader<'_>) -> bool {
    r.u8() == 1
}

pub(crate) fn text(r: &mut Reader<'_>) -> Option<String> {
    flag(r).then(|| r.str().to_owned())
}

pub(crate) fn put_texts<T: AsRef<str>>(w: &mut Writer, texts: &[T]) {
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
    /// What `test programs` built, and the bytes of what it was to build.
    made: Option<(Vec<u8>, disk::Program, Vec<Built>)>,
}

/// A package with its test programs built.
pub(crate) struct Package {
    shared: Arc<Shared>,
    unit: Unit,
    program: disk::Program,
    /// The package as it was loaded: a build gives `program` the files of
    /// its tests.
    loaded: disk::Program,
    /// What was built, as the program `hd` said it ([`Wanted`]).
    wanted: Vec<u8>,
    pub(crate) built: Vec<Built>,
    /// The frames of a stored build's programs, built again on the first
    /// panic that asks for them.
    again: OnceLock<Vec<Option<Frames>>>,
}

impl Package {
    pub(crate) fn root(&self) -> &std::path::Path {
        &self.unit.root
    }

    pub(crate) fn std(&self) -> &'static hd_driver::StandardLibrary {
        self.program.std
    }

    #[cfg(feature = "wasmtime")]
    pub(crate) fn release(&self) -> bool {
        self.shared.options.release
    }

    /// What names the panics of program `p`. A program whose module differs
    /// when it is built again names none.
    fn frames(&self, p: usize) -> Option<&Frames> {
        let kept = self.built.get(p)?.frames.as_ref();
        kept.or_else(|| self.again.get_or_init(|| self.rebuilt()).get(p)?.as_ref())
    }

    fn rebuilt(&self) -> Vec<Option<Frames>> {
        let mut program = self.loaded.clone();
        let store = crate::last_store();
        let wanted = Wanted::read(&self.wanted);
        make(&mut program, &self.unit, &self.shared, &wanted, &store)
            .1
            .into_iter()
            .zip(&self.built)
            .map(|(b, s)| if b.wasm == s.wasm { b.frames } else { None })
            .collect()
    }
}

/// Takes the package at `at`: the one before it has ended.
fn begin(at: u32) -> Result<(Arc<Shared>, Unit, disk::Program), String> {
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
    Ok((shared, unit, loaded))
}

/// `test kept`: takes the programs of a package that an earlier run built and
/// kept, as the program `hd` wanted them, and says whether they are there.
pub(crate) fn kept(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = r.u32();
    let place = crate::asked::cache::place(r);
    let wanted = r.blob().to_vec();
    crate::asked::whole(r)?;
    let store = crate::last_store();
    let built = place.read(&store).and_then(|bytes| read_built(&bytes));
    crate::publish_last(store);
    let mut out = Writer::default();
    out.u8(built.is_some().into());
    if let Some(built) = built {
        let (shared, unit, loaded) = begin(at)?;
        let package = Arc::new(Package {
            shared,
            unit,
            program: loaded.clone(),
            loaded,
            wanted,
            built,
            again: OnceLock::new(),
        });
        command(|command| {
            command.package = Some((at, package));
            Ok(())
        })?;
    }
    Ok(out.bytes)
}

/// `test build`: begins to build the tests of a package. It answers with what
/// each source file holds, from its skim, read only for a changed file.
pub(crate) fn build(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = r.u32();
    crate::asked::whole(r)?;
    let (shared, unit, loaded) = begin(at)?;
    let store = crate::last_store();
    let flags = hd_driver::source_flags(&loaded.package, &loaded.sources, &store);
    crate::publish_last(store);
    let mut out = Writer::default();
    put_flags(&mut out, &flags);
    let making = Making {
        at,
        shared,
        unit,
        loaded,
        made: None,
    };
    command(|command| {
        command.making = Some(making);
        Ok(())
    })?;
    Ok(out.bytes)
}

/// The flags of a package's files, as `Flags` of `doc_tests.hd` is read.
pub(crate) fn put_flags(out: &mut Writer, flags: &[hd_driver::SourceFlags]) {
    out.len_of(flags);
    for file in flags {
        out.str(&file.path);
        let held = [file.tests_block, file.fences, file.doc_includes];
        out.u8((0..)
            .zip(held)
            .map(|(bit, held)| u8::from(held) << bit)
            .sum());
    }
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

/// `test keep`: holds the programs that `test programs` built, whose cases run
/// next, and keeps them for the next run.
pub(crate) fn keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = r.u32();
    let place = crate::asked::cache::maybe(r);
    crate::asked::whole(r)?;
    let Making {
        shared,
        unit,
        loaded,
        made,
        ..
    } = making(at)?;
    let (wanted, program, built) = made.ok_or("internal: the package is not built")?;
    if place.is_some() {
        let store = crate::last_store();
        crate::asked::cache::put(place, &loaded, &store, &built_bytes(&built));
        crate::publish_last(store);
    }
    let package = Arc::new(Package {
        shared,
        unit,
        program,
        loaded,
        wanted,
        built,
        again: OnceLock::new(),
    });
    command(|command| {
        command.package = Some((at, package));
        Ok(())
    })?;
    Ok(Vec::new())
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

/// Built programs as a run keeps them, without the frames, which are left to
/// [`Package::frames`].
fn built_bytes(built: &[Built]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(built);
    for b in built {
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

/// None when `bytes` do not decode.
fn read_built(bytes: &[u8]) -> Option<Vec<Built>> {
    let mut r = Reader::new(bytes);
    let built = (0..r.count())
        .map(|_| Built {
            wasm: flag(&mut r).then(|| r.blob().to_vec()),
            here: flag(&mut r),
            file: r.str().to_owned(),
            frames: None,
            classes: r.str().into(),
        })
        .collect();
    (r.ok() && r.at_end()).then_some(built)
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
pub(crate) struct Built {
    pub(crate) wasm: Option<Vec<u8>>,
    /// Whether it holds integration tests or a doc test, which run with the
    /// package directory as their working directory and a closed standard
    /// input (`cli.test.env.cwd`, `cli.test.env.stdin`); a unit test has
    /// none.
    pub(crate) here: bool,
    /// The integration test file or the doc test, of the test root; empty
    /// for the unit tests.
    pub(crate) file: String,
    /// What names its panics' frames, when it was built.
    frames: Option<Frames>,
    /// Its frame classes (`Positions::classes`), which a property
    /// failure's origin reads (`std-testing.prop.origin`): computed when a
    /// property case is built, and stored with the build.
    pub(crate) classes: Arc<str>,
}

/// What names one program's panic frames (`cli.test.report.frame`): what its
/// build knows of its bodies, and its line table, which is placed in the
/// sources at the program's first trap and shared by every case after it
/// (`crates/hd_wasm/DESIGN.md` §15.9, Q2).
pub(crate) struct Frames {
    positions: std::sync::Arc<hd_driver::Positions>,
    table: std::sync::OnceLock<Result<hd_run::frames::LineTable, String>>,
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
        let table = self.table.get_or_init(|| {
            let placed = self.positions.section(wasm, &|file| src.display(file))?;
            hd_run::frames::LineTable::parse(wasm)?.placed(&placed)
        });
        let table = match table {
            Ok(table) => table,
            Err(why) => return vec![format!("note: its frames have no lines: {why}")],
        };
        let doc = (self.doc.as_ref()).map(|doc| (src.display(&doc.path), doc));
        let lines: Vec<String> = table
            .resolved(raw)
            .into_iter()
            .filter_map(|(file, name, line)| {
                let (file, line) = match &doc {
                    Some((path, doc)) if *path == file => {
                        let (file, line) = doc.line(line)?;
                        (file.to_owned(), line)
                    }
                    _ => (file, line),
                };
                let file = match &self.member {
                    Some(m) => format!("{m}/{file}"),
                    None => file,
                };
                Some(format!("{file}:{line} {name}"))
            })
            .collect();
        let mut lines = collapse(&lines);
        lines.extend(table.fallback(raw).map(fallback_note));
        lines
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
                Some(wasm) if property => positions.classes(wasm),
                _ => Ok(String::new()),
            };
            // The program has no error, so its line table reads.
            let classes = classes.unwrap_or_else(|why| panic!("internal: {why}"));
            built.push(Built {
                wasm,
                here: spec.here,
                file: spec.file.clone().unwrap_or_default(),
                frames: Some(frames),
                classes: classes.into(),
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

/// The package at `at`, whose cases run.
pub(crate) fn package(at: u32) -> Result<Arc<Package>, String> {
    command(|command| {
        let package = command.package.as_ref().filter(|(k, _)| *k == at);
        let (_, package) = package.ok_or("internal: the package is not built")?;
        Ok(Arc::clone(package))
    })
}

/// `test classes`: the frame classes of each program of a package.
pub(crate) fn classes(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package(r.u32())?;
    crate::asked::whole(r)?;
    let mut out = Writer::default();
    let classes: Vec<_> = package.built.iter().map(|b| &*b.classes).collect();
    put_texts(&mut out, &classes);
    Ok(out.bytes)
}

/// `test frames`: the lines of a panic's frames in a program of a package. A
/// stored build finds them by building again.
pub(crate) fn frames(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package(r.u32())?;
    let program = r.u32() as usize;
    let trap: Vec<_> = (0..r.count()).map(|_| (r.u32(), r.u32())).collect();
    crate::asked::whole(&r)?;
    let wasm = package.built.get(program).and_then(|b| b.wasm.as_deref());
    let lines = match (wasm, package.frames(program)) {
        (Some(wasm), Some(frames)) => frames.lines(wasm, &trap, &package.program.sources),
        _ => Vec::new(),
    };
    let mut out = Writer::default();
    put_texts(&mut out, &lines);
    Ok(out.bytes)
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
        let store = CountingStore::default();
        let place = hd_driver::CachePlace::new(hd_base::Hash128(1), hd_base::Hash128(2), true);
        let mut program = load();
        let wanted = Wanted::read(&[0; 8]);
        let (_, built) = make(&mut program, unit, &shared(), &wanted, &store);
        let cold = store.gets();
        assert!(built.iter().all(|b| b.frames.is_some()));
        let bytes = built_bytes(&built);
        crate::asked::cache::put(Some(place), &program, &store, &bytes);
        store.reset();
        let read = place.read(&store).and_then(|kept| read_built(&kept));
        let read = read.expect("kept");
        assert_eq!(store.gets(), 1, "warm");
        assert_eq!(built_bytes(&read), bytes);
        assert!(read.iter().all(|b| b.frames.is_none()));
        cold
    }
}

#[cfg(test)]
mod tests {
    use super::collapse;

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
}
