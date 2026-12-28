//! The compiler's and the engines' half of `hd test`
//! (`docs/compiler/engines-and-test-runner.md` §19): what the program `hd`
//! asks for while its driver and engines are in Rust. One job says what a
//! package's files hold, one builds the test programs that the program wants,
//! two keep them for the next run and take them, and two say what names their
//! panics.
//! `test_run.rs` runs their cases. All else is hd's
//! (`selfhost/src/command/{test_plan,test,test_run}.hd`); `test_jobs.hd` and
//! `test_run.hd` there say what each job holds.

#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_driver::{Goal, Host, TestCase};
use hd_project::SourceSet as _;

use crate::asked::put_text;
use crate::engine::EngineKind;
use crate::report;
use crate::{Wall, disk};

/// A package whose tests are built, and how (`put_asked` of `test_jobs.hd`).
struct Asked {
    /// Its program's, which the job before the next build may name too.
    number: usize,
    root: PathBuf,
    /// FILE, as discovery lists it.
    file: Option<String>,
    /// `--filter PATTERN`: a program without a selected case is not built.
    filter: Option<String>,
    engine: EngineKind,
    release: bool,
    /// Whether the unit tests' program is split into chunks (§19.1).
    chunks: bool,
    /// Whether the command tests other packages too.
    many: bool,
    wanted: Wanted,
}

impl Asked {
    fn read(r: &mut Reader<'_>) -> Result<Asked, String> {
        Ok(Asked {
            number: crate::asked::number(r),
            root: PathBuf::from(r.str()),
            file: text(r),
            filter: text(r),
            engine: crate::asked::build::engine(r)?,
            release: flag(r),
            chunks: flag(r),
            many: flag(r),
            wanted: Wanted::read(r.blob()),
        })
    }
}

/// `hd`: the path of this program, which hashes it: it is the runner too.
pub(crate) fn hd() -> Vec<u8> {
    let hd = std::env::current_exe().unwrap_or_default();
    let mut out = Writer::default();
    out.str(&hd.to_string_lossy());
    out.bytes
}

/// The interfaces of the first build, across a workspace.
///
/// cost: each program still checks its own keys and runs its own cases.
static REUSE: LazyLock<hd_driver::Reuse> = LazyLock::new(hd_driver::Reuse::default);

/// The package that was built last, whose cases run.
static PACKAGE: Mutex<Option<Arc<Package>>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<Arc<Package>>> {
    PACKAGE.lock().unwrap_or_else(PoisonError::into_inner)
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

/// A package with its test programs built.
pub(crate) struct Package {
    asked: Asked,
    program: disk::Program,
    /// The package as it was loaded: a build gives `program` the files of
    /// its tests.
    loaded: disk::Program,
    pub(crate) built: Vec<Built>,
    /// The frames of a stored build's programs, built again on the first
    /// panic that asks for them.
    again: OnceLock<Vec<Option<Frames>>>,
}

impl Package {
    pub(crate) fn root(&self) -> &std::path::Path {
        &self.asked.root
    }

    pub(crate) fn std(&self) -> &'static hd_driver::StandardLibrary {
        self.program.std
    }

    #[cfg(feature = "wasmtime")]
    pub(crate) fn release(&self) -> bool {
        self.asked.release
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
        make(&mut program, &self.asked, &store)
            .1
            .into_iter()
            .zip(&self.built)
            .map(|(b, s)| if b.wasm == s.wasm { b.frames } else { None })
            .collect()
    }
}

/// Holds a package that was built, or takes one that an earlier run kept.
fn hold(asked: Asked, program: disk::Program, loaded: disk::Program, built: Vec<Built>) {
    *held() = Some(Arc::new(Package {
        asked,
        program,
        loaded,
        built,
        again: OnceLock::new(),
    }));
}

/// The program of `asked`; the package before it has ended.
fn begin(asked: &Asked) -> Result<disk::Program, String> {
    if let Some(last) = held().take() {
        crate::asked::forget(last.asked.number);
    }
    crate::asked::loaded(asked.number)
}

/// `test kept`: takes the programs of a package that an earlier run built and
/// kept, as the program `hd` wanted them, and says whether they are there.
pub(crate) fn kept(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let asked = Asked::read(r)?;
    let place = crate::asked::cache::place(r);
    crate::asked::whole(r)?;
    let store = crate::last_store();
    let built = place.read(&store).and_then(|bytes| read_built(&bytes));
    crate::publish_last(store);
    let there = built.is_some();
    if let Some(built) = built {
        let loaded = begin(&asked)?;
        hold(asked, loaded.clone(), loaded, built);
    }
    Ok(vec![there.into()])
}

/// `test flags`: what each source file of a program holds, from its skim, read
/// only for a changed file.
pub(crate) fn flags(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let program = crate::asked::loaded(crate::asked::number(r))?;
    crate::asked::whole(r)?;
    let store = crate::last_store();
    let flags = hd_driver::source_flags(&program.package, &program.sources, &store);
    crate::publish_last(store);
    let mut out = Writer::default();
    put_flags(&mut out, &flags);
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

/// `test programs`: builds what the program `hd` wants of a package, whose
/// cases run next, and answers with what its plan needs of each program
/// (`Made` of `test_jobs.hd`).
pub(crate) fn programs(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let asked = Asked::read(&mut r)?;
    crate::asked::whole(&r)?;
    let loaded = begin(&asked)?;
    let store = crate::last_store();
    let mut program = loaded.clone();
    let (answer, built) = make(&mut program, &asked, &store);
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4): the program
    // `hd` prints the reports before it asks for a run or ends.
    crate::publish_last(store);
    hold(asked, program, loaded, built);
    Ok(answer)
}

/// `test keep`: keeps the programs that `test programs` built for the next
/// run.
pub(crate) fn keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let place = crate::asked::cache::place(r);
    crate::asked::whole(r)?;
    let package = package()?;
    let store = crate::last_store();
    let bytes = built_bytes(&package.built);
    crate::asked::cache::put(Some(place), &package.loaded, &store, &bytes);
    crate::publish_last(store);
    Ok(Vec::new())
}

/// What the program `hd` wants built (`Wanted` of `test_jobs.hd`).
struct Wanted {
    /// The files that no program holds.
    without: hd_base::HashSet<String>,
    /// The path and the text of each doc test's program.
    docs: Vec<(String, String)>,
}

impl Wanted {
    fn read(bytes: &[u8]) -> Wanted {
        let r = &mut Reader::new(bytes);
        let without = (0..r.count()).map(|_| r.str().to_owned()).collect();
        let doc = |r: &mut Reader<'_>| (r.str().to_owned(), r.str().to_owned());
        let docs = (0..r.count()).map(|_| doc(r)).collect();
        Wanted { without, docs }
    }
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
/// build knows of its bodies. The program `hd` asks for its line table at the
/// program's first trap and keeps it for every case after it
/// (`docs/compiler/wasm.md` §15.9, Q2).
struct Frames(Arc<hd_driver::Positions>);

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
    asked: &Asked,
    store: &dyn hd_cache::CacheStore,
) -> (Vec<u8>, Vec<Built>) {
    let wanted = &asked.wanted;
    // Every source file, which `[host]` resolves against, with those that no
    // test program holds.
    let every = program.sources.clone();
    program.sources.retain(|p| !wanted.without.contains(p));
    for (path, text) in &wanted.docs {
        program.sources.add_synthetic(path, text);
    }
    let docs: Vec<String> = wanted.docs.iter().map(|(path, _)| path.clone()).collect();
    let tested = hd_driver::Tested {
        only: asked.file.as_deref(),
        docs: &docs,
        joined: asked.file.is_none(),
    };
    let specs = hd_driver::test_programs(&program.package, &program.sources, &tested, store);
    let clock = Wall(Instant::now());
    let executor = crate::executor_of(crate::default_jobs());
    let pipeline = crate::Pipeline::of(asked.engine, asked.release);
    // On Node, each case runs in its chunk's program (§19.1).
    let local = hd_driver::Reuse::default();
    let mut packages = hd_driver::Packages {
        reuse: if asked.many {
            Some(&REUSE)
        } else {
            (specs.len() > 1).then_some(&local)
        },
        target: pipeline.target,
        level: pipeline.level,
        features: pipeline.features,
        test_chunks: asked.chunks.then_some(hd_driver::ChunkPrice::MEASURED),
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
            filter: asked.filter.clone(),
        };
        let mut out = hd_driver::build_packages(&host, &program.package, &packages, &goal);
        crate::note_built(&out);
        put_made(&mut answer, &mut files, &mut out, spec.file.as_deref());
        // Only a property case reads the classes, once per program.
        let property = out.tests.iter().any(|c| c.kind.starts_with("it_prop"));
        let positions = Arc::new(out.positions(&mut positions));
        // The program, or each of its chunks (§19.1), with the same sources
        // and environment; each reads its own line table.
        let modules: Vec<Option<Vec<u8>>> = if out.chunks.is_empty() {
            vec![out.wasm]
        } else {
            out.chunks.into_iter().map(Some).collect()
        };
        answer.len_of(&modules);
        for wasm in modules {
            // What an integration test or a doc test needs of its host.
            let hosted = wasm.as_deref().filter(|_| spec.here);
            answer.u8(hosted.is_some().into());
            if let Some(wasm) = hosted {
                crate::asked::build::put_said(&mut answer, wasm);
            }
            let frames = Frames(Arc::clone(&positions));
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
fn put_made(w: &mut Writer, files: &mut Files, out: &mut hd_driver::Output, file: Option<&str>) {
    put_text(w, file);
    let mut reports = out.reports.clone();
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

/// The package whose cases run.
pub(crate) fn package() -> Result<Arc<Package>, String> {
    let package = held().clone();
    package.ok_or_else(|| "internal: no package is built".to_owned())
}

/// `test classes`: the frame classes of each program of a package.
pub(crate) fn classes(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package()?;
    crate::asked::whole(r)?;
    let mut out = Writer::default();
    let classes: Vec<_> = package.built.iter().map(|b| &*b.classes).collect();
    put_texts(&mut out, &classes);
    Ok(out.bytes)
}

/// `test frames`: the line table of a program of a package, which names the
/// frames of its panics, or why they have no lines. A stored build finds it by
/// building again.
pub(crate) fn frames(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package()?;
    let program = r.u32() as usize;
    crate::asked::whole(&r)?;
    let wasm = package.built.get(program).and_then(|b| b.wasm.as_deref());
    let mut out = Writer::default();
    let table = if let (Some(wasm), Some(Frames(positions))) = (wasm, package.frames(program)) {
        let sources = &package.program.sources;
        (positions.section(wasm, &|file| sources.display(file)))
            .and_then(|placed| report::line_table(wasm, &placed))
    } else {
        // No sections.
        Ok(0u32.to_le_bytes().to_vec())
    };
    put_text(&mut out, table.as_ref().err().map(String::as_str));
    out.bytes.extend(table.unwrap_or_default());
    Ok(out.bytes)
}

/// `test source`: a source file of the package that ran, as the run compiled
/// it, and where it is, for a snapshot update.
pub(crate) fn source(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let file = r.str().to_owned();
    crate::asked::whole(r)?;
    let package = package()?;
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
pub(crate) fn build_tests(root: &Path, file: &str, engine: EngineKind, release: bool) {
    let mut program = disk::load_package(root).expect("package");
    let asked = Asked {
        release,
        ..asked_of(root, Some(file), engine)
    };
    make(&mut program, &asked, &crate::disk_store());
}

/// The build of all tests of the package `root`, or of its FILE.
#[cfg(test)]
fn asked_of(root: &Path, file: Option<&str>, engine: EngineKind) -> Asked {
    Asked {
        number: 0,
        root: root.to_path_buf(),
        file: file.map(str::to_owned),
        filter: None,
        engine,
        release: false,
        chunks: engine == EngineKind::Node,
        many: false,
        // Nothing is left out, and there is no doc test.
        wanted: Wanted::read(&[0; 8]),
    }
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

    /// Cost Model (#1510): a warm `hd test` with nothing changed takes its
    /// build half with one lookup, at 1 module as at 40, and reads no source.
    #[test]
    fn a_warm_test_build_has_constant_lookups_at_any_size() {
        for n in [1, 40] {
            let dir = package(&format!("test-stored-build-{n}"), n);
            let load = || disk::load_package(&dir).expect("package");
            let cold = stored_and_read_back(&load, &asked_of(&dir, None, EngineKind::Node));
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
        let cold = stored_and_read_back(&load, &asked_of(&dir, Some("alone.hd"), EngineKind::Node));
        assert!(cold > 3, "the build looks up");
    }

    /// Builds the tests of `asked`, keeps them, and reads them back with one
    /// lookup: the lookups of the build.
    fn stored_and_read_back(load: &dyn Fn() -> disk::Program, asked: &Asked) -> usize {
        let store = CountingStore::default();
        let place = hd_driver::CachePlace::new(hd_base::Hash128(1), hd_base::Hash128(2), true);
        let mut program = load();
        let (_, built) = make(&mut program, asked, &store);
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
