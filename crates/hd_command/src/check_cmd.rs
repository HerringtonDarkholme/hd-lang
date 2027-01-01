//! The checks that `hd check`, `hd lint`, and `hd doc --std` ask for: a scope
//! of a package through checking and coherence, with no collection or emission.
//! The program `hd` reads the command line, says what is checked, and makes and
//! prints the report (`selfhost/src/command/check_plan.hd`); `check_jobs.hd`
//! there has what each job holds.
//!
//! Runs directly against `selfhost/src/driver/cmd.hd` (`CMD = 0x63`) via
//! [`hd_driver::run_cmd`] and [`hd_driver::host::run_raw`], keeping OS thread
//! scheduling (`run_pool`) and `DiskSources`/`CacheStore` in Rust while all
//! `FrontDone` decoding, diagnostic settling, and wire formatting run in
//! `driver_stage`.

use std::sync::Mutex;

use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_driver::diagnostics::encode;
use hd_driver::sched::pool::{After, Jobs};
use hd_driver::{CheckOutput, Goal, Host, Packages, WasmTarget};
use hd_project::{SourceEntry, SourceSet};

use crate::{asked, disk, executor, with_host};

/// Sub-opcodes mirrored in `selfhost/src/driver/cmd.hd`.
const CMD_FLAGS: u8 = 0;
const CMD_CHECK_STD: u8 = 1;
const CMD_CHECK_ROLE: u8 = 2;
pub(crate) const CMD_GRANTED: u8 = 3;
pub(crate) const CMD_EXAMPLES: u8 = 4;

/// Role option bitflags mirrored in `selfhost/src/driver/cmd.hd`.
const ROLE_TEXTS: u8 = 1;
const ROLE_LINKS: u8 = 2;
const ROLE_USES: u8 = 4;
const ROLE_LINTS: u8 = 8;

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
/// for a changed file. Runs all programs in one `driver_stage` (`CMD_FLAGS`)
/// invocation with zero Rust marshaling of `SourceFlags`.
pub(crate) fn flags(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let written = written(r);
    let programs: Vec<_> = (0..r.count())
        .map(|_| {
            let p = program(r, &written)?;
            Ok((p.package.clone(), scope(&p, asked::strings(r))))
        })
        .collect::<Result<_, String>>()?;
    asked::whole(r)?;
    if programs.is_empty() {
        return Ok(vec![0; 4]);
    }
    let (store, std) = (crate::last_store(), crate::stdlib::library()?);
    let tc = hd_driver::toolchains_for(WasmTarget::Wasm32, hd_driver::STD_HASH);
    let sets: Vec<&dyn SourceSet> = programs.iter().map(|(_, s)| s as &dyn SourceSet).collect();
    let listed: Vec<Vec<SourceEntry>> = programs.iter().map(|(_, s)| s.list()).collect();
    let mut w = Writer::default();
    w.u8(CMD_FLAGS);
    w.hash(tc.front);
    w.len_of(&programs);
    for ((name, sources), files) in programs.iter().zip(&listed) {
        w.str(name);
        let id = sources.identity();
        w.u8(u8::from(id.is_some()));
        if let Some(id) = id {
            w.hash(id);
        }
        w.u8(u8::from(sources.partial()));
        w.len_of(files);
        for f in files {
            w.str(&f.path);
        }
        for f in files {
            w.hash(f.stamp);
        }
    }
    w.u8(b'c');
    let host = Host::serial(std, &programs[0].1, &store);
    let out = hd_driver::host::run_raw(&host, tc, sets, listed, &[], |_| w.bytes);
    crate::publish_last(store);
    if let Some(diag) = hd_driver::stop_diag(std, &out) {
        return Err(diag.message);
    }
    Ok(out.reply)
}

/// Checks std as `hd check` does: its reports, and if none is an error what the
/// doc pages need (`Exported`). The scope of each module is what links resolve
/// in.
///
/// cost: one check of std in `driver_stage`, with zero Rust `Output` decoding.
pub(crate) fn check_std() -> Result<Vec<u8>, String> {
    let (store, std) = (crate::last_store(), crate::stdlib::library()?);
    let packages = Packages {
        doc_scopes: true,
        check_output: CheckOutput::Diagnostics,
        ..Packages::default()
    };
    let res = with_host(std, std, &store, executor(), |host| {
        hd_driver::run_cmd(host, "std", &packages, &Goal::Analyze, CMD_CHECK_STD, &[])
    });
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4).
    crate::publish_last(store);
    Ok(res.map_or_else(
        |diag| [encode(&[*diag]), vec![0]].concat(),
        |(reply, _)| reply,
    ))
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

/// Runs one role in `driver_stage.hd` (`CMD_CHECK_ROLE`), returning `Ran`
/// wire bytes directly without decoding `FrontDone` in Rust.
fn run(target: &Target, role: &Role, store: &dyn CacheStore) -> Vec<u8> {
    let mut sources = std::borrow::Cow::Borrowed(&target.scopes[role.scope]);
    for (path, text) in &role.docs {
        sources.to_mut().add_synthetic(path, text);
    }
    let sources: &disk::DiskSources = &sources;
    let program = &target.program;
    let mut packages = program.packages();
    packages.check_output = CheckOutput::Diagnostics;
    packages.doc_scopes = role.links;
    packages.check_roots.clone_from(&role.roots);
    let goal = if role.tests {
        Goal::CheckTests
    } else {
        Goal::Analyze
    };
    let role_bits = (u8::from(role.texts) * ROLE_TEXTS)
        | (u8::from(role.links) * ROLE_LINKS)
        | (u8::from(role.roots.is_some()) * ROLE_USES)
        | (u8::from(role.lints) * ROLE_LINTS);
    let res = with_host(program.std, sources, store, executor(), |host| {
        hd_driver::run_cmd(
            host,
            &program.package,
            &packages,
            &goal,
            CMD_CHECK_ROLE,
            &[role_bits],
        )
    });
    res.map_or_else(
        |diag| [vec![0; 4], encode(&[*diag]), vec![0; 21]].concat(),
        |(reply, _)| reply,
    )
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
