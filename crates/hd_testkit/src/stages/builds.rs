//! The builds that the views read, each made once in a case.

use std::cell::RefCell;
use std::rc::Rc;

use hd_driver::{Host, Output, Packages, build_packages};
use serde::Deserialize;

use super::{Build, Program};

/// Where a `std` build puts the case: a std module of its own unit, which
/// may use the runtime modules and the root std modules alike.
pub(super) const STD_CASE: &str = "rt_tests/stage_case.hd";

/// The module path of [`STD_CASE`], the entry of a `std` build's program.
const STD_CASE_MODULE: &str = "rt_tests.stage_case";

/// The store every view of a test run shares, so that std is prepared once per
/// build setting instead of once per view.
fn shared_store() -> &'static hd_cache::MemoryStore {
    static STORE: std::sync::OnceLock<hd_cache::MemoryStore> = std::sync::OnceLock::new();
    STORE.get_or_init(hd_cache::MemoryStore::default)
}

/// What a program is built for (`Goal` of `selfhost/src/cases/build.hd`).
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
pub(super) enum Goal {
    /// With instruction origins and the text of the case's own bodies, which
    /// add output and leave the module unchanged.
    Emit,
    /// The checked bodies.
    Bodies,
    /// The diagnostics, with `Build::tests` of the `tests:` blocks too.
    Check,
    /// The program of `main`.
    Program,
    /// [`Program`](Goal::Program) with instruction origins, which name the
    /// functions of a release build too.
    Functions,
    /// The program of the `tests:` blocks.
    Tests,
}

/// What tells the builds of one case apart: the `fixed` view edits its files.
type Key = (Goal, Build, String, Vec<(String, String)>);

thread_local! {
    /// The builds of the case that this thread runs. Each view asks for all of
    /// them in turn, so one kept build would be made again for every view.
    static KEPT: RefCell<Vec<(Key, Rc<Output>)>> = const { RefCell::new(Vec::new()) };
}

/// The build of `p` as `at` for `goal`.
///
/// cost: one build for each program, goal and [`Build`] of a case, however
/// many views read it, and a look at each kept one, of which a case has a few.
pub(super) fn build(goal: Goal, p: &Program, at: Build) -> Rc<Output> {
    let kept = KEPT.with_borrow(|kept| {
        kept.iter()
            .find(|((g, a, text, files), _)| {
                *g == goal && *a == at && *text == p.text && *files == p.files
            })
            .map(|(_, built)| Rc::clone(built))
    });
    if let Some(built) = kept {
        return built;
    }
    let built = Rc::new(make(goal, p, at));
    let key = (goal, at, p.text.clone(), p.files.clone());
    KEPT.with_borrow_mut(|kept| kept.push((key, Rc::clone(&built))));
    built
}

/// The build of `p` as `at` for `goal`, made now.
pub(super) fn make(goal: Goal, p: &Program, at: Build) -> Output {
    let program = hd_driver::Goal::Program { entry: entry(at) };
    match goal {
        Goal::Emit => emit(p, at),
        Goal::Bodies => checked(p),
        Goal::Check if at.tests => packaged(p, at, false, &hd_driver::Goal::CheckTests),
        Goal::Check => packaged(p, at, false, &hd_driver::Goal::Analyze),
        Goal::Program => packaged(p, at, false, &program),
        Goal::Functions => packaged(p, at, true, &program),
        Goal::Tests => packaged(p, at, false, &tests(p.filter.clone())),
    }
}

/// The build that `hd` would make of `p`. A `std` build is of the case as a
/// module of std ([`STD_CASE`]).
fn packaged(p: &Program, at: Build, origins: bool, goal: &hd_driver::Goal) -> Output {
    let (sources, package) = if at.std {
        (std_with_case(p), "std")
    } else {
        (p.sources(), &p.package[..])
    };
    let mut packages = packages(p, at);
    packages.instruction_origins = origins;
    if at.std {
        packages.std_leaf = Some(p.std_module.as_deref().unwrap_or(STD_CASE));
    }
    let host = crate::serial_host(&sources, shared_store());
    build_packages(&host, package, &packages, goal)
}

/// Drops the kept builds. Each case's views are done with them by the next case.
pub(super) fn forget() {
    KEPT.take();
}

/// The session through input `n` is built as one run, as a host rebuilds a
/// session (`Packages::inputs_from`).
fn checked(p: &Program) -> Output {
    let src = p.sources();
    let host = Host {
        render_tir: &["app/*"],
        ..crate::serial_host(&src, shared_store())
    };
    let session = p.repl.map(|_| hd_driver::Session::linked());
    let packages = Packages {
        session: session.as_ref(),
        inputs_from: p.repl.map(|_| 1),
        body_fuel: p.fuel,
        ..Packages::default()
    };
    let goal = p.repl.map_or(hd_driver::Goal::Analyze, |input| {
        hd_driver::Goal::ReplInput { input }
    });
    build_packages(&host, "app", &packages, &goal)
}

/// The module that holds the `main` of a case built as `at`.
fn entry(at: Build) -> String {
    if at.std { STD_CASE_MODULE } else { "main" }.to_owned()
}

/// Every test case whose name has the case's `@filter`, as `hd test --filter`
/// selects (`cli.test.filter`).
fn tests(filter: Option<String>) -> hd_driver::Goal {
    hd_driver::Goal::Tests {
        module: None,
        filter,
    }
}

fn emit(p: &Program, at: Build) -> Output {
    let mut sources = p.sources();
    if at.std {
        sources = crate::std_sources();
        sources.insert(STD_CASE, &p.text);
    }
    let (package, render_tir): (_, &[&str]) = if at.std {
        ("std", &["std/rt_tests.stage_case/*"])
    } else {
        ("app", &["app/*"])
    };
    let host = Host {
        render_tir,
        ..crate::serial_host(&sources, shared_store())
    };
    let host_packages = host_packages(p, package);
    let run = |session: Option<&hd_driver::Session>, goal: &hd_driver::Goal| {
        build_packages(
            &host,
            package,
            &Packages {
                host_packages: host_packages.clone(),
                session,
                inputs_from: p.repl.map(|_| 1),
                instruction_origins: true,
                target: at.target,
                wasm_target: p.wasm_target,
                level: if at.release {
                    hd_driver::OptLevel::Optimized
                } else {
                    hd_driver::OptLevel::Dev
                },
                build_profile: if at.release {
                    hd_driver::BuildProfile::Release
                } else {
                    hd_driver::BuildProfile::Checked
                },
                checked: at.checked,
                std_leaf: at.std.then_some(STD_CASE),
                profile: p.profile.clone(),
                ..Packages::default()
            },
            goal,
        )
    };
    let Some(last) = p.repl else {
        let goal = if at.tests {
            tests(None)
        } else if at.program {
            hd_driver::Goal::Program { entry: entry(at) }
        } else {
            hd_driver::Goal::Fixture {
                modules: vec![entry(at)],
            }
        };
        return run(None, &goal);
    };
    let mut session = hd_driver::Session::linked();
    let mut input = 1;
    loop {
        let mut built = run(Some(&session), &hd_driver::Goal::ReplInput { input });
        if input == last || built.wasm.is_none() {
            return built;
        }
        if let Some(added) = built.session_added.take() {
            session.add(added);
        }
        input += 1;
    }
}

/// What the manifest of `p`, whose root package is `package`, says of the
/// host.
fn host_packages(p: &Program, package: &str) -> Vec<hd_driver::HostPackage> {
    let declaring = |host: &hd_project::HostDeclarations| hd_driver::HostPackage {
        package: 0,
        identity: package.to_owned(),
        versioned_source: None,
        declarations: Some(host.clone()),
        manifest: "hd.toml".to_owned(),
    };
    p.host.iter().map(declaring).collect()
}

/// The packages of a build as `hd` would make it: the case's own, its
/// dependencies, and what its header and `at` say.
///
/// Every build verifies the ownership passes' output
/// (`Packages::verify_own`), as a debug-built compiler always does, so a
/// test run of a release-built harness (CI's) checks the same. It costs
/// only the case package's whole-result reuse, which a case never repeats.
fn packages(p: &Program, at: Build) -> Packages<'_> {
    let mut packages = Packages {
        host_packages: host_packages(p, if at.std { "std" } else { &p.package }),
        requires: (p.deps.iter().zip(1..))
            .map(|(d, index)| (d.key.clone(), index))
            .collect(),
        deps: p
            .deps
            .iter()
            .map(|d| hd_driver::Dependency {
                name: d.name.clone(),
                identity: format!("stage-case/{}", d.key),
                sources: &d.sources,
                requires: Vec::new(),
                fetched: d.fetched,
            })
            .collect(),
        body_fuel: p.fuel,
        profile: p.profile.clone(),
        entries: p.entries.clone(),
        checked: at.checked,
        single_file: p.single_file,
        wasm_target: p.wasm_target,
        verify_own: true,
        target: at.target,
        ..Packages::default()
    };
    if at.release {
        packages.level = hd_driver::OptLevel::Optimized;
        packages.build_profile = hd_driver::BuildProfile::Release;
    }
    packages
}

/// The supplied std's sources with the case of `p` added as the std module
/// [`STD_CASE`]: what a `std` build compiles, so the case may use the
/// runtime modules (`module.rt.std-only`).
fn std_with_case(p: &Program) -> hd_project::MemorySources {
    let mut std = crate::std_sources();
    if let Some(path) = &p.std_module {
        // Cost: one copy of each selected module, only for this fixture.
        // Keeping the case first preserves its diagnostic source offsets.
        for (path, added) in std::iter::once((path.as_str(), p.text.as_str())).chain(
            p.files
                .iter()
                .map(|(path, text)| (path.as_str(), text.as_str())),
        ) {
            let original = hd_project::SourceSet::read(&std, path)
                .unwrap_or_else(|| panic!("no std module `{path}`"));
            let mut text = String::with_capacity(added.len() + 1 + original.len());
            text.push_str(added);
            text.push('\n');
            text.push_str(&crate::jobs::demote_module_doc(&String::from_utf8_lossy(
                &original,
            )));
            std.insert(path, &text);
        }
    } else {
        std.insert(STD_CASE, &p.text);
    }
    std
}
