//! The checks that `hd check` and `hd lint` ask for: a scope of a package
//! through checking and coherence, with no collection or emission. The program
//! `hd` reads the command line, says what is checked, and makes and prints the
//! report (`selfhost/src/command/check_plan.hd`); `check_jobs.hd` there has
//! what each job holds.

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::{CacheStore, DeferredStore};
use hd_driver::{Goal, Host, Output, Reuse};
use hd_project::SourceSet as _;

use crate::doc_include::Trace;
use crate::kept::{self, Holds};
use crate::report::{self, Diag};
use crate::{Wall, asked, disk, doc_job, executor, test_cmd};

/// The targets of the last `check`, which later jobs name by their places.
static CHECK: Mutex<Vec<Target>> = Mutex::new(Vec::new());

/// A program to check.
struct Target {
    program: disk::Program,
    scopes: Vec<Scope>,
    /// What its roles share, once other targets have filled their own.
    reuse: Reuse,
}

/// The files that a check covers, and the key of its report.
struct Scope {
    sources: disk::DiskSources,
    key: Option<hd_driver::ResultKey>,
}

/// One check of a scope (`Role` of `check_jobs.hd`).
struct Role {
    target: usize,
    scope: usize,
    docs: Vec<(String, String)>,
    roots: Option<Vec<String>>,
    tests: bool,
    lints: bool,
    texts: bool,
    links: bool,
}

impl Target {
    fn new(program: disk::Program, scopes: Vec<(Hash128, Vec<String>)>) -> Target {
        // The report is hd's words, which its program may change.
        let scope = |(tag, without): (Hash128, Vec<String>)| {
            let without: hd_base::HashSet<String> = without.into_iter().collect();
            let mut sources = program.sources.clone();
            sources.retain(|path| !without.contains(path));
            let mut job = hd_base::StableHasher::new("check-report");
            job.hash(tag);
            job.hash(hd_base::hash128(hd_stages::HD));
            let key = program.key(&sources, job);
            Scope { sources, key }
        };
        Target {
            scopes: scopes.into_iter().map(scope).collect(),
            program,
            reuse: Reuse::default(),
        }
    }
}

/// `check`: what the cache has of the targets that the job names, with the
/// texts that it holds in place of what is on disk.
pub(crate) fn targets(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let named: Vec<_> = (0..r.count())
        .map(|_| {
            let number = asked::number(r);
            let scopes = (0..r.count()).map(|_| (r.hash(), strings(r)));
            (number, scopes.collect::<Vec<_>>(), r.u8() == 1)
        })
        .collect();
    let written: Vec<(&str, &str)> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    asked::whole(r)?;
    // The check before may have entries that this one reads.
    crate::join_publishing();
    let store = DeferredStore::new(crate::disk_store());
    let mut out = Writer::default();
    out.len_of(&named);
    let mut targets = Vec::with_capacity(named.len());
    for (number, scopes, documented) in named {
        let mut program = asked::loaded(number)?;
        for (listed, text) in &written {
            program.sources.set_text(listed, text);
        }
        let target = Target::new(program, scopes);
        kept(&target, documented, &store, &mut out);
        targets.push(target);
    }
    crate::publish_last(store);
    *held() = targets;
    Ok(out.bytes)
}

fn held() -> std::sync::MutexGuard<'static, Vec<Target>> {
    CHECK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn strings(r: &mut Reader<'_>) -> Vec<String> {
    (0..r.count()).map(|_| r.str().to_owned()).collect()
}

/// What `store` has of `target`: the report of its last scope that has one, and
/// unless that is its last the flags of its files, when the check is
/// `documented`.
///
/// cost: one lookup for a check whose inputs an earlier one had, before any
/// file is read.
fn kept(target: &Target, documented: bool, store: &dyn CacheStore, out: &mut Writer) {
    let report = target.scopes.iter().enumerate().rev().find_map(|(i, s)| {
        let report = kept::read(&target.program, s.key, Holds::Report, store)?;
        Some((i, report))
    });
    let last = target.scopes.last().filter(|_| {
        documented
            && report
                .as_ref()
                .is_none_or(|(i, _)| i + 1 < target.scopes.len())
    });
    out.u8(u8::from(report.is_some()));
    if let Some((scope, report)) = report {
        out.u32(place(scope));
        out.bytes.extend(report);
    }
    let flags = last.map_or_else(Vec::new, |scope| {
        hd_driver::source_flags(&target.program.package, &scope.sources, store)
    });
    test_cmd::put_flags(out, &flags);
}

fn place(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// `check roles`: runs the roles that the job names, and answers with what each
/// found.
pub(crate) fn roles(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let roles: Vec<Role> = (0..r.count()).map(|_| role(&mut r)).collect();
    asked::whole(&r)?;
    let targets = held();
    let there = |role: &Role| {
        (targets.get(role.target)).is_some_and(|target| role.scope < target.scopes.len())
    };
    if !roles.iter().all(there) {
        return Err("internal: no such check".to_owned());
    }
    let store = crate::last_store();
    let found = ran(&targets, roles, &store, None);
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4).
    crate::publish_last(store);
    let mut out = Writer::default();
    out.len_of(&found);
    for found in found {
        out.bytes.extend(found);
    }
    Ok(out.bytes)
}

fn role(r: &mut Reader<'_>) -> Role {
    let (target, scope) = (r.u32() as usize, r.u32() as usize);
    let docs = (0..r.count()).map(|_| (r.str().to_owned(), r.str().to_owned()));
    let docs = docs.collect();
    let roots = (r.u8() == 1).then(|| strings(r));
    let mut flag = || r.u8() == 1;
    Role {
        target,
        scope,
        docs,
        roots,
        // In the order of `Role`'s own fields.
        tests: flag(),
        lints: flag(),
        texts: flag(),
        links: flag(),
    }
}

/// `check keep`: keeps the reports that the program made.
pub(crate) fn keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let store = crate::last_store();
    let targets = held();
    for _ in 0..r.count() {
        let (target, scope) = (r.u32() as usize, r.u32() as usize);
        let trace = Trace::read(r);
        let report = r.blob();
        let target = targets.get(target).ok_or("internal: no such check")?;
        let key = target.scopes.get(scope).and_then(|scope| scope.key);
        kept::write(
            &target.program,
            key,
            Holds::Report,
            &store,
            Some(&trace),
            report,
        );
    }
    crate::publish_last(store);
    asked::whole(r)?;
    Ok(Vec::new())
}

/// Runs one role: what it found, as `Ran` of `check_jobs.hd` is read.
fn run(target: &Target, role: &Role, store: &dyn CacheStore, reuse: Option<&Reuse>) -> Vec<u8> {
    let clock = Wall(Instant::now());
    let mut sources = std::borrow::Cow::Borrowed(&target.scopes[role.scope].sources);
    for (path, text) in &role.docs {
        sources.to_mut().add_synthetic(path, text);
    }
    let sources: &disk::DiskSources = &sources;
    let program = &target.program;
    let host = Host {
        std: program.std,
        render_tir: &[],
        sources,
        store,
        clock: &clock,
        executor: executor(),
    };
    let mut packages = program.packages();
    packages.reuse = reuse;
    packages.check_output = hd_driver::CheckOutput::Diagnostics;
    packages.doc_scopes = role.links;
    packages.lints = role.lints;
    packages.check_roots.clone_from(&role.roots);
    let goal = if role.tests {
        Goal::CheckTests
    } else {
        Goal::Analyze
    };
    let out = hd_driver::build_packages(&host, &program.package, &packages, &goal);
    found(program, role, sources, out)
}

fn found(
    program: &disk::Program,
    role: &Role,
    sources: &disk::DiskSources,
    mut out: Output,
) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(&out.counters.modules_checked);
    for module in &out.counters.modules_checked {
        w.str(module);
    }
    let as_written = program.as_written.as_deref();
    let mut reports = report::from_output(&out, as_written);
    reports.extend(out.ungranted.iter().cloned());
    let failed = reports.iter().any(Diag::is_error);
    w.bytes.extend(hd_driver::diagnostics::encode(&reports));
    w.len_of(&out.files);
    for file in &out.files {
        w.str(file);
    }
    let uses = role.roots.as_ref().map_or(&[][..], |_| &out.uses);
    w.len_of(uses);
    for used in uses {
        w.len_of(used);
        for file in used {
            w.u32(place(*file));
        }
    }
    // The findings, in the order of their reports.
    std::mem::swap(&mut out.diags, &mut out.analysis_diags);
    let order = out.diags.content_order();
    w.len_of(&order);
    for row in order {
        let span = out.diags.primary[row];
        w.u32(span.file.raw());
        w.u32(span.lo);
        w.u32(span.hi);
    }
    let findings = report::from_output(&out, as_written);
    w.bytes.extend(hd_driver::diagnostics::encode(&findings));
    let own: hd_base::HashSet<String> = if role.texts {
        sources.list().into_iter().map(|entry| entry.path).collect()
    } else {
        hd_base::HashSet::default()
    };
    let texts: Vec<_> = (0..)
        .zip(&out.files)
        .filter(|(_, file)| own.contains(*file))
        .filter_map(|(at, _)| Some((at, out.texts.get(at)?)))
        .collect();
    w.len_of(&texts);
    for (at, text) in texts {
        w.u32(place(at));
        w.str(text);
    }
    let links = role.links && !failed;
    w.u8(u8::from(links));
    if links {
        doc_job::material(Some(program), &out, &mut w);
    }
    w.bytes
}

/// What each of `roles` found, those of a target together. A target's roles run
/// one after the other, and share what they read of other packages.
///
/// One snapshot for the command. The first target fills it, and later ones
/// validate their own keys. Keep the first compilation on its normal pool so a
/// cold standard library can use the entire job budget.
fn ran(
    targets: &[Target],
    roles: Vec<Role>,
    store: &dyn CacheStore,
    jobs: Option<usize>,
) -> Vec<Vec<u8>> {
    // cost: one slot for each role. The results are in the order of the roles.
    let results: Vec<_> = (0..roles.len())
        .map(|_| std::sync::OnceLock::new())
        .collect();
    let mut works: Vec<(usize, Vec<(usize, Role)>)> = Vec::new();
    for (i, role) in roles.into_iter().enumerate() {
        match works
            .last_mut()
            .filter(|(target, _)| *target == role.target)
        {
            Some((_, roles)) => roles.push((i, role)),
            None => works.push((role.target, vec![(i, role)])),
        }
    }
    let Some(Target { reuse: shared, .. }) = targets.first() else {
        return Vec::new();
    };
    let run = |(target, roles): (usize, Vec<(usize, Role)>), ready: &dyn Fn()| {
        let target = &targets[target];
        let member = (targets.len() > 1 && target.scopes.len() > 1)
            .then(|| shared.for_member())
            .flatten();
        let reuse = member.as_ref().or(if targets.len() > 1 {
            Some(shared)
        } else {
            (target.scopes.len() > 1).then_some(&target.reuse)
        });
        for (i, role) in roles {
            if role.tests {
                ready();
            }
            let set = results[i].set(run(target, &role, store, reuse));
            set.expect("one result for a role");
        }
    };
    // One seed and at least two remaining jobs are needed to overlap work.
    let jobs = jobs.unwrap_or_else(|| {
        if works.len() < 3 {
            1
        } else {
            crate::default_jobs()
        }
    });
    let mut works = works.into_iter();
    if jobs > 1
        && let Some(first) = works.next()
    {
        run(first, &|| {});
    }
    if jobs <= 1 || works.len() <= 1 {
        works.for_each(|work| run(work, &|| {}));
    } else {
        let works = works.map(|work| (work.0, work));
        schedule_members(targets, works, jobs, run);
    }
    let results = results.into_iter();
    results
        .map(|found| found.into_inner().expect("every role ran"))
        .collect()
}

/// Like Cargo's `Artifact::Metadata`, make the library available to
/// dependent members as soon as its own check ends. Test diagnostics
/// remain local to their member. Use one held task per library with
/// dependents to signal readiness. No worker waits for this signal.
/// cost: O(members + edges) graph space and construction, at most two
/// tasks per member. Priority queue operations add O(members log members)
/// time. Keep the same worker limit as whole-member jobs.
fn schedule_members<Work: Send>(
    targets: &[Target],
    pending: impl ExactSizeIterator<Item = (usize, Work)>,
    jobs: usize,
    run: impl Fn(Work, &dyn Fn()) + Sync,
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
    for (i, (target, job)) in pending.enumerate() {
        let Target {
            program, scopes, ..
        } = &targets[target];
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
            owners.insert(key, (i, scopes.len() > 1));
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

#[cfg(all(test, unix))]
mod tests {
    use std::path::Path;

    use hd_testkit::{CountingStore, Scratch};

    use super::*;

    fn scratch(name: &str) -> Scratch {
        Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            name,
        )
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    /// The check of all of `program` with its tests, as `hd` asks for it.
    fn target(program: disk::Program) -> Target {
        let listed = program.sources.list().into_iter().map(|entry| entry.path);
        let tests = listed.filter(|path| path.starts_with("tests/")).collect();
        Target::new(program, vec![(Hash128(1), tests), (Hash128(2), Vec::new())])
    }

    fn role(target: usize, scope: usize, lints: bool) -> Role {
        Role {
            target,
            scope,
            docs: Vec::new(),
            roots: None,
            tests: scope == 1,
            lints,
            texts: lints,
            links: false,
        }
    }

    /// Whether `store` has the report of `target`, and the lookups that said so.
    /// A check without one runs, and its report is kept.
    fn check(target: Target, store: &CountingStore) -> (bool, usize) {
        store.reset();
        let mut out = Writer::default();
        kept(&target, false, store, &mut out);
        let (there, gets) = (out.bytes[0] == 1, store.gets());
        if !there {
            let targets = [target];
            let roles = vec![role(0, 0, false), role(0, 1, false)];
            let found = ran(&targets, roles, store, None);
            assert_eq!(found.len(), 2);
            let [target] = targets;
            let trace = Trace::default();
            let key = target.scopes[1].key;
            let kind = Holds::Report;
            kept::write(&target.program, key, kind, store, Some(&trace), b"told");
        }
        (there, gets)
    }

    /// Cost Model (#1510): a warm `hd check` of a package or a file takes the
    /// report that an earlier one kept with one cache lookup. An edit, an added
    /// file, a removed file and a manifest edit each miss.
    #[test]
    fn a_kept_report_is_one_lookup_and_each_change_misses() {
        let dir = scratch("check-kept-report");
        let root = dir.join("p");
        let manifest = "[package]\nname = \"shop\"\n";
        write(&root, "hd.toml", manifest);
        write(&root, "src/lib.hd", "pub fn v() -> i32: 1\n");
        write(&root, "tests/a.hd", "use shop.v\nit(\"one\"): _ := v()\n");
        let store = CountingStore::default();
        let run = |change: &str| {
            let load = || target(disk::load_package(&root).expect("package"));
            assert!(!check(load(), &store).0, "{change} misses");
            assert_eq!(check(load(), &store), (true, 1), "after {change}");
        };
        run("nothing");
        write(&root, "src/lib.hd", "pub fn v() -> i32: 2\n");
        run("an edit");
        write(&root, "src/b.hd", "pub fn w() -> i32: 2\n");
        run("an added file");
        std::fs::remove_file(root.join("src/b.hd")).expect("remove");
        write(&root, "src/lib.hd", "pub fn v() -> i32: 3\n");
        run("a removed file");
        write(
            &root,
            "hd.toml",
            &format!("{manifest}version = \"0.1.0\"\n"),
        );
        run("a manifest edit");

        let file = dir.join("alone.hd");
        std::fs::write(&file, "pub fn main() -> void: pass\n").expect("file");
        let alone = |path: &Path| target(disk::load_file(path).expect("file"));
        assert!(!check(alone(&file), &store).0);
        assert_eq!(check(alone(&file), &store), (true, 1));
        // The report names the file as the command line does.
        let spelled = dir.join(".").join("alone.hd");
        assert!(!check(alone(&spelled), &store).0);
    }

    /// A report that includes a file is there while the file is as it was.
    #[test]
    fn a_kept_report_holds_while_what_it_includes_does() {
        let dir = scratch("check-include");
        write(&dir, "hd.toml", "[package]\nname = \"shop\"\n");
        write(&dir, "src/lib.hd", "pub fn v() -> i32: 1\n");
        write(&dir, "g.md", "one");
        let target = target(disk::load_package(&dir).expect("package"));
        let store = CountingStore::default();
        let guide = hd_run::canonicalize(dir.join("g.md")).expect("a file");
        let mut row = Writer::default();
        row.len_of(&[()]);
        row.str("g.md");
        row.str(&guide.to_string_lossy());
        row.hash(hd_project::content_stamp(b"one"));
        let (program, key) = (&target.program, target.scopes[1].key);
        let trace = Trace::read(&mut Reader::new(&row.bytes));
        kept::write(program, key, Holds::Report, &store, Some(&trace), b"told");
        let there = || kept::read(program, key, Holds::Report, &store).is_some();
        assert!(there());
        write(&dir, "g.md", "two");
        assert!(!there());
        write(&dir, "g.md", "one");
        assert!(there());
    }

    /// Scheduling leaves the same cache entries and results, at every number of
    /// jobs.
    #[test]
    fn workspace_checks_give_the_same_results_and_cache_bytes() {
        let dir = scratch("check-workspace-order");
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
            write(&root, "src/f0/mod.hd", "pub fn zero() -> i32: 0\n");
        }
        let check = |names: &[&str], store: &hd_cache::MemoryStore, jobs| {
            let targets: Vec<Target> = (names.iter())
                .map(|name| target(disk::load_package(&dir.join(name)).expect("package")))
                .collect();
            let roles = |lints| {
                let roles = (0..targets.len()).flat_map(|t| [(t, 0), (t, 1)]);
                let roles = roles.map(|(t, s)| {
                    let mut role = role(t, s, lints);
                    if role.tests {
                        let doc = "use pkg.f0.{nothing}\n".to_owned();
                        role.docs.push(("tests/$doc0.hd".to_owned(), doc));
                    }
                    role
                });
                roles.collect()
            };
            let mut found = ran(&targets, roles(false), store, Some(jobs));
            found.extend(ran(&targets, roles(true), store, Some(jobs)));
            found
        };
        // The process keeps std's names once it has them, and only the check
        // that finds them stores them.
        check(&["seed"], &hd_cache::MemoryStore::default(), 1);
        let run = |jobs| {
            let store = hd_cache::MemoryStore::default();
            let found = check(&members, &store, jobs);
            let entries = store
                .drain_new()
                .into_iter()
                .map(|(kind, key)| ((kind, key), store.get(kind, &key).expect("payload")))
                .collect::<hd_base::HashMap<_, _>>();
            assert!(!entries.is_empty());
            (found, entries)
        };
        let (reference, entries) = run(1);
        for jobs in [2, 8] {
            let (found, actual) = run(jobs);
            assert!(found == reference, "other results with {jobs} workers");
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
        let dir = scratch("check-library-budget");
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
        let targets = names.map(|name| {
            let program = disk::load_package(&dir.join(name)).expect("package");
            target(program)
        });
        for jobs in [2, 3, 8] {
            let active = AtomicUsize::new(0);
            let ready = names.map(|_| AtomicBool::new(false));
            let works = (0..names.len()).map(|i| (i, i));
            schedule_members(&targets, works, jobs, |i, release| {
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
}
