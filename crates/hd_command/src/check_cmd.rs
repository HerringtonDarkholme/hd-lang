//! Checks for `hd check`, `hd lint`, and `hd doc --std` (`selfhost/src/command/check_jobs.hd`).

use std::sync::Mutex;

use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_driver::diagnostics::Diag;
use hd_driver::sched::pool::{After, Jobs};
use hd_driver::{Goal, Output, Packages};
use hd_project::SourceSet as _;

use crate::{asked, disk, executor, with_host};

struct Target {
    program: disk::Program,
    scopes: Vec<disk::DiskSources>,
}

struct Role {
    scope: usize,
    docs: Vec<(String, String)>,
    roots: Option<Vec<String>>,
    tests: bool,
    lints: bool,
    texts: bool,
    links: bool,
}

struct Work {
    target: usize,
    after: Vec<After>,
    roles: Vec<Role>,
}

fn scope(program: &disk::Program, without: Vec<String>) -> disk::DiskSources {
    let without: hd_base::HashSet<String> = without.into_iter().collect();
    let mut sources = program.sources.clone();
    sources.retain(|path| !without.contains(path));
    sources
}

fn written<'a>(r: &mut Reader<'a>) -> Vec<(&'a str, &'a str)> {
    (0..r.count()).map(|_| (r.str(), r.str())).collect()
}

fn program_with(r: &mut Reader<'_>, written: &[(&str, &str)]) -> Result<disk::Program, String> {
    let mut program = asked::loaded(asked::number(r))?;
    for (listed, text) in written {
        program.sources.set_text(listed, text);
    }
    Ok(program)
}

fn place(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// `flags`: source skim flags for each requested program scope.
pub(crate) fn flags(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let written = written(r);
    let store = crate::last_store();
    let mut out = Writer::default();
    let programs = r.count();
    out.u32(place(programs));
    for _ in 0..programs {
        let program = program_with(r, &written)?;
        let sources = scope(&program, asked::strings(r));
        let flags = hd_driver::source_flags(&program.package, &sources, &store);
        out.len_of(&flags);
        for f in &flags {
            out.str(&f.path);
            out.u8(u8::from(f.tests_block)
                | (u8::from(f.fences) << 1)
                | (u8::from(f.doc_includes) << 2));
        }
    }
    asked::whole(r)?;
    crate::publish_last(store);
    Ok(out.bytes)
}

/// `doc`: checks `std` with `doc_scopes: true`, returning reports and exported doc data.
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
    crate::publish_last(store);
    Ok(out.bytes)
}

/// `check`: runs scheduled workspace/package check roles and returns per-role results.
pub(crate) fn check(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let written = written(&mut r);
    let targets = (0..r.count())
        .map(|_| {
            let program = program_with(&mut r, &written)?;
            let scopes = (0..r.count())
                .map(|_| scope(&program, asked::strings(&mut r)))
                .collect();
            Ok(Target { program, scopes })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let width = r.u32() as usize;
    let works: Vec<Work> = (0..r.count())
        .map(|_| {
            let target = r.u32() as usize;
            let after = (0..r.count())
                .map(|_| {
                    let at = (r.u32() as usize).saturating_sub(1);
                    if asked::flag(&mut r) {
                        After::Done(at)
                    } else {
                        After::Ready(at)
                    }
                })
                .collect();
            let roles = (0..r.count())
                .map(|_| Role {
                    scope: r.u32() as usize,
                    docs: (0..r.count())
                        .map(|_| (r.str().to_owned(), r.str().to_owned()))
                        .collect(),
                    roots: asked::flag(&mut r).then(|| asked::strings(&mut r)),
                    tests: asked::flag(&mut r),
                    lints: asked::flag(&mut r),
                    texts: asked::flag(&mut r),
                    links: asked::flag(&mut r),
                })
                .collect();
            Work {
                target,
                after,
                roles,
            }
        })
        .collect();
    asked::whole(&r)?;
    if !works.iter().all(|w| {
        targets
            .get(w.target)
            .is_some_and(|t| w.roles.iter().all(|role| role.scope < t.scopes.len()))
    }) {
        return Err("internal: no such check".to_owned());
    }
    let store = crate::last_store();
    let threads = if width > 1 {
        width.min(crate::default_jobs())
    } else {
        1
    };
    let found = ran(&targets, &works, threads, &store);
    crate::publish_last(store);
    let mut out = Writer::default();
    out.len_of(&found);
    for bytes in found {
        out.bytes.extend(bytes);
    }
    Ok(out.bytes)
}

fn run_role(target: &Target, role: &Role, store: &dyn CacheStore) -> Vec<u8> {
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
    let mut out = with_host(program.std, sources, store, executor(), |host| {
        hd_driver::build_packages(host, &program.package, &packages, &goal)
    });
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
        for &file in used {
            w.u32(place(file));
        }
    }
    out.show_findings();
    let rows: Vec<_> = out.diags.rows().collect();
    w.len_of(&rows);
    for row in &rows {
        let s = row.primary;
        w.u32(s.file.raw());
        w.u32(s.lo);
        w.u32(s.hi);
    }
    w.bytes.extend(hd_driver::diagnostics::encode(&out.reports));
    let own: hd_base::HashSet<String> = if role.texts {
        sources.list().into_iter().map(|e| e.path).collect()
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
        exported(&out, &mut w);
    }
    w.bytes
}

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

/// Runs the first work alone to warm shared entries (e.g. cold std), then runs
/// remaining works in parallel via `run_pool` respecting inter-package edges.
fn ran(targets: &[Target], works: &[Work], threads: usize, store: &dyn CacheStore) -> Vec<Vec<u8>> {
    if works.is_empty() {
        return Vec::new();
    }
    let results: Vec<Mutex<Vec<Vec<u8>>>> = works.iter().map(|_| Mutex::default()).collect();
    let run = |at: usize, ready: &dyn Fn()| {
        let work = &works[at];
        let target = &targets[work.target];
        let found = work
            .roles
            .iter()
            .map(|role| {
                if role.tests {
                    ready();
                }
                run_role(target, role, store)
            })
            .collect();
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
    results
        .into_iter()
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

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    fn target(program: disk::Program) -> Target {
        let tests: Vec<_> = program
            .sources
            .list()
            .into_iter()
            .map(|e| e.path)
            .filter(|p| p.starts_with("tests/"))
            .collect();
        let scopes = vec![scope(&program, tests), scope(&program, Vec::new())];
        Target { program, scopes }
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

    #[test]
    fn workspace_checks_give_the_same_results_and_cache_bytes() {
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
            write(&root, "src/f0/mod.hd", "pub fn zero() -> i32: 0\n");
        }
        let check = |names: &[&str], store: &hd_cache::MemoryStore, threads| {
            let targets: Vec<Target> = names
                .iter()
                .map(|name| target(disk::load_package(&dir.join(name)).expect("package")))
                .collect();
            let works = |lints| {
                (0..targets.len())
                    .map(|target| {
                        let mut tests = role(1, lints);
                        tests.docs.push((
                            "tests/$doc0.hd".to_owned(),
                            "use pkg.f0.{nothing}\n".to_owned(),
                        ));
                        Work {
                            target,
                            after: Vec::from_iter((target == 4).then_some(After::Ready(1))),
                            roles: vec![role(0, lints), tests],
                        }
                    })
                    .collect::<Vec<_>>()
            };
            let mut found = ran(&targets, &works(false), threads, store);
            found.extend(ran(&targets, &works(true), threads, store));
            found
        };
        check(&["seed"], &hd_cache::MemoryStore::default(), 1);
        let run = |jobs| {
            let store = hd_cache::MemoryStore::default();
            let found = check(&members, &store, jobs);
            let entries: hd_base::HashMap<_, _> = store
                .drain_new()
                .into_iter()
                .map(|(k, key)| ((k, key), store.get(k, &key).expect("payload")))
                .collect();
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
