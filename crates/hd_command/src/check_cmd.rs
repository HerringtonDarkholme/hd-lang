//! The checks that `hd check`, `hd lint`, and `hd doc --std` ask for: a scope
//! of a package through checking and coherence, with no collection or emission.
//! The program `hd` reads the command line, says what is checked, and makes and
//! prints the report (`selfhost/src/command/check_plan.hd`); `check_jobs.hd`
//! there has what each job holds.

use std::sync::Mutex;

use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_driver::diagnostics::Diag;
use hd_driver::sched::pool::{After, Jobs};
use hd_driver::{Goal, Output, Packages};
use hd_project::SourceSet as _;

use crate::{asked, disk, executor, with_host};

/// A program to check.
struct Target {
    program: disk::Program,
    /// The files that each of its checks covers.
    scopes: Vec<disk::DiskSources>,
}

/// One check of a scope (`Role` of `check_jobs.hd`).
struct Role {
    scope: usize,
    docs: Vec<(String, String)>,
    roots: Option<Vec<String>>,
    tests: bool,
    lints: bool,
    texts: bool,
    links: bool,
}

impl Target {
    fn new(program: disk::Program, scopes: Vec<Vec<String>>) -> Target {
        let scopes = scopes.into_iter().map(|without| scope(&program, without));
        Target {
            scopes: scopes.collect(),
            program,
        }
    }
}

/// The files of `program` besides `without`.
fn scope(program: &disk::Program, without: Vec<String>) -> disk::DiskSources {
    let without: hd_base::HashSet<String> = without.into_iter().collect();
    let mut sources = program.sources.clone();
    sources.retain(|path| !without.contains(path));
    sources
}

/// The texts that a job has in place of what is on disk.
fn written<'a>(r: &mut Reader<'a>) -> Vec<(&'a str, &'a str)> {
    (0..r.count()).map(|_| (r.str(), r.str())).collect()
}

/// The program that a job names, with those texts.
fn program(r: &mut Reader<'_>, written: &[(&str, &str)]) -> Result<disk::Program, String> {
    let mut program = asked::loaded(asked::number(r))?;
    for (listed, text) in written {
        program.sources.set_text(listed, text);
    }
    Ok(program)
}

/// `flags`: what each source file of a program holds, from its skim, read only
/// for a changed file.
pub(crate) fn flags(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let written = written(r);
    let store = crate::last_store();
    let mut out = Writer::default();
    let programs = r.count();
    out.u32(place(programs));
    for _ in 0..programs {
        let program = program(r, &written)?;
        let sources = scope(&program, asked::strings(r));
        let flags = hd_driver::source_flags(&program.package, &sources, &store);
        out.len_of(&flags);
        for file in &flags {
            out.str(&file.path);
            let held = [file.tests_block, file.fences, file.doc_includes];
            out.u8((0..)
                .zip(held)
                .map(|(bit, held)| u8::from(held) << bit)
                .sum());
        }
    }
    asked::whole(r)?;
    crate::publish_last(store);
    Ok(out.bytes)
}

fn place(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// Checks std as `hd check` does: its reports, and if none is an error what the
/// doc pages need ([`exported`]). The scope of each module is what links
/// resolve in.
///
/// cost: one check of std, and a copy of the units' interfaces.
pub(crate) fn check_std() -> Result<Vec<u8>, String> {
    let store = crate::last_store();
    let std = crate::stdlib::library()?;
    let packages = Packages {
        doc_scopes: true,
        ..Packages::default()
    };
    let output = with_host(std, std, &store, executor(), |host| {
        hd_driver::build_packages(host, "std", &packages, &Goal::Analyze)
    });
    let mut out = Writer {
        bytes: hd_driver::diagnostics::encode(&output.reports),
    };
    let shown = !output.reports.iter().any(Diag::is_error);
    out.u8(u8::from(shown));
    if shown {
        exported(&output, &mut out);
    }
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4).
    crate::publish_last(store);
    Ok(out.bytes)
}

/// The roles of one target, which run one after the other, and the earlier
/// works that they wait for (`Work` of `check_jobs.hd`).
struct Work {
    target: usize,
    after: Vec<After>,
    roles: Vec<Role>,
}

/// `check`: runs the works that the job names, and answers with what each role
/// found.
pub(crate) fn check(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let written = written(&mut r);
    let targets = (0..r.count())
        .map(|_| {
            let program = program(&mut r, &written)?;
            let scopes = (0..r.count()).map(|_| asked::strings(&mut r)).collect();
            Ok(Target::new(program, scopes))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let width = r.u32() as usize;
    let works: Vec<Work> = (0..r.count()).map(|_| work(&mut r)).collect();
    asked::whole(&r)?;
    let there = |work: &Work| {
        let target = targets.get(work.target);
        target.is_some_and(|t| work.roles.iter().all(|role| role.scope < t.scopes.len()))
    };
    if !works.iter().all(there) {
        return Err("internal: no such check".to_owned());
    }
    let store = crate::last_store();
    // The load of the machine counts only for works beside each other.
    let threads = if width > 1 {
        width.min(crate::default_jobs())
    } else {
        1
    };
    let found = ran(&targets, &works, threads, &store);
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4).
    crate::publish_last(store);
    let mut out = Writer::default();
    out.len_of(&found);
    for found in found {
        out.bytes.extend(found);
    }
    Ok(out.bytes)
}

fn work(r: &mut Reader<'_>) -> Work {
    let target = r.u32() as usize;
    let after = (0..r.count()).map(|_| {
        // The first work has ended before any other starts.
        let at = (r.u32() as usize).saturating_sub(1);
        if asked::flag(r) {
            After::Done(at)
        } else {
            After::Ready(at)
        }
    });
    Work {
        target,
        after: after.collect(),
        roles: (0..r.count()).map(|_| role(r)).collect(),
    }
}

fn role(r: &mut Reader<'_>) -> Role {
    let scope = r.u32() as usize;
    let docs = (0..r.count()).map(|_| (r.str().to_owned(), r.str().to_owned()));
    let docs = docs.collect();
    let roots = asked::flag(r).then(|| asked::strings(r));
    let mut flag = || asked::flag(r);
    Role {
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

/// Runs one role: what it found, as `Ran` of `check_jobs.hd` is read.
fn run(target: &Target, role: &Role, store: &dyn CacheStore) -> Vec<u8> {
    let mut sources = std::borrow::Cow::Borrowed(&target.scopes[role.scope]);
    for (path, text) in &role.docs {
        sources.to_mut().add_synthetic(path, text);
    }
    let sources: &disk::DiskSources = &sources;
    let program = &target.program;
    let mut packages = program.packages();
    packages.check_output = hd_driver::CheckOutput::Diagnostics;
    packages.doc_scopes = role.links;
    packages.lints = role.lints;
    packages.check_roots.clone_from(&role.roots);
    let goal = if role.tests {
        Goal::CheckTests
    } else {
        Goal::Analyze
    };
    let out = with_host(program.std, sources, store, executor(), |host| {
        hd_driver::build_packages(host, &program.package, &packages, &goal)
    });
    found(role, sources, out)
}

fn found(role: &Role, sources: &disk::DiskSources, mut out: Output) -> Vec<u8> {
    let mut w = Writer::default();
    asked::put_texts(&mut w, &out.counters.modules_checked);
    let mut reports = out.reports.clone();
    reports.extend(out.ungranted.iter().cloned());
    let failed = reports.iter().any(Diag::is_error);
    w.bytes.extend(hd_driver::diagnostics::encode(&reports));
    asked::put_texts(&mut w, &out.files);
    let uses = role.roots.as_ref().map_or(&[][..], |_| &out.uses);
    w.len_of(uses);
    for used in uses {
        w.len_of(used);
        for file in used {
            w.u32(place(*file));
        }
    }
    // The findings, in the order of their reports.
    out.show_findings();
    let rows: Vec<_> = out.diags.rows().collect();
    w.len_of(&rows);
    for row in &rows {
        let span = row.primary;
        w.u32(span.file.raw());
        w.u32(span.lo);
        w.u32(span.hi);
    }
    w.bytes.extend(hd_driver::diagnostics::encode(&out.reports));
    let own: hd_base::HashSet<String> = if role.texts && !failed {
        sources.list().into_iter().map(|entry| entry.path).collect()
    } else {
        hd_base::HashSet::default()
    };
    // Only files mentioning `lint-allow:` can hold site suppressions
    // (`selfhost/src/command/check_plan.hd`), so skip copying other files over
    // the wire.
    let texts: Vec<_> = (0..)
        .zip(&out.files)
        .filter(|(_, file)| own.contains(*file))
        .filter_map(|(at, _)| {
            let text = out.texts.get(at)?;
            text.contains("lint-allow:").then_some((at, text))
        })
        .collect();
    w.len_of(&texts);
    for (at, text) in texts {
        w.u32(place(at));
        w.str(text);
    }
    let links = role.links && !failed;
    w.u8(u8::from(links));
    if links {
        exported(&out, &mut w);
    }
    w.bytes
}

/// What a check says of the modules, for their doc pages: those that other
/// packages see, the scopes and the units' interfaces.
fn exported(output: &Output, out: &mut Writer) {
    asked::put_texts(out, &output.doc_pages);
    out.len_of(&output.scopes);
    for (module, names) in &output.scopes {
        out.str(module);
        out.bytes.extend_from_slice(names);
    }
    out.len_of(&output.ifaces);
    for (unit, blob) in &output.ifaces {
        out.str(unit);
        out.blob(blob.as_ref());
    }
}

/// What each role of `works` found, in their order. The first work runs alone,
/// on the whole job budget, and stores what the later ones share, such as a
/// cold standard library. The others then run on `threads`.
fn ran(targets: &[Target], works: &[Work], threads: usize, store: &dyn CacheStore) -> Vec<Vec<u8>> {
    if works.is_empty() {
        return Vec::new();
    }
    let results: Vec<Mutex<Vec<Vec<u8>>>> = works.iter().map(|_| Mutex::default()).collect();
    let run = |at: usize, ready: &dyn Fn()| {
        let work = &works[at];
        let target = &targets[work.target];
        let found = work.roles.iter().enumerate().map(|(idx, role)| {
            // The library is checked, and no other work reads the test code.
            if role.tests && idx > 0 {
                ready();
            }
            run(target, role, store)
        });
        let found = found.collect();
        *crate::lock(&results[at]) = found;
    };
    if threads <= 1 {
        (0..works.len()).for_each(|at| run(at, &|| {}));
    } else {
        run(0, &|| {});
        let mut graph = Jobs::default();
        for work in &works[1..] {
            graph.add(&work.after);
        }
        hd_driver::sched::pool::run_pool(graph, threads, &|at, ready| run(at + 1, ready));
    }
    (results.into_iter())
        .flat_map(|found| {
            found
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        })
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::Path;

    use hd_testkit::Scratch;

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
        Target::new(program, vec![tests, Vec::new()])
    }

    fn role(scope: usize, lints: bool) -> Role {
        Role {
            scope,
            docs: Vec::new(),
            roots: None,
            tests: scope == 1,
            lints,
            texts: lints,
            links: false,
        }
    }

    /// Scheduling leaves the same cache entries and results, at every number of
    /// jobs.
    #[test]
    fn workspace_checks_give_the_same_results_and_cache_bytes() {
        let dir = scratch("check-workspace-order");
        let members = ["seed", "zebra", "apple", "middle", "last"];
        let files = ["src/f0/mod.hd".to_owned(), "src/lib.hd".to_owned()];
        for name in members {
            let root = dir.join(name);
            write(&root, "src/lib.hd", "pub fn answer() -> i32: +42\n");
            write(&root, "src/f0/mod.hd", "pub fn zero() -> i32: 0\n");
        }
        let load = |name: &str| {
            let mut program = disk::test_package(&dir.join(name), name, &files).expect("package");
            if name == "last" {
                program.requires.push(("apple".to_owned(), 1));
                program.deps.push(disk::test_dep(
                    &dir.join("apple"),
                    "apple",
                    "../apple",
                    &files,
                ));
                program.host_packages.push(hd_driver::HostPackage {
                    package: 1,
                    identity: "../apple".to_owned(),
                    versioned_source: None,
                    declarations: None,
                    manifest: "../apple/hd.toml".to_owned(),
                });
            }
            program
        };
        let check = |names: &[&str], store: &hd_cache::MemoryStore, threads| {
            let targets: Vec<Target> = (names.iter()).map(|name| target(load(name))).collect();
            let works = |lints| {
                let work = |target| {
                    let mut tests = role(1, lints);
                    let doc = "use pkg.f0.{nothing}\n".to_owned();
                    tests.docs.push(("tests/$doc0.hd".to_owned(), doc));
                    Work {
                        target,
                        // `last` waits for the library of `apple`.
                        after: Vec::from_iter((target == 4).then_some(After::Ready(1))),
                        roles: vec![role(0, lints), tests],
                    }
                };
                (0..targets.len()).map(work).collect::<Vec<_>>()
            };
            let mut found = ran(&targets, &works(false), threads, store);
            found.extend(ran(&targets, &works(true), threads, store));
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
}
