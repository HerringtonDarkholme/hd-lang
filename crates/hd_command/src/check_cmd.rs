//! `hd check [FILE] [--tests | --all] [--format json]` (`cli.package.whole`, `cli.check.*`,
//! `cli.file.check-test`, `cli.json.*`): the pipeline through checking and
//! coherence, with no collection or emission.

use hd_base::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use hd_cache::{CacheStore, DeferredStore};
use hd_diag::Code;
use hd_driver::{Goal, Host, Output};

use hd_project::{ModuleTable, Role, SourceSet, role_of};

use crate::linter::{Linter, Policy, Refused};
use crate::report::{self, Diag, Summary};
use crate::{Flag, Flags, HD_FAILURE, Wall, disk, executor, fail, package_of_cwd};

/// What `hd check` was asked for.
#[derive(Default)]
struct Options {
    file: Option<OsString>,
    json: bool,
    summary: bool,
    max_errors: Option<usize>,
    /// `--tests`: also the test code (`cli.check.tests`).
    tests: bool,
    /// `--all`: also the test code and the tasks (`cli.check.all`).
    all: bool,
    /// The members `-p NAME` selects (`cli.workspace.select.anywhere`).
    packages: Vec<String>,
    lint: Option<Arc<Linter>>,
    /// Apply the safe fix-its of this command before reporting what remains.
    fix: bool,
}

fn options(args: &[OsString], command: &str) -> Result<Options, String> {
    let mut o = Options::default();
    let mut flags = Flags::default();
    let mut i = 0;
    while i < args.len() {
        if flags.take(
            args,
            &mut i,
            &[Flag::Format, Flag::Jobs, Flag::Package, Flag::Target],
        )? {
            continue;
        }
        let a = &args[i];
        i += 1;
        let text = a.to_string_lossy();
        let switch = match text.as_ref() {
            "--fix" => Some(&mut o.fix),
            "--summary" => Some(&mut o.summary),
            "--tests" => Some(&mut o.tests),
            "--all" => Some(&mut o.all),
            _ => None,
        };
        if let Some(on) = switch {
            *on = true;
            continue;
        }
        let max = if text == "--max-errors" {
            let value = args.get(i).ok_or("`--max-errors` needs a value")?;
            i += 1;
            Some(value.to_string_lossy().into_owned())
        } else {
            text.strip_prefix("--max-errors=").map(str::to_owned)
        };
        if let Some(value) = max {
            match value.parse::<usize>() {
                Ok(n) if n >= 1 => o.max_errors = Some(n),
                _ => {
                    return Err(format!(
                        "`--max-errors` takes a whole number of at least 1, not `{value}`"
                    ));
                }
            }
        } else if text.starts_with('-') {
            return Err(format!("`hd {command}` has no option `{text}`"));
        } else if o.file.replace(a.clone()).is_some() {
            return Err(format!("`hd {command}` takes at most one FILE"));
        }
    }
    (o.json, o.packages) = (flags.json, flags.packages);
    Ok(o)
}

/// A program to check.
struct Target {
    program: disk::Program,
    /// The package-relative FILE whose module is checked (`cli.package.file`).
    only: Option<String>,
    /// In workspace mode, the member's directory below the workspace root,
    /// which its diagnostics' files start with.
    member: Option<String>,
}

/// What `hd check` checks: FILE's package or FILE alone, the package of the
/// working directory, or in workspace mode every member
/// (`cli.workspace.members`).
fn targets(
    file: Option<&OsString>,
    packages: &[String],
    command: &str,
) -> Result<Vec<Target>, String> {
    let Some(file) = file else {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        if let Some(members) = disk::scope(&cwd, packages)? {
            let mut selection = disk::WorkspaceSelection::default();
            return members
                .into_iter()
                .map(|(dir, rel)| {
                    Ok(Target {
                        program: selection.load(&dir)?,
                        only: None,
                        member: Some(rel),
                    })
                })
                .collect();
        }
        let root = package_of_cwd(command)
            .map_err(|e| format!("{e}; or pass a FILE to check it as a single-file program"))?;
        return Ok(vec![Target {
            program: disk::load_package(&root, "main")?,
            only: None,
            member: None,
        }]);
    };
    let path = Path::new(file);
    if path.extension().is_none_or(|x| x != "hd") {
        return Err(format!(
            "`{}` is not an .hd file; `hd {command}` takes a FILE.hd",
            path.display()
        ));
    }
    let full = hd_run::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let dir = full.parent().unwrap_or(Path::new("."));
    match disk::package_root(dir).filter(|root| disk::under_root(root, &full)) {
        Some(root) => {
            let only = full.strip_prefix(&root).ok().map(|rel| {
                let rel = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                disk::listed_path(&root, &rel)
            });
            Ok(vec![Target {
                program: disk::load_package(&root, "main")?,
                only,
                member: None,
            }])
        }
        None => Ok(vec![Target {
            program: disk::load_file(path)?,
            only: None,
            member: None,
        }]),
    }
}

/// Checks one target: its manifest's diagnostics and, unless one is an
/// error, the compiler's; and the count of modules whose bodies it checked.
fn check_one(
    t: Target,
    o: &Options,
    store: &dyn CacheStore,
    reuse: Option<&hd_driver::Reuse>,
) -> (Vec<Diag>, usize) {
    match probe(t, o, store) {
        Ok(work) => compile(work, store, reuse, &|| {}),
        Err(result) => result,
    }
}

type Checked = (Vec<Diag>, usize);

/// A stored report miss, with the discovery needed to finish it once.
struct Work {
    t: Target,
    tests: bool,
    lint: Option<Arc<Linter>>,
    left_out: Vec<Diag>,
    stored: Option<(hd_driver::ResultKey, hd_base::Hash128)>,
    found: Option<hd_driver::Discovered>,
}

fn probe(mut t: Target, o: &Options, store: &dyn CacheStore) -> Result<Work, Checked> {
    if t.program.problems.iter().any(Diag::is_error) {
        return Err((t.program.problems, 0));
    }
    let lint = o.lint.clone();
    let (tests, left_out) = scope(&mut t, o);
    // A warm run whose inputs are unchanged replays the report a run over
    // them stored (#1510), before the doc tests' skims or any build. A
    // plain check's build takes the table its key discovered.
    let found = hd_driver::Discovered::default();
    let stored = stored_report(&t, tests, lint.as_deref(), store, &found);
    if let Some(mut shown) =
        stored.and_then(|(key, client)| hd_driver::diagnostics::decode(&key.read(store, client)?))
    {
        report::relocate(&mut shown, |f| t.program.sources.display(f));
        let mut diags = t.program.problems;
        diags.extend(left_out);
        diags.extend(shown);
        return Err((diags, 0));
    }
    Ok(Work {
        t,
        tests,
        lint,
        left_out,
        stored,
        found: (!tests).then_some(found),
    })
}

fn compile(
    work: Work,
    store: &dyn CacheStore,
    reuse: Option<&hd_driver::Reuse>,
    library_ready: &dyn Fn(),
) -> Checked {
    let Work {
        mut t,
        tests,
        lint,
        left_out,
        stored,
        found,
    } = work;
    // The levels, once no stored report answers: an invalid table stores
    // none, and its text is part of a report's key.
    let policy = match lint.as_deref().map(|l| l.policy(t.program.lint.as_ref())) {
        None => None,
        Some(Ok(policy)) => Some(policy),
        Some(Err(error)) => {
            let mut diag = Diag::error(None, &error.message);
            if error.line.is_some() {
                diag = diag.at("hd.toml", error.line);
            }
            t.program.problems.push(diag);
            library_ready();
            return (t.program.problems, 0);
        }
    };
    let lint = lint.as_deref().zip(policy.as_ref());
    // `cli.check.tests.doc`: the doc tests too, but for compile-fail ones.
    let docs: Vec<crate::test_cmd::Doc> = if tests && t.program.as_written.is_none() {
        crate::test_cmd::doc_tests(
            &t.program.sources,
            &hd_driver::source_flags(&t.program.package, &t.program.sources, store),
            t.only.as_deref(),
        )
        .unwrap_or_else(|errors| {
            t.program.problems.extend(errors);
            Vec::new()
        })
        .into_iter()
        .filter(|d| d.test.compile_fail.is_none())
        .collect()
    } else {
        Vec::new()
    };
    // `cli.check.tests`: the library role as plain `hd check` checks it,
    // then the test role over the same sources and the doc tests. The
    // library role's entries are the ones plain `hd check` caches. A
    // diagnostic both roles report is shown once.
    let library;
    let lib_sources = if tests && t.program.as_written.is_none() {
        let mut only_library = t.program.sources.clone();
        only_library.retain(|path| matches!(role_of(path), Role::Lib | Role::Exe));
        library = only_library;
        &library
    } else {
        &t.program.sources
    };
    // Both roles use the same store. Share their validated interfaces
    // even when this is the only package selected.
    let local = hd_driver::Reuse::for_checks();
    let member = reuse
        .filter(|_| tests)
        .and_then(hd_driver::Reuse::for_member);
    let reuse = member
        .as_ref()
        .or(reuse)
        .or_else(|| tests.then_some(&local));
    let found = found.as_ref();
    let (mut shown, mut checked) = check_role(
        &t,
        (store, reuse),
        lib_sources,
        &Goal::Analyze,
        &[],
        lint,
        found,
    );
    library_ready();
    if tests {
        for d in &docs {
            t.program.sources.add_synthetic(&d.path, &d.test.program);
        }
        let (more, names) = check_role(
            &t,
            (store, reuse),
            &t.program.sources,
            &Goal::CheckTests,
            &docs,
            lint,
            None,
        );
        merge_role(&mut shown, more);
        checked.extend(names);
        checked.sort_stable();
        checked.dedup();
    }
    if let Some((key, client)) = stored
        && shown.iter().all(|d| d.code.is_some() || !d.is_error())
    {
        key.write(store, client, &hd_driver::diagnostics::encode(&shown));
    }
    report::relocate(&mut shown, |f| t.program.sources.display(f));
    let mut diags = t.program.problems;
    diags.extend(left_out);
    diags.extend(shown);
    (diags, checked.len())
}

/// Adds the test role's diagnostics to the library role's, showing a
/// diagnostic both roles report once (`cli.check.tests`). Two reports are
/// one when they share code, severity and span: the roles check the same
/// source, so only what they can see differs, such as the test role's
/// import hint and fix-it for a name the test prelude's std module
/// exports. The one with fix-its is kept. A report with no code (no source
/// causes it) is one only with an equal message. One index over the
/// library role's reports, so the merge is linear in the two lists.
fn merge_role(shown: &mut Vec<Diag>, more: Vec<Diag>) {
    type Key = (
        Option<u16>,
        bool,
        Option<String>,
        [Option<usize>; 4],
        Option<String>,
    );
    let key = |d: &Diag| -> Key {
        (
            d.code.map(|c| c as u16),
            d.is_error(),
            d.file.clone(),
            [d.line, d.column, d.end_line, d.end_column],
            d.code.is_none().then(|| d.message.clone()),
        )
    };
    let mut at: hd_base::HashMap<Key, usize> = hd_base::HashMap::default();
    for (i, d) in shown.iter().enumerate() {
        at.entry(key(d)).or_insert(i);
    }
    for x in more {
        let k = key(&x);
        if let Some(&i) = at.get(&k) {
            if shown[i].fixes.is_empty() && !x.fixes.is_empty() {
                shown[i] = x;
            }
        } else {
            at.insert(k, shown.len());
            shown.push(x);
        }
    }
}

/// The key of `t`'s stored report (#1510): the package-result key of a
/// check over its sources, and the hash of what the report reads besides
/// them: the scope, the FILE, a single file as the command line wrote it
/// (`cli.diagnostic.file` names its diagnostics so), the lint policy
/// and a package's manifest text (`caps::required` reads its capability
/// tables). A report is a function of these alone: the doc tests come from
/// the sources, and every other input is the run's. `None` when the run
/// could not take a stored result.
fn stored_report(
    t: &Target,
    tests: bool,
    lint: Option<&Linter>,
    store: &dyn CacheStore,
    found: &hd_driver::Discovered,
) -> Option<(hd_driver::ResultKey, hd_base::Hash128)> {
    let clock = Wall(Instant::now());
    let host = Host {
        std: t.program.std,
        render_tir: &[],
        sources: &t.program.sources,
        store,
        clock: &clock,
        executor: executor(),
    };
    let packages = hd_driver::Packages {
        discovered: Some(found),
        ..t.program.packages()
    };
    let key = hd_driver::result_key(&host, &t.program.package, &packages, &Goal::Analyze)?;
    let mut client = hd_base::StableHasher::new("cli-check-report-v4");
    if tests || lint.is_some() {
        let only = if lint.is_some() {
            None
        } else {
            t.only.as_deref()
        };
        client.hash(crate::doc_include::fingerprint(
            &t.program, store, &key, only,
        )?);
    }
    client.u8(u8::from(tests));
    client.str(t.only.as_deref().unwrap_or(""));
    match &t.program.as_written {
        Some(file) => {
            client.u8(1);
            client.str(file);
        }
        None => client.u8(0),
    }
    client.u8(u8::from(lint.is_some()));
    if let Some(linter) = lint {
        linter.tag(&mut client);
    }
    client.str(&t.program.entry);
    match crate::manifest_text(&t.program) {
        Some(text) => client.hash(hd_base::hash128(&text)),
        None => client.u8(0),
    }
    Some((key, client.finish()))
}

/// One role's run over `t`'s sources: its diagnostics, with the doc tests'
/// relocated to their source, and the modules whose bodies it checked.
fn check_role(
    t: &Target,
    (store, reuse): (&dyn CacheStore, Option<&hd_driver::Reuse>),
    sources: &disk::DiskSources,
    goal: &Goal,
    docs: &[crate::test_cmd::Doc],
    lint: Option<(&Linter, &Policy)>,
    discovered: Option<&hd_driver::Discovered>,
) -> (Vec<Diag>, Vec<String>) {
    let clock = Wall(Instant::now());
    let host = Host {
        std: t.program.std,
        render_tir: &[],
        sources,
        store,
        clock: &clock,
        executor: executor(),
    };
    // `hd check FILE` checks only FILE's module, its doc tests and what
    // they use, deeply (crates/hd_command/DESIGN.md §7.2), the modules `shown`
    // keeps.
    let mut packages = t.program.packages();
    packages.discovered = discovered;
    packages.reuse = reuse;
    packages.check_output = hd_driver::CheckOutput::Diagnostics;
    packages.doc_scopes =
        matches!(goal, Goal::Analyze) && lint.is_some_and(|(_, policy)| !policy.allows_links);
    packages.check_roots = t.only.as_ref().map(|only| {
        std::iter::once(only.clone())
            .chain(docs.iter().map(|d| d.path.clone()))
            .collect()
    });
    let mut out = hd_driver::build_packages(&host, &t.program.package, &packages, goal);
    let Some((linter, policy)) = lint else {
        let mut shown = shown(&out, t, docs);
        relocate_docs(&mut shown, docs);
        return (shown, out.counters.modules_checked);
    };
    if shown(&out, t, docs).iter().any(Diag::is_error) {
        let mut shown = shown(&out, t, docs);
        relocate_docs(&mut shown, docs);
        return (shown, out.counters.modules_checked);
    }

    let root_files: BTreeSet<_> = sources.list().into_iter().map(|entry| entry.path).collect();
    let reached = reached_files(&out, t, docs);
    let selected: Vec<_> = out
        .files
        .iter()
        .enumerate()
        .map(|(file, path)| {
            root_files.contains(path)
                && reached
                    .as_ref()
                    .is_none_or(|reached| reached.get(file).copied().unwrap_or(false))
        })
        .collect();
    let mut command_findings = Vec::new();
    if !policy.all_allow {
        out = hd_driver::build_packages_with_analysis(
            &host,
            &t.program.package,
            &packages,
            goal,
            Some(linter),
        );
    }
    if !shown(&out, t, docs).iter().any(Diag::is_error) {
        // Every lint may be allowed, and the comments are still checked.
        match linter.select(policy, &out, &selected) {
            Ok(findings) => {
                out.diags.append(&findings);
                if matches!(goal, Goal::Analyze) && !policy.allows_links {
                    command_findings = crate::doc_cmd::lint_broken_links(
                        &t.program,
                        &out,
                        (linter, policy),
                        reached.as_deref(),
                    );
                }
            }
            Err(Refused::Allows(errors)) => {
                command_findings.extend(errors.into_iter().map(|(file, line, message)| {
                    Diag::error(None, &message).at(&out.files[file], Some(line))
                }));
            }
            Err(Refused::Stage(why)) => command_findings.push(Diag::error(None, &why)),
        }
    }
    let mut shown = shown(&out, t, docs);
    shown.extend(command_findings);
    relocate_docs(&mut shown, docs);
    (shown, out.counters.modules_checked)
}

fn relocate_docs(shown: &mut [Diag], docs: &[crate::test_cmd::Doc]) {
    for diagnostic in shown {
        if let Some(doc) = docs
            .iter()
            .find(|doc| diagnostic.file.as_ref() == Some(&doc.path))
        {
            doc.relocate(diagnostic);
        }
    }
}

/// Whole-package diagnostics including tests and tasks, as `hd check --all`
/// reports them. The fixing pass uses this so every package entry is
/// considered, as the former standalone command did.
pub(crate) fn fix_package(program: disk::Program, lint: Option<Arc<Linter>>) -> Vec<Diag> {
    let t = Target {
        program,
        only: None,
        member: None,
    };
    check_one(
        t,
        &Options {
            all: true,
            lint,
            ..Options::default()
        },
        &DeferredStore::new(crate::disk_store()),
        None,
    )
    .0
}

pub(crate) fn command(args: &[OsString]) -> ExitCode {
    command_with(args, None)
}

pub(crate) fn lint_command(args: &[OsString], linter: Linter) -> ExitCode {
    command_with(args, Some(&Arc::new(linter)))
}

/// One snapshot for the command. The first miss fills it. Subsequent
/// members validate their own keys. Keep the first compilation on its
/// normal pool so a cold standard library can use the entire job budget.
fn check_targets(ts: Vec<Target>, o: &Options, store: &dyn CacheStore, jobs: usize) -> Checked {
    let reuse = (ts.len() > 1).then(hd_driver::Reuse::for_checks);
    let (mut diags, mut modules_checked) = (Vec::new(), 0);
    let mut show = |member: Option<String>, (mut ds, n): Checked| {
        if let Some(m) = member {
            for d in &mut ds {
                if let Some(f) = &mut d.file {
                    *f = format!("{m}/{f}");
                }
                for e in d.fixes.iter_mut().flat_map(|f| &mut f.edits) {
                    e.file = format!("{m}/{}", e.file);
                }
            }
        }
        diags.extend(ds);
        modules_checked += n;
    };

    // One seed and at least two remaining jobs are needed to overlap work.
    if jobs <= 1 || ts.len() < 3 {
        for t in ts {
            let member = t.member.clone();
            show(member, check_one(t, o, store, reuse.as_ref()));
        }
        return (diags, modules_checked);
    }
    // cost: one probe and one result slot per member. All hits bypass the
    // worker pool. Consume results in request order, including fix edits.
    let mut pending = Vec::new();
    let mut results = Vec::with_capacity(ts.len());
    for (i, t) in ts.into_iter().enumerate() {
        let member = t.member.clone();
        let output = std::sync::OnceLock::new();
        match probe(t, o, store) {
            Ok(work) => pending.push((i, work)),
            Err(pair) => {
                output.set(pair).expect("empty member slot");
            }
        }
        results.push((member, output));
    }

    let run = |(i, work): (usize, Work), ready: &dyn Fn()| {
        let pair = compile(work, store, reuse.as_ref(), ready);
        results[i].1.set(pair).expect("one result per member");
    };
    let mut pending = pending.into_iter();
    if let Some(first) = pending.next() {
        run(first, &|| {});
    }
    if pending.len() <= 1 {
        pending.for_each(|job| run(job, &|| {}));
    } else {
        schedule_members(pending, jobs, run);
    }
    for (member, output) in results {
        show(member, output.into_inner().expect("all members checked"));
    }
    (diags, modules_checked)
}

/// Like Cargo's `Artifact::Metadata`, make the library available to
/// dependent members as soon as its own check ends. Test diagnostics
/// remain local to their member. Use one held task per library with
/// dependents to signal readiness. No worker waits for this signal.
/// cost: O(members + edges) graph space and construction, at most two
/// tasks per member. Priority queue operations add O(members log members)
/// time. Keep the same worker limit as whole-member jobs.
fn schedule_members(
    pending: impl ExactSizeIterator<Item = (usize, Work)>,
    jobs: usize,
    run: impl Fn((usize, Work), &dyn Fn()) + Sync,
) {
    use hd_sched::{TaskGraph, TaskId, TaskKind};
    let mut graph = TaskGraph::default();
    let n = pending.len();
    let mut owners: hd_base::HashMap<_, (usize, bool)> = hd_base::HashMap::default();
    let mut extended = vec![false; n];
    let mut signals = vec![None; n];
    let mut slots = Vec::with_capacity(n);
    // Reserve member IDs first. Only the later IDs signal library
    // completion and have no corresponding Work to run.
    for _ in 0..n {
        graph.add_held(TaskKind::PackageResult, &[], 0);
    }
    for (i, job) in pending.enumerate() {
        let program = &job.1.t.program;
        let mut chained = false;
        for dep in &program.deps {
            let Some(&(p, tests)) = dep.sources.identity().and_then(|key| owners.get(&key)) else {
                continue;
            };
            if !chained && !extended[p] {
                chained = true;
                extended[p] = true;
            }
            let after = if tests {
                *signals[p].get_or_insert_with(|| graph.add_held(TaskKind::PackageResult, &[], 1))
            } else {
                TaskId(p)
            };
            graph.edge(after, TaskId(i));
        }
        if let Some(key) = program.sources.identity() {
            owners.insert(key, (i, job.1.tests));
        }
        slots.push(std::sync::Mutex::new(Some(job)));
        graph.release(TaskId(i));
    }
    // Retain the whole-member chain cover as the pool budget. A
    // library may now wake a successor during its own test check,
    // without growing the worker pool or forking a nested graph.
    let width = extended.into_iter().filter(|used| !used).count();
    let exec = |i: usize, ready: &dyn Fn()| {
        let job = slots[i]
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .expect("one task per workspace member");
        run(job, ready);
    };
    if width <= 1 {
        (0..slots.len()).for_each(|i| exec(i, &|| {}));
    } else {
        let (_, left) = hd_sched::pool::run_pool(graph, jobs.min(width), &|id, _, sp| {
            if id.0 < n {
                exec(id.0, &|| {
                    if let Some(signal) = signals[id.0] {
                        sp.release(signal);
                    }
                });
            }
        });
        // ruled out: each member depends only on libraries of earlier members.
        assert_eq!(left, 0, "unfinished workspace checks");
    }
}

fn command_with(args: &[OsString], lint: Option<&Arc<Linter>>) -> ExitCode {
    let command = if lint.is_some() { "lint" } else { "check" };
    let mut o = match options(args, command) {
        Ok(o) => o,
        Err(e) => return fail(&e),
    };
    o.lint = lint.cloned();
    if o.fix {
        if o.file.is_some()
            || !o.packages.is_empty()
            || o.tests
            || o.summary
            || o.max_errors.is_some()
            || o.json
        {
            return fail(&format!(
                "`hd {command} --fix` works on one whole package and takes no FILE, -p, --tests, --summary, --max-errors, or --format json"
            ));
        }
        return crate::fix::command(command, lint);
    }
    let (mut diags, mut modules_checked) = (Vec::new(), 0);
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4): the entries
    // reach the disk when the store drops, after the report.
    let store = DeferredStore::new(crate::disk_store());
    if o.file.is_some() && !o.packages.is_empty() {
        return fail(&format!(
            "`hd {command}` takes a FILE or `-p NAME`, not both"
        ));
    }
    match targets(o.file.as_ref(), &o.packages, command) {
        Ok(ts) => {
            let jobs = if ts.len() >= 3 && lint.is_none() {
                crate::default_jobs()
            } else {
                1
            };
            (diags, modules_checked) = check_targets(ts, &o, &store, jobs);
        }
        Err(e) => diags.push(Diag::error(None, &e)),
    }
    if lint.is_some() {
        diags.sort_stable_by(|a, b| {
            (&a.file, a.line, a.column, a.code.map(Code::as_str)).cmp(&(
                &b.file,
                b.line,
                b.column,
                b.code.map(Code::as_str),
            ))
        });
    }
    let failed = diags.iter().any(Diag::is_error);
    let status = if failed { HD_FAILURE } else { 0 };
    if o.json {
        let mut text = String::new();
        for d in &diags {
            let _ = writeln!(text, "{}", d.json());
        }
        let summary = Summary {
            status,
            modules_checked: Some(modules_checked),
            ..Summary::of(&diags)
        };
        let _ = writeln!(text, "{}", summary.json());
        print!("{text}");
    } else {
        eprint!("{}", text_report(&diags, &o));
    }
    ExitCode::from(status)
}

/// Narrows a package's sources to what this check covers, and says whether
/// that includes test code. A whole-package check covers the library and
/// the executables (`cli.check.default`); `--tests` adds the test code, its
/// `tests:` blocks, test modules and integration test files
/// (`cli.check.tests`); `--all` adds the tasks too (`cli.check.all`). A
/// FILE of test code or a task brings in its kind. A single-file program is
/// its one file. The layout errors of the files left out, such as
/// `cli.task.beside-directory`, hold whatever the scope, so they are returned.
fn scope(t: &mut Target, o: &Options) -> (bool, Vec<Diag>) {
    let only = t.only.as_deref().map(role_of);
    let tests = o.tests || o.all || only == Some(Role::Test);
    let tasks = o.all || only == Some(Role::Task);
    let keep = |path: &str| match role_of(path) {
        Role::Test => tests,
        Role::Task => tasks,
        Role::Lib | Role::Exe => true,
    };
    if t.program.as_written.is_some() {
        return (tests, Vec::new());
    }
    // A module path never crosses its root (`src`, the test root, `tasks`),
    // so the roots that hold a left-out file are all its layout errors
    // need: one discovery of the whole package is the build's.
    let root = |path: &str| hd_project::Root::of(path).0;
    let left = t.program.sources.only(|path| !keep(path));
    let roots: Vec<_> = left.list().iter().map(|e| root(&e.path)).collect();
    let listed = t.program.sources.only(|path| roots.contains(&root(path)));
    let layout = ModuleTable::discover(&t.program.package, &listed);
    let left_out = layout
        .problems
        .iter()
        .map(|(file, code, message)| (&layout.files[file.idx()], code, message))
        .filter(|(path, _, _)| !keep(path))
        .map(|(path, code, message)| Diag::error(Some(*code), message).at(path, Some(1)))
        .collect();
    t.program.sources.retain(keep);
    (tests, left_out)
}

/// The diagnostics this run reports, in content order. A FILE in a package
/// narrows them to its module and the modules it uses, deeply
/// (`cli.package.file`), and the doc tests of its module; a diagnostic of
/// no file is kept.
fn shown(out: &Output, t: &Target, docs: &[crate::test_cmd::Doc]) -> Vec<Diag> {
    let as_written = t.program.as_written.as_deref();
    let mut all = report::from_output(out, as_written);
    all.extend(crate::caps::required(&t.program, out));
    let Some(reached) = reached_files(out, t, docs) else {
        return all;
    };
    all.into_iter()
        .filter(|d| {
            d.file.as_ref().is_none_or(|file| {
                out.files
                    .iter()
                    .position(|f| f == file)
                    .is_some_and(|i| reached[i])
            })
        })
        .collect()
}

/// FILE checks include its used modules and checked doc-test roots.
fn reached_files(out: &Output, t: &Target, docs: &[crate::test_cmd::Doc]) -> Option<Vec<bool>> {
    let only = t.only.as_ref()?;
    let mut reached = vec![false; out.files.len()];
    let mut stack: Vec<usize> = out
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| *f == only || docs.iter().any(|d| d.path == **f))
        .map(|(i, _)| i)
        .collect();
    while let Some(f) = stack.pop() {
        if !std::mem::replace(&mut reached[f], true) {
            stack.extend(out.uses.get(f).into_iter().flatten().copied());
        }
    }
    Some(reached)
}

/// The text report of `cli.check.*`: each diagnostic, or with `--summary` one
/// line per severity, file, and code. Explicit output limits retain totals.
fn text_report(diags: &[Diag], o: &Options) -> String {
    let mut text = String::new();
    let (mut errors, mut warnings) = (0, 0);
    let mut stopped = false;
    let mut counts: BTreeMap<(&str, &str, &str), usize> = BTreeMap::new();
    for d in diags {
        if d.is_error() {
            errors += 1;
        } else {
            warnings += 1;
        }
        if o.summary {
            let file = d.file.as_deref().unwrap_or("");
            let code = d.code.map_or("", Code::as_str);
            *counts.entry((file, code, d.severity_word())).or_insert(0) += 1;
            continue;
        }
        if stopped {
            continue;
        }
        let _ = writeln!(text, "{}", d.text());
        // Printing stops after the Nth error; the counts keep going.
        stopped = d.is_error() && o.max_errors.is_some_and(|n| errors >= n);
    }
    for ((file, code, severity), n) in &counts {
        let _ = writeln!(text, "{severity}: {file}: {code}: {n}");
    }
    if diags.is_empty() {
        text.push_str("check result: ok.\n");
    } else if o.summary || o.max_errors.is_some() {
        let result = if errors > 0 { "FAILED" } else { "ok" };
        let _ = writeln!(
            text,
            "check result: {result}. errors: {errors}; warnings: {warnings}"
        );
    }
    text
}

#[cfg(all(test, unix))]
mod stored_report_tests {
    use super::*;

    #[test]
    fn adding_and_removing_an_include_invalidates_the_stored_report() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "check-include-source-change",
        );
        write(&dir, "hd.toml", "[package]\nname = \"includes\"\n");
        let plain = "pub fn answer() -> i32: +42\n";
        write(&dir, "src/lib.hd", plain);
        let options = Options {
            tests: true,
            ..Options::default()
        };
        let store = CountingStore::default();
        assert!(run(&dir, &store, &options, None).0.is_empty());
        assert!(run(&dir, &store, &options, None).0.is_empty());
        write(
            &dir,
            "src/lib.hd",
            &format!("## @include(\"missing.md\")\n{plain}"),
        );
        assert!(
            run(&dir, &store, &options, None)
                .0
                .iter()
                .any(|d| d.code == Some(Code::DocInclude))
        );
        write(&dir, "src/lib.hd", plain);
        assert!(run(&dir, &store, &options, None).0.is_empty());
    }
    use hd_testkit::{CountingStore, Scratch};

    /// `check_one` of the package at `root`, listed now: its report and
    /// the cache lookups it made.
    fn run(
        root: &Path,
        store: &CountingStore,
        o: &Options,
        only: Option<&str>,
    ) -> (Vec<Diag>, usize) {
        let t = Target {
            program: disk::load_package(root, "main").expect("package"),
            only: only.map(str::to_owned),
            member: None,
        };
        store.reset();
        let (diags, _) = check_one(t, o, store, None);
        (diags, store.gets())
    }

    /// Scheduling must leave the same cache entries and diagnostics, even
    /// when a warm member appears between two members with work.
    #[test]
    fn workspace_checks_preserve_member_order_and_cache_bytes() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "check-workspace-order",
        );
        let members = ["seed", "zebra", "apple", "middle", "last"];
        for name in members {
            let root = dir.join(name);
            let dep = if name == "last" {
                "\n[dependencies]\napple = { path = \"../apple\" }\n"
            } else {
                ""
            };
            write(
                &root,
                "hd.toml",
                &format!("[package]\nname = \"{name}\"\n{dep}"),
            );
            write(&root, "src/lib.hd", "pub fn answer() -> i32: +42\n");
            write(
                &root,
                "src/f0/mod.hd",
                include_str!(
                    "tests/programs/check_cmd/a_warm_report_replays_with_one_lookup_and_each_change_misses_2.hd"
                ),
            );
        }
        settle();
        let options = Options {
            tests: true,
            ..Options::default()
        };
        let run = |jobs| {
            let store = hd_cache::MemoryStore::default();
            let check = |names: &[&str]| {
                let targets = names
                    .iter()
                    .map(|name| Target {
                        program: disk::load_package(&dir.join(name), "main").expect("package"),
                        member: Some((*name).to_owned()),
                        only: None,
                    })
                    .collect();
                let (ds, n) = check_targets(targets, &options, &store, jobs);
                (text_report(&ds, &options), n)
            };
            // Leave a hit between the seed and the three scheduled checks.
            let _ = check(&["zebra"]);
            let cold = check(&members);
            let warm = check(&members);
            assert_eq!(cold.0, warm.0);
            assert_eq!(warm.1, 0);
            let mut rest = cold.0.as_str();
            for name in members {
                rest = rest
                    .split_once(&format!("{name}/src/f0/mod.hd"))
                    .expect("ordered diagnostic")
                    .1;
            }
            let entries = store
                .drain_new()
                .into_iter()
                .map(|(kind, key)| ((kind, key), store.get(kind, &key).expect("payload")))
                .collect::<hd_base::HashMap<_, _>>();
            assert!(!entries.is_empty());
            (cold, entries)
        };
        let (reference, entries) = run(1);
        for jobs in [2, 8] {
            let (output, actual) = run(jobs);
            assert_eq!(output, reference);
            assert_eq!(actual.len(), entries.len());
            for (key, bytes) in &entries {
                assert!(
                    actual.get(key) == Some(bytes),
                    "different cache payload at {key:?} with {jobs} workers"
                );
            }
        }
    }

    #[test]
    fn library_notifications_stay_within_the_workspace_job_budget() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "check-library-budget",
        );
        let names = ["base", "left", "right", "leaf", "other"];
        for (i, name) in names.iter().enumerate() {
            let root = dir.join(name);
            let deps = match i {
                1 | 2 => "[dependencies]\nbase = { path = \"../base\" }\n",
                3 => {
                    "[dependencies]\nleft = { path = \"../left\" }\nright = { path = \"../right\" }\n"
                }
                _ => "",
            };
            write(
                &root,
                "hd.toml",
                &format!("[package]\nname = \"{name}\"\n{deps}"),
            );
            write(&root, "src/lib.hd", "pub fn answer() -> i32: +42\n");
        }
        for jobs in [2, 3, 8] {
            let options = Options {
                tests: true,
                ..Options::default()
            };
            let store = hd_cache::MemoryStore::default();
            let members: Vec<_> = names
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let t = Target {
                        program: disk::load_package(&dir.join(name), "main").expect("package"),
                        member: Some((*name).to_owned()),
                        only: None,
                    };
                    let work = probe(t, &options, &store).expect("cold package");
                    (i, work)
                })
                .collect();
            let active = AtomicUsize::new(0);
            let ready = names.map(|_| AtomicBool::new(false));
            schedule_members(members.into_iter(), jobs, |(i, _), release| {
                assert!(active.fetch_add(1, SeqCst) < jobs);
                match i {
                    1 | 2 => assert!(ready[0].load(SeqCst)),
                    3 => assert!(ready[1].load(SeqCst) && ready[2].load(SeqCst)),
                    _ => {}
                }
                assert!(!ready[i].swap(true, SeqCst));
                release();
                active.fetch_sub(1, SeqCst);
            });
            assert!(ready.iter().all(|flag| flag.load(SeqCst)));
            assert_eq!(active.load(SeqCst), 0);
        }
    }

    /// Waits until every file written so far has a stamp.
    fn settle() {
        std::thread::sleep(disk::SETTLE + std::time::Duration::from_millis(200));
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    /// `cli.test.doc.source` (#1710): `hd check --tests` reports a doc
    /// test's diagnostic in its source file, end included: the end line maps
    /// through the `##` lines as the start does, and no column names the
    /// doc program's text. A warm run replays the same position.
    #[test]
    fn a_doc_test_diagnostic_ends_in_its_source_file() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "check-doc-end",
        );
        let root = dir.join("p");
        write(&root, "hd.toml", "[package]\nname = \"shop\"\n");
        write(
            &root,
            "src/m.hd",
            include_str!(
                "tests/programs/check_cmd/a_doc_test_diagnostic_ends_in_its_source_file.hd"
            ),
        );
        settle();
        let o = Options {
            tests: true,
            ..Options::default()
        };
        let store = CountingStore::default();
        for run_name in ["cold", "warm"] {
            let (diags, _) = run(&root, &store, &o, None);
            let found: Vec<_> = diags
                .iter()
                .filter(|d| d.message.contains("nothing"))
                .map(|d| {
                    (
                        d.file.as_deref(),
                        d.line,
                        d.column,
                        d.end_line,
                        d.end_column,
                    )
                })
                .collect();
            assert_eq!(
                found,
                [(Some("src/m.hd"), Some(4), None, Some(4), None)],
                "{run_name}: {diags:?}"
            );
        }
    }

    /// Cost Model (#1510): a warm `hd check` or `hd lint`, whole or of a
    /// FILE, with or without `--tests`, replays the stored report with one
    /// cache lookup: no doc-test skim, no source-allow parse, no rendered
    /// docs, no build. Its report equals the run that stored it, warnings,
    /// lint findings, doc-test errors and capability rows included. An
    /// edit, an added file, a removed file and a manifest edit each miss.
    #[test]
    fn a_warm_report_replays_with_one_lookup_and_each_change_misses() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "check-stored-report",
        );
        let root = dir.join("p");
        write(
            &root,
            "hd.toml",
            "[package]\nname = \"shop\"\n\n[capabilities]\nConsole = true\n",
        );
        write(
            &root,
            "src/main.hd",
            include_str!(
                "tests/programs/check_cmd/a_warm_report_replays_with_one_lookup_and_each_change_misses.hd"
            ),
        );
        // f0's doc test fails to check; f1 holds a lint finding.
        write(
            &root,
            "src/f0/mod.hd",
            include_str!(
                "tests/programs/check_cmd/a_warm_report_replays_with_one_lookup_and_each_change_misses_2.hd"
            ),
        );
        write(
            &root,
            "src/f1/mod.hd",
            include_str!(
                "tests/programs/check_cmd/a_warm_report_replays_with_one_lookup_and_each_change_misses_3.hd"
            ),
        );
        for i in 2..12 {
            write(
                &root,
                &format!("src/f{i}/mod.hd"),
                &format!("pub fn v() -> i32: {i}\n"),
            );
        }
        settle();
        let lint = Some(Arc::new(Linter::new(Vec::new())));
        let runs = [
            Options::default(),
            Options {
                tests: true,
                ..Options::default()
            },
            Options {
                lint: lint.clone(),
                ..Options::default()
            },
            Options {
                lint,
                tests: true,
                ..Options::default()
            },
        ];
        let store = CountingStore::default();
        let mut reports = Vec::new();
        for o in &runs {
            for only in [None, Some("src/f1/mod.hd")] {
                let (cold, _) = run(&root, &store, o, only);
                let (warm, gets) = run(&root, &store, o, only);
                assert_eq!(
                    warm,
                    cold,
                    "tests {}, lint {}, {only:?}",
                    o.tests,
                    o.lint.is_some()
                );
                // Stamp table and stored report, plus one include-source-list
                // lookup for documentation readers, independent of package size.
                assert_eq!(
                    gets,
                    2 + usize::from(o.tests || o.lint.is_some()),
                    "tests {}, lint {}, {only:?}",
                    o.tests,
                    o.lint.is_some()
                );
                reports.push(cold);
            }
        }
        let codes = |d: &[Diag]| {
            d.iter()
                .filter_map(|d| d.code)
                .map(Code::as_str)
                .collect::<Vec<_>>()
        };
        assert!(
            codes(&reports[5]).contains(&"unused-local-binding"),
            "{:?}",
            reports[5]
        );
        assert!(
            reports[2].iter().any(|d| d.message.contains("nothing")),
            "{:?}",
            reports[2]
        );
        let lint = &runs[2];
        let changes: [(&str, &dyn Fn()); 4] = [
            ("an edit", &|| {
                write(
                    &root,
                    "src/f1/mod.hd",
                    include_str!(
                        "tests/programs/check_cmd/a_warm_report_replays_with_one_lookup_and_each_change_misses_4.hd"
                    ),
                );
            }),
            ("an added file", &|| {
                write(&root, "src/g/x.hd", "pub fn x() -> i32: y\n");
            }),
            // `main` uses the removed module.
            ("a removed file", &|| {
                std::fs::remove_file(root.join("src/f1/mod.hd")).expect("remove");
            }),
            ("a manifest edit", &|| {
                write(&root, "hd.toml", "[package]\nname = \"shop\"\n");
            }),
        ];
        let mut last = run(&root, &store, lint, None).0;
        for (change, apply) in changes {
            apply();
            settle();
            let (report, gets) = run(&root, &store, lint, None);
            assert!(gets > 1, "{change} misses");
            assert_ne!(report, last, "{change}");
            let (again, gets) = run(&root, &store, lint, None);
            assert_eq!((&again, gets), (&report, 3), "after {change}");
            last = report;
        }
        assert!(
            last.iter().any(|d| d.message.contains("Console")),
            "the manifest no longer lists `Console`: {last:?}"
        );
    }

    /// Cost Model (#1510): a warm `hd check FILE` or `hd lint FILE` of a
    /// single-file program replays its report with one lookup beside its
    /// stamp table's (`hd_driver::stamps`), though the
    /// file reaches std modules. The report names the file as the command
    /// line wrote it, so another spelling of it stores its own; a settled
    /// edit misses.
    #[test]
    fn a_warm_single_file_report_replays_with_one_lookup() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "check-stored-single-file",
        );
        let file = dir.join("alone.hd");
        let text = |n: i32| format!("pub fn main() -> void:\n    unread := +{n}\n");
        std::fs::write(&file, text(1)).expect("file");
        settle();
        let store = CountingStore::default();
        let run = |path: &Path, o: &Options| {
            let t = Target {
                program: disk::load_file(path).expect("file"),
                only: None,
                member: None,
            };
            store.reset();
            let (diags, _) = check_one(t, o, &store, None);
            (diags, store.gets())
        };
        let lint = Options {
            lint: Some(Arc::new(Linter::new(Vec::new()))),
            ..Options::default()
        };
        for o in [&Options::default(), &lint] {
            let (cold, gets) = run(&file, o);
            assert!(gets > 3, "cold, {gets} lookups");
            let (warm, gets) = run(&file, o);
            assert_eq!((&warm, gets), (&cold, 2), "lint {}", o.lint.is_some());
        }
        let (named, _) = run(&file, &lint);
        assert!(
            named
                .iter()
                .any(|d| d.code == Some(Code::UnusedLocalBinding)),
            "{named:?}"
        );
        let spelled = dir.join(".").join("alone.hd");
        let (other, gets) = run(&spelled, &lint);
        assert!(gets > 1, "another spelling stores its own report");
        let (again, gets) = run(&spelled, &lint);
        assert_eq!((&again, gets), (&other, 2));
        std::fs::write(&file, text(2)).expect("edit");
        settle();
        let (_, gets) = run(&file, &lint);
        assert!(gets > 1, "an edit misses");
        assert_eq!(run(&file, &lint).1, 2, "warm after the edit");
    }
}
