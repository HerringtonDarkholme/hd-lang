//! `hd test [FILE] [--filter PATTERN] [--jobs N]` (spec/cli/command-line.md,
//! "Test Runs"; `docs/compiler/engines-and-test-runner.md` §19): build the package's
//! unit-test program, run each selected case in a fresh instance on the selected
//! workers, and print the results through the release cursor in content
//! order, whatever order the workers finish in.

use hd_base::SliceSort as _;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use hd_driver::check::tests::PANIC_CATEGORIES;
use hd_driver::{Executor, Goal, Host, TestCase};

use crate::snapshot_update::Site;

use hd_project::SourceSet as _;
use hd_run::tests_model::{Case, CaseKey, CaseResult, ProgramKey, ReleaseCursor, TestPlan};
use hd_stages::examples::{DocTest, Line, Wants};

use crate::affected;
use crate::caps::CapFlag;
use crate::engine::{CaseRun, HostCase, PanicInfo, Snapshot, TestEnv, TestPrograms, TestSession};
use crate::report::{self, Reporter};
use crate::{Flag, Flags, HD_FAILURE, Wall, disk, fail};

struct Options {
    file: Option<PathBuf>,
    filter: Option<String>,
    jobs: usize,
    json: bool,
    /// The members `-p NAME` selects (`cli.workspace.select.anywhere`).
    packages: Vec<String>,
    /// The `--cap` flags, which the test grant reads
    /// (`cli.test.env.grant.combined`).
    caps: Vec<CapFlag>,
    /// `--seed N`: every property test case's base seed
    /// (`cli.test.seed.flag`).
    seed: Option<i64>,
    /// `--shrink-fresh`: every shrink attempt runs in a fresh instance
    /// (`cli.test.shrink-fresh`).
    shrink_fresh: bool,
    /// `--durable`: each step runs in a step instance of its own
    /// (`cli.test.durable`).
    durable: bool,
    /// `--update`: an update run, which records missing or differing
    /// snapshot files (`std-testing.snapshot-file.missing`).
    update: bool,
    engine: crate::engine::EngineKind,
    release: bool,
    limits: crate::engine::ProgramLimits,
    /// `--affected`: only the test programs whose fingerprint differs from
    /// their record run (`cli.test.affected`).
    affected: bool,
}

fn parse(args: &[OsString]) -> Result<Options, String> {
    parse_with_engine(args, crate::engine::from_env()?)
}

fn parse_with_engine(
    args: &[OsString],
    engine: crate::engine::EngineKind,
) -> Result<Options, String> {
    let mut o = Options {
        file: None,
        filter: None,
        jobs: crate::default_jobs(),
        json: false,
        packages: Vec::new(),
        caps: Vec::new(),
        seed: None,
        shrink_fresh: false,
        durable: false,
        update: false,
        engine,
        release: false,
        limits: crate::engine::ProgramLimits::default(),
        affected: false,
    };
    let mut flags = Flags::default();
    // `cli.cap.flag.commands`: the `--cap` flags join the test grant of
    // each integration test program and doc test
    // (`cli.test.env.grant.combined`); a unit test gets no provider.
    let shared = [
        Flag::Format,
        Flag::Package,
        Flag::Engine,
        Flag::Jobs,
        Flag::TimeLimit,
        Flag::Cap,
        Flag::Target,
    ];
    let mut i = 0;
    while i < args.len() {
        if flags.take(args, &mut i, &shared)? {
            continue;
        }
        let a = &args[i];
        i += 1;
        let text = a.to_string_lossy();
        let mut value = |flag: &str| -> Result<String, String> {
            if let Some(v) = text.strip_prefix(&format!("{flag}=")) {
                return Ok(v.to_owned());
            }
            let v = args
                .get(i)
                .map(|v| v.to_string_lossy().into_owned())
                .ok_or_else(|| format!("`{flag}` needs a value"))?;
            i += 1;
            Ok(v)
        };
        if text == "--release" {
            // `cli.profile.test.release`: the test profile stays checked,
            // and the flag selects only the pipeline
            // (`cli.profile.pipeline.one`).
            o.release = true;
            continue;
        }
        if text == "--update" {
            o.update = true;
        } else if text == "--shrink-fresh" {
            o.shrink_fresh = true;
        } else if text == "--durable" {
            o.durable = true;
        } else if text == "--affected" {
            o.affected = true;
        } else if text == "--filter" || text.starts_with("--filter=") {
            o.filter = Some(value("--filter")?);
        } else if text == "--seed" || text.starts_with("--seed=") {
            // `cli.test.seed.flag`: N is a whole number.
            let v = value("--seed")?;
            o.seed = Some(
                v.parse::<i64>()
                    .ok()
                    .filter(|n| *n >= 0)
                    .ok_or_else(|| format!("`--seed {v}`: N is a whole number"))?,
            );
        } else if text.starts_with('-') {
            return Err(format!("`hd test` has no option `{text}`"));
        } else if o.file.is_some() {
            return Err("`hd test` takes at most one FILE".into());
        } else {
            o.file = Some(PathBuf::from(a));
        }
    }
    o.engine = flags.engine.unwrap_or(o.engine);
    o.jobs = flags.jobs.unwrap_or(o.jobs);
    // `cli.test.durable.engine`: step instances are Wasmtime's.
    if o.durable
        && let Some(message) = crate::durable_cmd::refusal(o.engine, false)
    {
        return Err(message);
    }
    (o.json, o.packages, o.caps, o.limits) = (flags.json, flags.packages, flags.caps, flags.limits);
    Ok(o)
}

/// The package root and, with a FILE, its path relative to that root. A FILE
/// that is a single-file program (`disk::is_alone`) has its directory for
/// root, and `true` is returned with it.
fn target(file: Option<&Path>) -> Result<(PathBuf, Option<String>, bool), String> {
    let Some(f) = file else {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        return disk::package_root(&cwd).map(|r| (r, None, false)).ok_or_else(|| {
            "outside any package, `hd test` needs a FILE; pass one, or create a package with `hd new`"
                .to_owned()
        });
    };
    if f.is_dir() {
        return Err(format!(
            "`{}` is a directory, not a FILE; select a package member with `-p NAME`",
            f.display()
        ));
    }
    if f.extension().is_none_or(|x| x != "hd") {
        return Err(format!("`{}` is not an .hd file", f.display()));
    }
    let full = hd_run::canonicalize(f).map_err(|e| format!("{}: {e}", f.display()))?;
    let dir = full.parent().unwrap_or(Path::new("."));
    let alone = disk::is_alone(&full);
    let root = disk::package_root(dir)
        .filter(|_| !alone)
        .unwrap_or_else(|| dir.to_path_buf());
    let rel = full
        .strip_prefix(&root)
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .replace('\\', "/");
    Ok((root.clone(), Some(disk::listed_path(&root, &rel)), alone))
}

/// One package `hd test` tests: its root, FILE relative to it, in workspace
/// mode the member's directory below the workspace root, and whether FILE
/// is a single-file program (`disk::is_alone`).
type Unit = (PathBuf, Option<String>, Option<String>, bool);

/// What `hd test` tests: FILE's module, the package of the working
/// directory, or in workspace mode every member (`cli.workspace.members`).
fn units(file: Option<&Path>, packages: &[String]) -> Result<Vec<Unit>, String> {
    if file.is_none() {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        if let Some(members) = disk::scope(&cwd, packages)? {
            return Ok(members
                .into_iter()
                .map(|(dir, rel)| (dir, None, Some(rel), false))
                .collect());
        }
    }
    let (root, rel, alone) = target(file)?;
    Ok(vec![(root, rel, None, alone)])
}

pub fn command(args: &[OsString]) -> ExitCode {
    let o = match parse(args) {
        Ok(o) => o,
        Err(e) => return fail(&e),
    };
    let mut report = Report {
        rep: Reporter::stdout(o.json),
        inputs: hd_base::HashMap::default(),
        shrinks: hd_base::HashMap::default(),
        notices: hd_base::HashMap::default(),
        overruns: hd_base::HashMap::default(),
        text: String::new(),
        passed: 0,
        failed: 0,
        ignored: 0,
        unsupported: 0,
        skipped: 0,
        failing: Vec::new(),
        unrun: Vec::new(),
        unwritten: None,
    };
    if o.file.is_some() && !o.packages.is_empty() {
        return report
            .rep
            .fail("`hd test` takes a FILE or `-p NAME`, not both");
    }
    let units = match units(o.file.as_deref(), &o.packages) {
        Ok(u) => u,
        Err(e) => return report.rep.fail(&e),
    };
    // cost: keep the first build's interfaces across the workspace.
    // Each program still checks its own keys and runs its own cases.
    let mut workspace = TestWorkspace {
        selection: disk::WorkspaceSelection::default(),
        reuse: (units.len() > 1).then(hd_driver::Reuse::default),
    };
    for (root, file, member, alone) in units {
        if let Err(code) = test_one(
            &root,
            file.as_deref(),
            member.as_deref(),
            alone,
            &o,
            &mut workspace,
            &mut report,
        ) {
            return code;
        }
    }
    report.finish()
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
    /// An integration test or a doc test runs with the package directory as
    /// its working directory and a closed standard input
    /// (`cli.test.env.cwd`, `cli.test.env.stdin`); a unit test has none.
    cwd: Option<PathBuf>,
    /// The program a refusal names: an integration test file or a doc
    /// test, relative to the package directory; empty for the unit tests.
    program: String,
    /// For the program of the unit tests and integration test files: each
    /// capability an integration test case's row names, with that case's
    /// file, which a refusal names (`cli.cap.total.test`).
    needs: Vec<(String, String)>,
    /// What names its panics' frames, when it was built.
    frames: Option<Frames>,
    /// Its frame classes (`LineTable::classes`), which a property
    /// failure's origin reads (`std-testing.prop.origin`): computed when a
    /// property case is built, and stored with the build.
    classes: std::sync::Arc<str>,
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

    /// Where a failed `std.testing.snapshot` call's site is in a package
    /// file (`cli.test.snapshot.update`): a doc test's program span moved
    /// to its block's `##` lines (`cli.test.doc.update-prefix`), whose
    /// prefix the update then skips; any other site as it is.
    fn snapshot_site(&self, mut site: Site) -> Option<Site> {
        if let Some((path, lines)) = &self.doc
            && *path == site.file
        {
            let back = |(line, column): (u32, u32)| {
                let source = lines.get(line.checked_sub(1)? as usize)?;
                let column = i64::from(column) - i64::from(source.shift);
                Some((source, u32::try_from(column).ok()?))
            };
            let (start, column) = back(site.start)?;
            let (end, end_column) = back(site.end)?;
            if start.file != end.file || start.comment != end.comment {
                return None;
            }
            site.line = lines.get(site.line.checked_sub(1)? as usize)?.line;
            site.start = (start.line, column);
            site.end = (end.line, end_column);
            site.file = start.file.to_string();
            site.doc = start.comment;
        }
        Some(site)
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
            // An inlined copy's frames come first, and stay in a function
            // whose own is left out: glue or an export may hold a copy.
            for (k, row) in rows.iter().enumerate().filter(|(_, r)| r.len() > 1) {
                // A frame that prints nothing is left out: a `@track_caller`
                // function's, and one without a line.
                let frames = row[..row.len() - 1].iter().filter_map(|a| {
                    let (file, line) = (!self.positions.hidden(&a.item))
                        .then(|| self.positions.line(&a.item, a.inst))
                        .flatten()?;
                    Some((src.display(file), self.positions.name(&a.item), line))
                });
                let frames: Vec<_> = frames.collect();
                if !frames.is_empty() {
                    inlined.push(((f, u32::try_from(k).unwrap_or(u32::MAX)), frames));
                }
            }
            if body.as_ref().is_some_and(hd_driver::BodyAt::hidden) {
                continue;
            }
            // A row's own frame is its last.
            let at: Vec<Option<(&str, u32)>> = rows
                .iter()
                .map(|r| r.last().and_then(|a| body.as_ref()?.line(a.inst)))
                .collect();
            let Some(&(file, _)) = at.iter().flatten().next() else {
                continue;
            };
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

/// A selected case: its program, the case as the driver lists it, and a
/// result known without running it (a compile-fail doc test).
struct Selected {
    program: usize,
    case: TestCase,
    fixed: Option<CaseResult>,
    /// The `<module>` of its snapshot files' folder
    /// (`std-testing.snapshot-file.module`).
    snapshots: String,
    /// Its test program (`cli.test.program`), by index into the package's
    /// [`TestProgramRecord`]s.
    record: usize,
    /// An integration test case's or a doc test's file, relative to the
    /// package directory, which its `Args.program` returns
    /// (`cli.test.env.args.program`); `None` for a unit test, which gets
    /// no environment (`cli.test.env.unit`).
    integration: Option<String>,
}

/// A test program (`cli.test.program`) and its fingerprint
/// (`cli.test.fingerprint`): a module's unit tests, an integration test
/// file, or a doc test, which are each built on their own.
struct TestProgramRecord {
    id: String,
    fingerprint: hd_base::Hash128,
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

struct TestWorkspace {
    selection: disk::WorkspaceSelection,
    reuse: Option<hd_driver::Reuse>,
}

/// Tests one package: builds its unit-test program, each integration test
/// file and each doc test as programs of their own, reports their
/// diagnostics, then runs the selected cases into `report`, in the order of
/// their files' paths and lines (`cli.test.report.order`). A member's case
/// files start with its directory.
fn test_one(
    root: &Path,
    file: Option<&str>,
    member: Option<&str>,
    alone: bool,
    o: &Options,
    workspace: &mut TestWorkspace,
    report: &mut Report,
) -> Result<(), ExitCode> {
    let rep = &mut report.rep;
    // `cli.file.check-test`, `cli.package.no-root`: a FILE outside any
    // package or under no root is tested as a single-file program, which
    // may use only std and whose declarations print under the file's stem
    // (`trait.typeid.name.single-file`), in its frames too. Its
    // diagnostics name FILE as written (`cli.diagnostic.file`), not
    // the canonical path its root comes from.
    let load = || match file.filter(|_| alone) {
        Some(f) => disk::load_file(&root.join(f)).map(|mut p| {
            p.as_written = o.file.as_ref().map(|w| w.to_string_lossy().into_owned());
            p
        }),
        None => disk::load_package(root, "main"),
    };
    // Only the initial build shares selection. A later panic-frame
    // rebuild still reloads from disk to check the module identity.
    let mut program = if member.is_some() {
        workspace.selection.load(root)
    } else {
        load()
    }
    .map_err(|e| rep.fail(&e))?;
    let reuse = workspace.reuse.as_ref();
    if rep.diags(&program.problems) {
        return Err(rep.finish(HD_FAILURE));
    }
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    // `cli.test.fingerprint`: what every program's fingerprint holds
    // besides its own sources.
    let common = affected::common(&affected::Settings {
        root,
        engine: o.engine,
        release: o.release,
        seed: o.seed,
        update: o.update,
        limits: o.limits,
        caps: &o.caps,
        program: &program,
    });
    let mut stamps = affected::Stamps::at(root, program.single_file);
    let data = affected::data(root, &program.sources, program.single_file, &mut stamps);
    // A warm run whose sources and build options are unchanged takes the
    // build half a run of the same inputs stored (#1510): one lookup, no
    // doc-test skim, no per-module entry. The outcomes are never stored:
    // they depend on capabilities, not only on the sources.
    let stored = stored_build(&program, (file, member, alone), o, &store);
    let hit = stored.and_then(|(key, client)| decode_prepared(&key.read(&store, client)?, root));
    let prep = if let Some(prep) = hit {
        prep
    } else {
        let prep = prepare(
            &mut program,
            (root, file, member),
            o,
            &store,
            &mut stamps,
            reuse,
        );
        if let Some((key, client)) = stored
            && !prep.diags.iter().any(report::Diag::is_error)
            && let Some(bytes) = encode_prepared(&prep)
        {
            key.write(&store, client, &bytes);
        }
        prep
    };
    let Prepared {
        built,
        mut selected,
        records: inputs,
        diags,
    } = prep;
    // Warnings are shown; only errors stop the command.
    if rep.diags(&diags) {
        return Err(rep.finish(HD_FAILURE));
    }
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4), before the
    // tests run.
    store.publish();
    let mut environment = None;
    let records: Vec<TestProgramRecord> = inputs
        .iter()
        .map(|r| {
            let sources: Vec<hd_base::Hash128> = r
                .sources
                .iter()
                .map(|s| {
                    s.unwrap_or_else(|| *environment.get_or_insert_with(affected::environment))
                })
                .collect();
            let data = if r.package_data {
                data.package
            } else {
                data.unit
            };
            TestProgramRecord {
                id: r.id.clone(),
                fingerprint: affected::fingerprint(common, &r.id, &sources, data, r.cases),
            }
        })
        .collect();
    // A stored build's frames come from building it again, on the first
    // panic that asks; a program whose module differs names none.
    let rebuild = || -> Vec<Option<Frames>> {
        let Ok(mut again) = load() else {
            return Vec::new();
        };
        let mut stamps = affected::Stamps::at(root, again.single_file);
        let fresh = prepare(
            &mut again,
            (root, file, member),
            o,
            &store,
            &mut stamps,
            reuse,
        );
        fresh
            .built
            .into_iter()
            .zip(&built)
            .map(|(b, s)| if b.wasm == s.wasm { b.frames } else { None })
            .collect()
    };
    let lazy = LazyFrames {
        cell: std::sync::OnceLock::new(),
        rebuild: &rebuild,
    };
    if let Some(f) = &o.file
        && selected.is_empty()
    {
        // cli.test.file-empty, cli.test.filter.none
        return Err(rep.fail(&match &o.filter {
            Some(p) => format!(
                "no test case of `{}` has a name that contains `{p}`",
                f.display()
            ),
            None => format!("`{}` registers no test case", f.display()),
        }));
    }
    // `cli.test.affected.where`: the records live in a package's build
    // directory; a FILE outside any package has none, so it records nothing
    // and `--affected` runs all of it.
    let kept = (!program.single_file).then(|| affected::Records::at(root));
    stamps.save();
    // `cli.test.affected`: a program whose fingerprint is the one recorded
    // when it last passed in full is skipped.
    let fresh: Vec<bool> = records
        .iter()
        .map(|r| {
            o.affected
                && kept
                    .as_ref()
                    .is_some_and(|k| k.passed(&r.id, r.fingerprint))
        })
        .collect();
    report.skipped += records
        .iter()
        .enumerate()
        .filter(|(i, _)| fresh[*i] && selected.iter().any(|s| s.record == *i))
        .count();
    selected.retain(|s| !fresh[s.record]);
    for s in &mut selected {
        s.case.file = program.sources.display(&s.case.file);
        if let Some(m) = member {
            s.case.file = format!("{m}/{}", s.case.file);
        }
    }
    // `cli.test.report.order`: file path, then line, then registration.
    selected.sort_stable_by(|a, b| (&a.case.file, a.case.line).cmp(&(&b.case.file, b.case.line)));
    let env = RunEnv {
        root,
        table: disk::test_capabilities(root).map_err(|e| report.rep.fail(&e))?,
        flags: &o.caps,
        seed: o.seed,
        update: o.update,
        filter: o.filter.as_deref(),
        sources: &program.sources,
        lazy: &lazy,
    };
    // `cli.test.builds-executables`: when an integration test or a doc
    // test can start a program, the package's executables and tasks are
    // built first, for the runner's `Process` provider.
    let starts = built.iter().enumerate().any(|(i, b)| {
        b.cwd.is_some()
            && selected.iter().any(|s| s.program == i)
            && b.wasm.as_deref().is_some_and(starts_programs)
    });
    let programs = if starts {
        Some(build_programs(
            root,
            &program.package,
            (o.engine, o.release),
            &mut report.rep,
        )?)
    } else {
        None
    };
    // The property engine (`std.testing.engine`), built once per toolchain
    // and kept in the cache, when a property case runs.
    let property = if selected
        .iter()
        .any(|s| matches!(s.case.kind.as_str(), "it_prop" | "it_prop_with"))
    {
        let clock = Wall(Instant::now());
        let none = hd_project::MemorySources::default();
        let host = Host {
            std: program.std,
            render_tir: &[],
            sources: &none,
            store: &store,
            clock: &clock,
            executor: crate::executor(),
        };
        Some(
            hd_driver::engine_wasm(&host, hd_driver::OptLevel::Optimized)
                .map_err(|e| report.rep.fail(&e))?,
        )
    } else {
        None
    };
    let result = run(
        &selected,
        &built,
        &env,
        (programs.as_ref(), property.as_deref()),
        o,
        report,
    );
    // `cli.test.affected.failed`: a program a case of which failed loses
    // its record, even when the run stopped early.
    let mut failed = vec![false; records.len()];
    for i in std::mem::take(&mut report.failing) {
        failed[selected[i].record] = true;
    }
    let mut unrun = vec![false; records.len()];
    for i in std::mem::take(&mut report.unrun) {
        unrun[selected[i].record] = true;
    }
    let Some(kept) = kept else {
        return result;
    };
    for (r, _) in records.iter().zip(&failed).filter(|(_, f)| **f) {
        if let Err(e) = kept.forget(&r.id) {
            return Err(report.rep.fail(&e));
        }
    }
    result?;
    // `cli.test.affected.record`: a program whose every case ran and
    // passed in an unfiltered run is recorded. An ignored case has its
    // outcome from its source alone; a case that cannot run yet did not run.
    if o.filter.is_none() {
        for (i, r) in records.iter().enumerate() {
            if !failed[i] && !unrun[i] && selected.iter().any(|s| s.record == i) {
                kept.record(&r.id, r.fingerprint, o.affected);
            }
        }
    }
    Ok(())
}

/// What `hd test` builds of one package before any case runs (#1510): each
/// test program, its selected cases, what its fingerprint holds of its
/// sources, and the diagnostics. A function of the package's sources, its
/// manifest and the command's build options, so a warm run takes it from
/// the store ([`stored_build`]).
struct Prepared {
    built: Vec<Built>,
    selected: Vec<Selected>,
    records: Vec<RecordInputs>,
    diags: Vec<report::Diag>,
}

/// What a test program's fingerprint (`cli.test.fingerprint`) holds of its
/// sources: its id, its own sources' hash, then the package's every
/// source's and its doc test's, with `None` where the run's environment
/// goes; which data it reads; and its cases ([`affected::cases`]).
struct RecordInputs {
    id: String,
    sources: Vec<Option<hd_base::Hash128>>,
    package_data: bool,
    cases: hd_base::Hash128,
}

/// The frames of a stored build's programs: built again on the first
/// panic that asks for them.
struct LazyFrames<'a> {
    cell: std::sync::OnceLock<Vec<Option<Frames>>>,
    rebuild: &'a (dyn Fn() -> Vec<Option<Frames>> + Sync),
}

impl LazyFrames<'_> {
    fn get(&self, program: usize) -> Option<&Frames> {
        self.cell.get_or_init(self.rebuild).get(program)?.as_ref()
    }
}

/// The key of a package's stored test build (#1510): the inputs of a test
/// role check over its sources, and what the build reads besides them,
/// the FILE, member and filter, the engine and pipeline, and the
/// manifest's text (executables, `caps::required`), which a single-file
/// program has none of.
fn stored_build(
    program: &disk::Program,
    (file, member, alone): (Option<&str>, Option<&str>, bool),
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
    let mut client = hd_base::StableHasher::new("cli-test-build-v5");
    client.hash(crate::doc_include::fingerprint(program, store, &key, file)?);
    // The stored diagnostics name a single file as written.
    for part in [
        file,
        member,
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
    client.u8(u8::from(alone));
    client.str(&format!("{:?} {:?}", o.engine, pipeline));
    match crate::manifest_text(program) {
        Some(text) => client.hash(hd_base::hash128(&text)),
        None => client.u8(0),
    }
    Some((key, client.finish()))
}

/// `prep` as stored bytes, without its frames; `None` when a known result
/// is one no build makes.
fn encode_prepared(prep: &Prepared) -> Option<Vec<u8>> {
    use hd_base::wire::Writer;
    let opt = |w: &mut Writer, s: Option<&str>| match s {
        Some(s) => {
            w.u8(1);
            w.str(s);
        }
        None => w.u8(0),
    };
    let mut w = Writer::default();
    w.blob(&hd_driver::diagnostics::encode(&prep.diags));
    w.len_of(&prep.built);
    for b in &prep.built {
        match &b.wasm {
            Some(wasm) => {
                w.u8(1);
                w.blob(wasm);
            }
            None => w.u8(0),
        }
        w.u8(u8::from(b.cwd.is_some()));
        w.str(&b.program);
        w.len_of(&b.needs);
        for (need, file) in &b.needs {
            w.str(need);
            w.str(file);
        }
        w.str(&b.classes);
    }
    w.len_of(&prep.selected);
    for s in &prep.selected {
        w.u32(u32::try_from(s.program).ok()?);
        let c = &s.case;
        for text in [&c.module, &c.file, &c.name, &c.kind] {
            w.str(text);
        }
        w.u32(c.line);
        for text in [&c.ignore, &c.expect_panic, &c.unsupported] {
            opt(&mut w, text.as_deref());
        }
        match c.run {
            Some((test, init)) => {
                w.u8(1);
                w.u32(test);
                w.u32(init);
            }
            None => w.u8(0),
        }
        w.u32(c.chunk);
        match &s.fixed {
            None => w.u8(0),
            Some(CaseResult::Passed { us }) => {
                w.u8(1);
                w.u64(*us);
            }
            Some(CaseResult::Failed { message }) => {
                w.u8(2);
                w.str(message);
            }
            Some(_) => return None,
        }
        w.str(&s.snapshots);
        w.u32(u32::try_from(s.record).ok()?);
        opt(&mut w, s.integration.as_deref());
    }
    w.len_of(&prep.records);
    for r in &prep.records {
        w.str(&r.id);
        w.len_of(&r.sources);
        for h in &r.sources {
            match h {
                Some(h) => {
                    w.u8(1);
                    w.hash(*h);
                }
                None => w.u8(0),
            }
        }
        w.u8(u8::from(r.package_data));
        w.hash(r.cases);
    }
    Some(w.bytes)
}

/// [`encode_prepared`]'s bytes, back; `None` when they do not decode.
/// Each program's frames are left to [`LazyFrames`], and a working
/// directory is the package's, `root`.
fn decode_prepared(bytes: &[u8], root: &Path) -> Option<Prepared> {
    let mut r = hd_base::wire::Reader::new(bytes);
    let opt = |r: &mut hd_base::wire::Reader<'_>| (r.u8() == 1).then(|| r.str().to_owned());
    let diags = hd_driver::diagnostics::decode(r.blob())?;
    let built = (0..r.count())
        .map(|_| Built {
            wasm: (r.u8() == 1).then(|| r.blob().to_vec()),
            cwd: (r.u8() == 1).then(|| root.to_path_buf()),
            program: r.str().to_owned(),
            needs: (0..r.count())
                .map(|_| (r.str().to_owned(), r.str().to_owned()))
                .collect(),
            frames: None,
            classes: r.str().into(),
        })
        .collect();
    let mut selected = Vec::new();
    for _ in 0..r.count() {
        let program = r.u32() as usize;
        let (module, file, name, kind) = (
            r.str().to_owned(),
            r.str().to_owned(),
            r.str().to_owned(),
            r.str().to_owned(),
        );
        let line = r.u32();
        let (ignore, expect_panic, unsupported) = (opt(&mut r), opt(&mut r), opt(&mut r));
        let run = (r.u8() == 1).then(|| (r.u32(), r.u32()));
        let chunk = r.u32();
        let fixed = match r.u8() {
            0 => None,
            1 => Some(CaseResult::Passed { us: r.u64() }),
            _ => Some(CaseResult::Failed {
                message: r.str().to_owned(),
            }),
        };
        selected.push(Selected {
            program,
            case: TestCase {
                module,
                file,
                line,
                name,
                kind,
                ignore,
                expect_panic,
                unsupported,
                run,
                chunk,
            },
            fixed,
            snapshots: r.str().to_owned(),
            record: r.u32() as usize,
            integration: opt(&mut r),
        });
    }
    let records = (0..r.count())
        .map(|_| RecordInputs {
            id: r.str().to_owned(),
            sources: (0..r.count())
                .map(|_| (r.u8() == 1).then(|| r.hash()))
                .collect(),
            package_data: r.u8() == 1,
            cases: r.hash(),
        })
        .collect();
    (r.ok() && r.at_end()).then_some(Prepared {
        built,
        selected,
        records,
        diags,
    })
}

/// [`Prepared`] of the package `program` at `root`: its test programs,
/// built; `program`'s sources lose the untested entry modules and gain the
/// doc tests.
fn prepare(
    program: &mut disk::Program,
    (root, file, member): (&Path, Option<&str>, Option<&str>),
    o: &Options,
    store: &dyn hd_cache::CacheStore,
    stamps: &mut affected::Stamps,
    reuse: Option<&hd_driver::Reuse>,
) -> Prepared {
    // `cli.test.tasks.no-tests`: a task or an executable's entry module
    // without a `tests:` block gets no test build.
    let entries: Vec<String> = disk::executables(root, &program.package)
        .into_iter()
        .map(|e| e.file)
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
    // Every source file, which a program that starts the package's
    // executables and tasks reads (`cli.test.process`).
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
                    built: Vec::new(),
                    selected: Vec::new(),
                    records: Vec::new(),
                    diags,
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
        reuse: reuse.or_else(|| (specs.len() > 1).then_some(&local)),
        target: pipeline.target,
        level: pipeline.level,
        features: pipeline.features,
        test_chunks: chunk_price(o.engine),
        ..program.packages()
    };
    // `[host]` resolves against the root's complete source tree, with the
    // untested executables a test program leaves out.
    packages.host_declaration_sources[0] = &every;
    let package = &program.package;
    let mut every_hash = None;
    let mut records: Vec<RecordInputs> = Vec::new();
    let mut built: Vec<Built> = Vec::new();
    let mut selected: Vec<Selected> = Vec::new();
    // The programs' modules, each kept once for their panic frames.
    let mut positions = hd_driver::PositionPool::default();
    let mut diags: Vec<report::Diag> = Vec::new();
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
            let mut extra = Vec::new();
            // The program, or every chunk of it.
            let wasms = || out.wasm.iter().chain(&out.chunks).map(Vec::as_slice);
            if integration && wasms().any(starts_programs) {
                extra.push(Some(
                    *every_hash.get_or_insert_with(|| affected::all_sources(&every, stamps)),
                ));
            }
            // A program that can read environment variables
            // (`std.host.Env`) depends on them, which the run hashes.
            if integration && wasms().any(|w| imports(w, "hd:Env")) {
                extra.push(None);
            }
            if let Some(d) = doc {
                let mut h = hd_base::StableHasher::new("hd-doc-test");
                h.str(&format!("{:?}", d.test.compile_fail));
                extra.push(Some(h.finish()));
            }
            // A program's record, made on its first case: its id, the files
            // it is built from beside std's and the dependencies', and the
            // cases it holds. Only an integration test file or a doc test
            // reads the package's files, its environment and its programs.
            let mut add = |id: String,
                           mine: &dyn Fn(&TestCase) -> bool,
                           own: &dyn Fn() -> hd_base::Hash128,
                           package_data: bool| {
                if let Some(i) = records.iter().position(|r| r.id == id) {
                    return i;
                }
                let mut sources = vec![Some(own())];
                if package_data {
                    sources.extend_from_slice(&extra);
                }
                let cases: Vec<&TestCase> = out.tests.iter().filter(|c| mine(c)).collect();
                records.push(RecordInputs {
                    id,
                    sources,
                    package_data,
                    cases: affected::cases(&cases),
                });
                records.len() - 1
            };
            let program_id = match (path, doc) {
                (_, Some(d)) => Some(d.test.name.clone()),
                (Some(p), None) => Some(format!("test {p}")),
                (None, None) => None,
            };
            let doc_record = program_id
                .as_ref()
                .filter(|_| doc.is_some_and(|d| d.test.compile_fail.is_some()))
                .map(|id| add(id.clone(), &|_| true, &|| read.all(), true));
            let case_records: Vec<usize> = out
                .tests
                .iter()
                .map(|case| match &program_id {
                    Some(id) => add(id.clone(), &|_| true, &|| read.all(), true),
                    // An integration test file's cases keep the record of
                    // the program it was before it joined the unit tests'.
                    None if integration_file(&case.file) => add(
                        format!("test {}", case.file),
                        &|c| c.file == case.file,
                        &|| read.module(&case.file),
                        true,
                    ),
                    None => add(
                        format!("unit {}", case.file),
                        &|c| c.file == case.file,
                        &|| read.module(&case.file),
                        false,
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
            let fixed = if reported {
                CaseResult::Passed { us: 0 }
            } else {
                CaseResult::Failed {
                    message: format!(
                        "the doc test does not compile with `{code}`, as its `# error:` line says"
                    ),
                }
            };
            selected.push(Selected {
                program: built.len(),
                case: TestCase {
                    module: String::new(),
                    file: d.source(1).to_owned(),
                    line: u32::try_from(d.line(1)).unwrap_or(u32::MAX),
                    name: d.test.name.clone(),
                    kind: "it".to_owned(),
                    ignore: None,
                    expect_panic: None,
                    unsupported: None,
                    run: None,
                    chunk: 0,
                },
                fixed: Some(fixed),
                snapshots: snapshot_module(&d.file),
                record: doc_record.unwrap_or_default(),
                integration: None,
            });
            built.push(Built {
                wasm: None,
                cwd: None,
                program: String::new(),
                needs: Vec::new(),
                frames: None,
                classes: std::sync::Arc::default(),
            });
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
        let mut needs = Vec::new();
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
                        needs.push((s.clone(), program.sources.display(f)));
                    }
                }
            }
        }
        for (mut case, record) in std::mem::take(&mut out.tests).into_iter().zip(case_records) {
            property |= case.kind.starts_with("it_prop");
            let integration = env_file(&case);
            if let Some(d) = doc {
                d.source(case.line as usize).clone_into(&mut case.file);
                case.line = u32::try_from(d.line(case.line as usize)).unwrap_or(u32::MAX);
            }
            selected.push(Selected {
                // A split program's case runs in its chunk's.
                program: built.len() + case.chunk as usize,
                snapshots: snapshot_module(&case.file),
                case,
                fixed: None,
                record,
                integration,
            });
        }
        // A doc test's file is the source file of its block.
        let shown = match (path, doc) {
            (Some(_), Some(d)) => d.file.clone(),
            (Some(p), None) => p.clone(),
            (None, _) => String::new(),
        };
        let positions = std::sync::Arc::new(out.positions(&mut positions));
        // The program, or each of its chunks (§19.1), with the same sources
        // and environment; each reads its own line table.
        let programs: Vec<Option<Vec<u8>>> = if out.chunks.is_empty() {
            vec![out.wasm]
        } else {
            out.chunks.into_iter().map(Some).collect()
        };
        for wasm in programs {
            let frames = Frames {
                positions: std::sync::Arc::clone(&positions),
                table: std::sync::OnceLock::new(),
                doc: doc.map(|d| (d.path.clone(), d.test.lines.clone())),
                member: member.map(str::to_owned),
            };
            // Only a property case reads the classes, once per program.
            let classes = match &wasm {
                Some(wasm) if property => frames.classes(wasm).into(),
                _ => std::sync::Arc::default(),
            };
            built.push(Built {
                wasm,
                cwd: integration.then(|| root.to_path_buf()),
                program: program.sources.display(&shown),
                needs: needs.clone(),
                frames: Some(frames),
                classes,
            });
        }
    }
    if let Some(m) = member {
        for d in &mut diags {
            if let Some(f) = &mut d.file {
                *f = format!("{m}/{f}");
            }
        }
    }
    Prepared {
        built,
        selected,
        records,
        diags,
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
    package: &str,
    (engine, release): (crate::engine::EngineKind, bool),
    rep: &mut report::Reporter,
) -> Result<TestPrograms, ExitCode> {
    let choice = crate::engine::Choice {
        kind: engine,
        named: false,
    };
    let pipeline = crate::Pipeline::for_run(choice, release);
    let mut list = Vec::new();
    for r in disk::executables(root, package)
        .into_iter()
        .chain(disk::tasks(root))
    {
        let mut p = disk::load_package(root, &r.file).map_err(|e| rep.fail(&e))?;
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
            name: r.name,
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

/// What a test case's environment comes from (Test Environments): the
/// package directory, its combined grant tables and the `--cap`
/// flags (`cli.test.env.grant.combined`), and `--seed` (`cli.test.seed.flag`).
struct RunEnv<'a> {
    root: &'a Path,
    table: Vec<(String, hd_project::Grant)>,
    flags: &'a [CapFlag],
    seed: Option<i64>,
    /// `--update`: snapshot files are recorded.
    update: bool,
    /// `--filter PATTERN` (`cli.test.filter`), which also selects the rows
    /// of an `it_each` case by their names `name[i]`.
    filter: Option<&'a str>,
    /// The package's files, which name a panic frame's file as a case's
    /// file is named.
    sources: &'a disk::DiskSources,
    /// The frames of a program built without them (a stored build's).
    lazy: &'a LazyFrames<'a>,
}

/// Whether row `row` of the `it_each` case `name` is selected: its name
/// `name[row]` contains the filter (`cli.test.filter`,
/// `std-testing.it-each.name`).
fn row_selected(name: &str, row: u32, filter: Option<&str>) -> bool {
    filter.is_none_or(|f| format!("{name}[{row}]").contains(f))
}

/// A test case name's slug (`std-testing.snapshot-file.slug`): lowercased,
/// each run of characters other than ASCII letters and digits turned into
/// `-`.
fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if gap {
                out.push('-');
                gap = false;
            }
            out.push(c.to_ascii_lowercase());
        } else {
            gap = true;
        }
    }
    if gap {
        out.push('-');
    }
    out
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

/// Runs cases on up to `jobs` workers and prints in content order
/// (`cli.test.report.stream`), whatever order workers finish in. Node shares
/// compiled modules in one command batch; the native engine uses its session. An
/// integration test program or a doc test with a totally denied need stops
/// the command before any case runs (`cli.cap.total.test`).
fn run(
    selected: &[Selected],
    built: &[Built],
    env: &RunEnv<'_>,
    (programs, property): (Option<&TestPrograms>, Option<&[u8]>),
    options: &Options,
    report: &mut Report,
) -> Result<(), ExitCode> {
    let cases: Vec<TestCase> = selected.iter().map(|s| s.case.clone()).collect();
    let seeds: Vec<Option<i64>> = cases.iter().map(|c| c.base_seed(env.seed)).collect();
    let plan = TestPlan::new(
        cases
            .iter()
            .enumerate()
            .map(|(i, c)| Case {
                key: CaseKey {
                    program: ProgramKey::Unit {
                        package: String::new(),
                    },
                    registration: u32::try_from(i).unwrap_or(u32::MAX),
                    row: 0,
                },
                name: c.name.clone(),
                module: c.module.clone(),
                export: c.run.map_or(u32::MAX, |r| r.0),
            })
            .collect(),
        None,
    );
    let mut cursor = ReleaseCursor::new(&plan);
    let key = |i: usize| plan.cases[i].key.clone();
    // A case's result when it is known without running it.
    let known = |s: &Selected| -> Option<CaseResult> {
        let c = &s.case;
        if let Some(r) = &s.fixed {
            Some(r.clone())
        } else if let Some(what) = &c.unsupported {
            Some(CaseResult::Unsupported { what: what.clone() })
        } else if let Some(reason) = &c.ignore {
            Some(CaseResult::Ignored {
                reason: reason.clone(),
            })
        } else if c.run.is_some() {
            None
        } else {
            Some(CaseResult::Unsupported {
                what: "a case without a checked body".into(),
            })
        }
    };
    // Per program: (case index, (test export, init export)).
    let mut running: Vec<Vec<(usize, (u32, u32))>> = built.iter().map(|_| Vec::new()).collect();
    for (i, s) in selected.iter().enumerate() {
        if let (None, Some(run)) = (known(s), s.case.run) {
            running[s.program].push((i, run));
        }
    }
    for (prog, running) in built.iter().zip(&running) {
        if running.is_empty() || prog.cwd.is_none() {
            continue;
        }
        if let Some(wasm) = &prog.wasm
            && let Some(d) = crate::caps::test_refusal(wasm, &env.table, env.flags, &|need| {
                prog.needs
                    .iter()
                    .find(|(n, _)| n == need)
                    .map_or(prog.program.as_str(), |(_, f)| f.as_str())
                    .to_owned()
            })
        {
            report.rep.diag(&d);
            return Err(report.rep.finish(HD_FAILURE));
        }
    }
    for (i, s) in selected.iter().enumerate() {
        if let Some(r) = known(s) {
            report.release(&cases, &seeds, cursor.finish(key(i), r));
        }
    }
    if running.iter().all(Vec::is_empty) {
        return Ok(());
    }
    let temps: Vec<TempDirs> = built
        .iter()
        .map(|_| TempDirs::new().map_err(|error| report.rep.fail(&error)))
        .collect::<Result<_, _>>()?;
    let make_cases = |program: usize| -> Vec<HostCase> {
        let prog = &built[program];
        let cases_to_run = &running[program];
        cases_to_run
            .iter()
            .map(|&(i, (test, init))| HostCase {
                case: hd_run::case::TestCase {
                    test,
                    init,
                    kind: cases[i].kind.clone(),
                    expect_panic: cases[i].expect_panic.clone(),
                    frames: std::sync::Arc::clone(&prog.classes),
                    temp_dir: Some(temps[program].case(i)),
                    seed: seeds[i],
                    shrink_fresh: options.shrink_fresh,
                    snapshot: Some(Snapshot {
                        folder: format!("__snapshots__/{}", selected[i].snapshots),
                        regressions: format!("__regressions__/{}", selected[i].snapshots),
                        root: env.root.to_path_buf(),
                        slug: slug(&cases[i].name),
                        update: env.update,
                    }),
                },
                program: selected[i].integration.clone().unwrap_or_default(),
                grants: if selected[i].integration.is_some() {
                    crate::caps::test_grants(
                        &env.table,
                        env.root,
                        env.flags,
                        &temps[program].case(i),
                    )
                } else {
                    hd_run::Grants::default()
                },
            })
            .collect()
    };
    let (session, prepared) = {
        let session = TestSession::new(
            options.engine,
            crate::level_of(options.release),
            options.jobs,
            programs,
            property,
        )
        .map_err(|error| report.rep.fail(&error))?;
        let mut prepared = Vec::with_capacity(built.len());
        // Stable across body edits. A chunk move can change which pack
        // we search, never which native code Cranelift accepts.
        let mut package = hd_base::StableHasher::new("test-package");
        package.bytes(env.root.as_os_str().as_encoded_bytes());
        let package = package.finish();
        for (chunk, (program, running)) in built.iter().zip(&running).enumerate() {
            if running.is_empty() {
                prepared.push(None);
                continue;
            }
            let wasm = program
                .wasm
                .as_deref()
                .ok_or_else(|| report.rep.fail("internal: a test program was not built"))?;
            let mut id = hd_base::StableHasher::new("test-chunk");
            id.hash(package);
            id.str(&program.program);
            id.u64(chunk as u64);
            prepared.push(Some(
                session
                    .prepare(wasm, program.cwd.is_some(), id.finish())
                    .map_err(|error| report.rep.fail(&error))?,
            ));
        }
        (session, prepared)
    };
    let mut updates = crate::snapshot_update::Updates::default();
    let mut error = None;
    let mut finish = |p: usize, i: usize, c: CaseRun| {
        let prog = &built[p];
        let frames_of = || prog.frames.as_ref().or_else(|| env.lazy.get(p));
        let mut error = None;

        if c.last() {
            temps[p].end(i);
        }
        let mut k = key(i);
        // Each row of an `it_each` case is a case of its
        // own, which its first result lists
        // (`std-testing.it-each`).
        if let Some((row, rows)) = c.row {
            let name = &cases[i].name;
            if row == 0 {
                let kept: Vec<u32> = (0..rows)
                    .filter(|r| row_selected(name, *r, env.filter))
                    .collect();
                report.release(&cases, &seeds, cursor.rows(&k, &kept));
            }
            if rows == 0 || !row_selected(name, row, env.filter) {
                return None;
            }
            k.row = row;
        }
        if let Some(input) = &c.input {
            report.inputs.insert(k.clone(), input.clone());
        }
        if let Some(shrink) = &c.shrink {
            report.shrinks.insert(k.clone(), shrink.clone());
        }
        if let Some(overruns) = &c.overruns {
            report.overruns.insert(k.clone(), overruns.clone());
        }
        if let Some(notice) = &c.notice {
            report.notices.insert(k.clone(), notice.clone());
        }
        // The snapshots an update run recorded
        // (`cli.test.snapshot.update`); one that cannot be
        // rewritten fails its case, since the host let it
        // pass.
        let mut lost = None;
        for r in &c.snapshots {
            let Ok((site, text)) = Site::parse(&r.text) else {
                error.get_or_insert_with(|| {
                    "internal: a snapshot update without its site".to_owned()
                });
                continue;
            };
            let literal = crate::snapshot_update::debug_literal(text);
            match site.and_then(|s| frames_of()?.snapshot_site(s)) {
                Some(site) => updates.record(site, &literal),
                None => {
                    lost.get_or_insert(literal);
                }
            }
        }
        let frames = match (&prog.wasm, c.trapped) {
            (Some(wasm), true) => {
                frames_of().map_or_default(|f| f.lines(wasm, &c.frames, env.sources))
            }
            _ => Vec::new(),
        };
        let mut r = judge(&cases[i], &c, frames);
        if let (Some(actual), CaseResult::Passed { .. }) = (lost, &r) {
            r = CaseResult::Failed {
                message: format!(
                    "an update run cannot rewrite a snapshot here (a call from a library); the text is {actual}"
                ),
            };
        }
        report.release(&cases, &seeds, cursor.finish(k, r));

        error
    };

    let host_cases: Vec<Vec<HostCase>> = (0..built.len()).map(&make_cases).collect();
    if options.engine == crate::engine::EngineKind::Node {
        let children = match programs {
            Some(TestPrograms::Node(children)) => Some(children),
            None => None,
            Some(TestPrograms::Wasmtime(_)) => None,
        };
        let batch = built
            .iter()
            .zip(&host_cases)
            .enumerate()
            .filter(|(_, (_, cases))| !cases.is_empty())
            .map(|(program, (prog, cases_to_run))| {
                let wasm = prog
                    .wasm
                    .as_deref()
                    .ok_or_else(|| "internal: a test program was not built".to_owned())?;
                Ok(crate::node::BatchProgram {
                    program,
                    wasm,
                    env: crate::node::TestEnv {
                        cwd: prog.cwd.as_deref(),
                        programs: children.filter(|_| prog.cwd.is_some()),
                        wall_ms: options.limits.wall_ms,
                        engine: property,
                    },
                    cases: cases_to_run,
                })
            })
            .collect::<Result<Vec<_>, String>>();
        let result = batch.and_then(|batch| {
            if matches!(programs, Some(TestPrograms::Wasmtime(_))) {
                return Err("internal: Wasmtime child programs on Node".to_owned());
            }
            crate::node::run_batch(
                &batch,
                options.jobs,
                env.root,
                &mut |program, position, case| {
                    let index = running[program][position].0;
                    if let Some(message) = finish(program, index, case) {
                        error.get_or_insert(message);
                    }
                },
            )
        });
        if let Err(message) = result {
            error.get_or_insert(message);
        }
    } else {
        // Every program's cases form one queue, in program then source
        // order, shared by up to `jobs` workers: an atomic index, as in
        // rayon's and Go's test runners. A package of many small test
        // programs uses every worker (#2634), and a worker that drew a
        // slow case does not keep cases others could run (#2633). No case
        // has a known duration to sort by. Results are released in case
        // order whichever worker ends first.
        let mut queue: Vec<(usize, usize)> = Vec::new();
        let mut envs = Vec::with_capacity(built.len());
        for (p, ((prog, cases), prepared)) in
            built.iter().zip(&host_cases).zip(&prepared).enumerate()
        {
            envs.push(TestEnv {
                cwd: prog.cwd.as_deref(),
                programs: programs.filter(|_| prog.cwd.is_some()),
                #[cfg(feature = "wasmtime")]
                durable: options.durable,
            });
            if !cases.is_empty() && prepared.is_none() {
                error.get_or_insert_with(|| "internal: a test program was not prepared".to_owned());
            }
            queue.extend((0..cases.len()).map(|k| (p, k)));
        }
        if error.is_some() {
            queue.clear();
        }
        let index_of: Vec<hd_base::HashMap<u32, usize>> = running
            .iter()
            .map(|running| running.iter().map(|&(i, (test, _))| (test, i)).collect())
            .collect();
        let taken = AtomicUsize::new(0);
        let take = || queue.get(taken.fetch_add(1, Ordering::Relaxed)).copied();
        let workers = options.jobs.min(queue.len()).max(1);
        let (tx, rx) = mpsc::channel::<Result<(usize, usize, CaseRun), String>>();
        std::thread::scope(|s| {
            for _ in 0..workers {
                let tx = tx.clone();
                let (envs, session, host_cases, prepared, take, index_of) =
                    (&envs, &session, &host_cases, &prepared, &take, &index_of);
                let mut builder = std::thread::Builder::new();
                if let Some(size) = options
                    .engine
                    .worker_stack(crate::level_of(options.release))
                {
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
                            options.limits,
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
                    error.get_or_insert_with(|| {
                        format!("cannot start a test worker: {spawn_error}")
                    });
                }
            }
            drop(tx);
            for msg in rx {
                match msg {
                    Ok((p, i, c)) => {
                        if let Some(message) = finish(p, i, c) {
                            error.get_or_insert(message);
                        }
                    }
                    Err(e) => {
                        error.get_or_insert(e);
                    }
                }
            }
        });
    }
    if let Some(message) = error {
        report.flush();
        return Err(report.rep.fail(&message));
    }
    // `cli.test.snapshot.update`: the literals the failed snapshots want.
    let done = updates.apply(
        |file| {
            env.sources
                .read(file)
                .map(|t| String::from_utf8_lossy(&t).into_owned())
        },
        |file| env.sources.disk_path(file),
    );
    for line in done.notes {
        eprintln!("{line}");
    }
    // A run that passed at a snapshot that stayed as it was is a failure.
    for (message, runs) in done.unwritten {
        eprintln!("error: {message}");
        let moved = runs.min(report.passed);
        report.passed -= moved;
        report.failed += runs;
    }
    Ok(())
}

/// A finished case's outcome (`module.testing.passes`, `module.testing.fail-cases`,
/// `module.testing.expect-panic-fail`).
fn judge(case: &TestCase, run: &CaseRun, frames: Vec<String>) -> CaseResult {
    if let Some(message) = &run.failure {
        return CaseResult::Failed {
            message: message.clone(),
        };
    }
    if let Some(reason) = &run.skipped {
        return CaseResult::Ignored {
            reason: reason.clone(),
        };
    }
    if run.trapped {
        // The host's recorded panic, never the standard error text, which
        // a program's own message could imitate. A trap without one is
        // the runner's own failure.
        let Some(panic) = &run.panic else {
            return CaseResult::Panicked {
                category: "internal".into(),
                message: run.stderr.trim().to_owned(),
                debug: run.stderr.lines().collect::<Vec<_>>().join("\n"),
                frames,
            };
        };
        let (category, message) = category_of(&panic.category, &panic.message);
        if case.expect_panic.as_deref() == Some(category.as_str()) {
            return CaseResult::Passed { us: run.us };
        }
        return CaseResult::Panicked {
            category,
            message,
            debug: debug_lines(&run.stderr, panic),
            frames,
        };
    }
    if let Some(want) = &case.expect_panic {
        return CaseResult::Failed {
            message: format!("the case completed, but it expects the panic `{want}`"),
        };
    }
    if run.status == 0 {
        return CaseResult::Passed { us: run.us };
    }
    let text = run.stderr.trim_end();
    CaseResult::Failed {
        message: if text.is_empty() {
            format!("`report()` returned `ExitCode({})`", run.status)
        } else {
            text.to_owned()
        },
    }
}

/// The `dbg` lines of a trapped case's standard error: what precedes the
/// panic report `panic`, which ends it (`cli.dbg.test`).
fn debug_lines(stderr: &str, panic: &PanicInfo) -> String {
    let (category, message) = (&panic.category, &panic.message);
    let before = [
        format!("panic: {category}: {message}\n"),
        format!("panic: {category}\n"),
    ]
    .iter()
    .find_map(|report| stderr.strip_suffix(report.as_str()))
    .unwrap_or(stderr);
    before.lines().collect::<Vec<_>>().join("\n")
}

/// The category and message a report names: a category the spec does not
/// name is part of an explicit panic's message.
fn category_of(category: &str, message: &str) -> (String, String) {
    match category {
        c if PANIC_CATEGORIES.contains(&c) => (c.to_owned(), message.to_owned()),
        c if message.is_empty() => ("explicit-panic".into(), c.to_owned()),
        c => ("explicit-panic".into(), format!("{c}: {message}")),
    }
}

/// What `hd test` prints: quiet passes, each other case with its location,
/// a failure with its message and a repro command, then a summary
/// (`docs/compiler/engines-and-test-runner.md` §19.5). With `--format json`, one test
/// object per case instead (`cli.json.test.result`), then the summary.
struct Report {
    rep: Reporter,
    /// A failed property case's input, shrunk when applicable (`std-testing.prop.failure-input`).
    inputs: hd_base::HashMap<CaseKey, String>,
    /// A shrunk property failure's counters (`std-testing.prop.counters`).
    shrinks: hd_base::HashMap<CaseKey, String>,
    /// A case's notice, which its report prints whatever its outcome.
    notices: hd_base::HashMap<CaseKey, String>,
    overruns: hd_base::HashMap<CaseKey, String>,
    text: String,
    passed: usize,
    failed: usize,
    ignored: usize,
    unsupported: usize,
    /// The test programs `--affected` skipped (`cli.test.affected`).
    skipped: usize,
    /// The package's selected cases that failed, and that could not run,
    /// by index, for its records (`cli.test.affected.record`).
    failing: Vec<usize>,
    unrun: Vec<usize>,
    /// The first error writing the report to standard output: the run
    /// then ends as `hd`'s own failure, never as a silent status 1 (#3269).
    unwritten: Option<std::io::Error>,
}

impl Report {
    fn release(
        &mut self,
        cases: &[TestCase],
        seeds: &[Option<i64>],
        done: Vec<(CaseKey, CaseResult)>,
    ) {
        for (k, r) in done {
            let i = k.registration as usize;
            let Some(c) = cases.get(i) else {
                continue;
            };
            let at = format!("{}:{}", c.file, c.line);
            // An `it_each` row is named `name[i]` (`std-testing.it-each.name`).
            let name = if c.kind == "it_each" {
                format!("{}[{}]", c.name, k.row)
            } else {
                c.name.clone()
            };
            let repro = repro(c, &name, seeds.get(i).copied().flatten());
            let input = self.inputs.remove(&k);
            let shrink = self.shrinks.remove(&k);
            let overruns = self.overruns.remove(&k);
            let suffix = overruns
                .as_ref()
                .map_or_else(String::new, |text| format!(" ({text})"));
            let mut t = String::new();
            if let Some(notice) = self.notices.remove(&k) {
                let _ = writeln!(t, "NOTE {at}: {name}\n    {notice}");
            }
            // The outcome and message of the case's test object.
            let (outcome, message) = match r {
                CaseResult::Passed { .. } => {
                    self.passed += 1;
                    if overruns.is_some() {
                        let _ = writeln!(t, "PASS {at}: {name}{suffix}");
                    }
                    ("passed", String::new())
                }
                CaseResult::Failed { message } => {
                    self.failed += 1;
                    self.failing.push(i);
                    let _ = writeln!(t, "FAIL {at}: {name}{suffix}");
                    for l in message.lines() {
                        let _ = writeln!(t, "    {l}");
                    }
                    if let Some(input) = &input {
                        let _ = writeln!(t, "    input: {input}");
                    }
                    if let Some(shrink) = &shrink {
                        let _ = writeln!(t, "    shrink: {shrink}");
                    }
                    let _ = writeln!(t, "    repro: {repro}");
                    ("failed", message)
                }
                CaseResult::Panicked {
                    category,
                    message,
                    debug,
                    frames,
                } => {
                    self.failed += 1;
                    self.failing.push(i);
                    let panic = if message.is_empty() {
                        format!("panic: {category}")
                    } else {
                        format!("panic: {category}: {message}")
                    };
                    let _ = writeln!(t, "PANIC {at}: {name}{suffix}\n    {panic}");
                    // `cli.test.report.frame`: the frames follow the panic.
                    for f in &frames {
                        let _ = writeln!(t, "    {f}");
                    }
                    for l in debug.lines() {
                        let _ = writeln!(t, "    {l}");
                    }
                    if let Some(input) = &input {
                        let _ = writeln!(t, "    input: {input}");
                    }
                    if let Some(shrink) = &shrink {
                        let _ = writeln!(t, "    shrink: {shrink}");
                    }
                    let _ = writeln!(t, "    repro: {repro}");
                    ("failed", panic)
                }
                CaseResult::Ignored { reason } => {
                    self.ignored += 1;
                    let _ = writeln!(t, "IGNORED {at}: {name} ({reason}){suffix}");
                    ("ignored", reason)
                }
                CaseResult::Unsupported { what } => {
                    self.unsupported += 1;
                    self.unrun.push(i);
                    let _ = writeln!(
                        t,
                        "UNSUPPORTED {at}: {name} ({what} cannot run yet){suffix}"
                    );
                    // JSON has no fourth outcome; as in text, it fails nothing.
                    ("ignored", format!("unsupported: {what} cannot run yet"))
                }
            };
            let message = match overruns {
                Some(summary) if message.is_empty() => summary,
                Some(summary) => format!("{message}\n{summary}"),
                None => message,
            };
            if self.rep.json {
                let _ = writeln!(
                    self.text,
                    "{{\"kind\":\"test\",\"name\":{},\"outcome\":\"{outcome}\",\"message\":{}}}",
                    report::quote(&name),
                    report::quote(&message)
                );
            } else {
                self.text.push_str(&t);
            }
        }
        self.flush();
    }

    fn flush(&mut self) {
        let mut out = std::io::stdout().lock();
        if let Err(e) = out
            .write_all(self.text.as_bytes())
            .and_then(|()| out.flush())
        {
            self.unwritten.get_or_insert(e);
        }
        self.text.clear();
    }

    /// A report that did not reach standard output fails the command on
    /// standard error (`cli.exit.hd-failure`): its failing cases went
    /// unnamed, so status 1 alone would give no reason.
    fn unwritten(&mut self) -> Option<ExitCode> {
        let e = self.unwritten.take()?;
        Some(crate::fail(&format!(
            "`hd test` could not write its report to standard output: {e}"
        )))
    }

    fn finish(mut self) -> ExitCode {
        let status = u8::from(self.failed > 0);
        if let Some(code) = self.unwritten() {
            return code;
        }
        if self.rep.json {
            return self.rep.finish_tests(
                status,
                self.passed,
                self.failed,
                self.ignored + self.unsupported,
            );
        }
        // `cli.test.report.summary`: the verdict and the passed, failed and
        // ignored counts; cases that cannot run yet are counted too, when
        // there are any.
        let verdict = if self.failed > 0 { "FAILED" } else { "ok" };
        let _ = write!(
            self.text,
            "test result: {verdict}. {} passed; {} failed; {} ignored",
            self.passed, self.failed, self.ignored
        );
        if self.unsupported > 0 {
            let _ = write!(self.text, "; {} unsupported", self.unsupported);
        }
        // `cli.test.affected`: the programs `--affected` skipped, when it
        // skipped any.
        match self.skipped {
            0 => {}
            1 => self.text.push_str("; 1 program skipped"),
            n => {
                let _ = write!(self.text, "; {n} programs skipped");
            }
        }
        self.text.push('\n');
        self.flush();
        self.unwritten().unwrap_or(ExitCode::from(status))
    }
}

/// The command that reruns a failed case `name`, a row's `name[i]` for an
/// `it_each` row (`cli.test.report.repro`). A property test case's names
/// its base seed, so it draws the same cases (`cli.test.seed.report`).
fn repro(case: &TestCase, name: &str, seed: Option<i64>) -> String {
    let mut out = format!("hd test {} --filter {}", case.file, shell_quoted(name));
    if let Some(seed) = seed {
        let _ = write!(out, " --seed {seed}");
    }
    out
}

/// A word as a POSIX shell reads it back, in double quotes
/// (`cli.test.report.repro`: "command-line escaped").
fn shell_quoted(word: &str) -> String {
    let mut out = String::from("\"");
    for c in word.chars() {
        if matches!(c, '"' | '\\' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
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

    /// Cost Model (#1510): a warm `hd test` with nothing changed takes its
    /// build half with one lookup beside the set's stamp table, at 1
    /// module as at 40: the programs, the
    /// cases and the fingerprints' source parts, as the build made them.
    #[test]
    fn a_warm_test_build_has_constant_lookups_at_any_size() {
        let o = parse(&[]).expect("options");
        for n in [1, 40] {
            let dir = package(&format!("test-stored-build-{n}"), n);
            let store = CountingStore::default();
            let load = || disk::load_package(&dir, "main").expect("package");
            let (key, client) =
                stored_build(&load(), (None, None, false), &o, &store).expect("a key");
            assert!(key.read(&store, client).is_none(), "{n}: cold");
            let mut stamps = affected::Stamps::at(&dir, false);
            let prep = prepare(
                &mut load(),
                (&dir, None, None),
                &o,
                &store,
                &mut stamps,
                None,
            );
            assert!(store.gets() > n, "{n}: the build looks up");
            assert_eq!(
                prep.selected.len(),
                n + 1,
                "{n}: each case and the doc test"
            );
            assert!(prep.built.iter().all(|b| b.frames.is_some()));
            let bytes = encode_prepared(&prep).expect("encodes");
            key.write(&store, client, &bytes);
            store.reset();
            let (key, client) =
                stored_build(&load(), (None, None, false), &o, &store).expect("a key");
            let warm =
                decode_prepared(&key.read(&store, client).expect("stored"), &dir).expect("decodes");
            // Stamp table, include-source list, stored test build: fixed at
            // either width, with no source/Markdown reads when no includes exist.
            assert_eq!(store.gets(), 3, "{n}: warm");
            assert_eq!(encode_prepared(&warm), Some(bytes), "{n}");
            assert!(warm.built.iter().all(|b| b.frames.is_none()));
        }
    }

    /// Cost Model (#1510): a warm `hd test FILE` of a single-file program
    /// takes its build half with one lookup beside its stamp table too,
    /// though the file reaches
    /// std modules.
    #[test]
    fn a_warm_single_file_test_build_is_one_lookup() {
        let o = parse(&[]).expect("options");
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
        let store = CountingStore::default();
        let load = || disk::load_file(&dir.join("alone.hd")).expect("file");
        let at = (Some("alone.hd"), None, true);
        let (key, client) = stored_build(&load(), at, &o, &store).expect("a key");
        assert!(key.read(&store, client).is_none(), "cold");
        let mut stamps = affected::Stamps::at(&dir, true);
        let prep = prepare(
            &mut load(),
            (&dir, at.0, None),
            &o,
            &store,
            &mut stamps,
            None,
        );
        assert!(store.gets() > 3, "the build looks up");
        assert_eq!(prep.selected.len(), 1);
        let bytes = encode_prepared(&prep).expect("encodes");
        key.write(&store, client, &bytes);
        store.reset();
        let (key, client) = stored_build(&load(), at, &o, &store).expect("a key");
        let warm =
            decode_prepared(&key.read(&store, client).expect("stored"), &dir).expect("decodes");
        assert_eq!(store.gets(), 2, "warm");
        assert_eq!(encode_prepared(&warm), Some(bytes));
    }
}

#[cfg(test)]
mod tests {
    use super::{TempDirs, TestCase, collapse, parse_with_engine, repro, shell_quoted};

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
    fn runner_failure_cannot_pass_as_an_expected_panic() {
        let mut case = case("stateful", "it_prop");
        case.expect_panic = Some("explicit-panic".into());
        let run = super::CaseRun {
            status: 3,
            trapped: true,
            panic: Some(super::PanicInfo {
                category: "explicit-panic".into(),
                message: "guest".into(),
            }),
            failure: Some("state from earlier cases".into()),
            ..super::CaseRun::default()
        };
        assert!(matches!(super::judge(&case, &run, Vec::new()),
            super::CaseResult::Failed { message } if message == "state from earlier cases"));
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

    #[test]
    fn test_engine_pipeline_and_limits_have_independent_selection() {
        use crate::engine::{EngineKind, ProgramLimits};
        let words = |words: &[&str]| {
            words
                .iter()
                .map(|word| std::ffi::OsString::from(*word))
                .collect::<Vec<_>>()
        };
        let default = parse_with_engine(&[], EngineKind::Node).unwrap();
        assert_eq!(default.engine, EngineKind::Node);
        assert!(!default.release);
        assert_eq!(default.limits, ProgramLimits::default());
        #[cfg(feature = "wasmtime")]
        {
            let native = parse_with_engine(
                &words(&[
                    "tests/check.hd",
                    "--engine",
                    "wasmtime",
                    "--release",
                    "--time-limit",
                    "0ms",
                ]),
                EngineKind::Node,
            )
            .unwrap();
            assert_eq!(native.engine, EngineKind::Wasmtime);
            assert!(native.release);
            assert_eq!(native.limits, ProgramLimits { wall_ms: Some(0) });
            let explicit = parse_with_engine(
                &words(&["--engine=wasmtime", "--engine=node"]),
                EngineKind::Wasmtime,
            )
            .unwrap();
            assert_eq!(explicit.engine, EngineKind::Node);
        }
        for words in [
            words(&["--engine=unknown"]),
            words(&["--engine"]),
            words(&["--max-heap=1M"]),
            words(&["--time-limit", "5"]),
        ] {
            assert!(parse_with_engine(&words, EngineKind::Node).is_err());
        }
    }

    fn case(name: &str, kind: &str) -> TestCase {
        TestCase {
            module: String::new(),
            file: "tests/props.hd".into(),
            line: 3,
            name: name.into(),
            kind: kind.into(),
            ignore: None,
            expect_panic: None,
            unsupported: None,
            run: None,
            chunk: 0,
        }
    }

    /// `cli.test.seed`, `.seed.flag`, `.seed.report`.
    #[test]
    fn a_property_case_has_a_base_seed_from_its_name() {
        let a = case("sorts any list", "it_prop");
        let seed = a.base_seed(None).expect("a property case");
        assert!(seed >= 0);
        assert_eq!(
            a.base_seed(None),
            Some(seed),
            "the same name, the same seed"
        );
        assert_ne!(
            case("sorts any vec", "it_prop_with").base_seed(None),
            Some(seed)
        );
        assert_eq!(a.base_seed(Some(7)), Some(7));
        assert_eq!(case("adds", "it").base_seed(Some(7)), None);
        assert_eq!(
            repro(&a, &a.name, Some(7)),
            "hd test tests/props.hd --filter \"sorts any list\" --seed 7"
        );
        assert_eq!(
            repro(&case("adds", "it"), "adds", None),
            "hd test tests/props.hd --filter \"adds\""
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

    #[test]
    fn repro_names_survive_the_shell() {
        assert_eq!(shell_quoted("sums prices"), "\"sums prices\"");
        assert_eq!(
            shell_quoted("costs $5 \"now\""),
            "\"costs \\$5 \\\"now\\\"\""
        );
    }
}
