//! The builds that the views read, each made once in a case.

use std::cell::RefCell;
use std::rc::Rc;

use hd_driver::{
    CacheVerification, EngineTarget, Host, HostTargets, Output, Packages, WasmFeatures,
    build_packages,
};
use hd_project::{Overlay, SourceSet};
use serde::Deserialize;

use super::{Build, Program};

/// Where a `std` build puts the case: a std module of its own unit, which
/// may use the runtime modules and the root std modules alike.
pub(super) const STD_CASE: &str = "rt_tests/stage_case.hd";

/// The module path of [`STD_CASE`], the entry of a `std` build's program.
const STD_CASE_MODULE: &str = "rt_tests.stage_case";

/// The store every view of a test run shares, so that std is prepared once per
/// build setting instead of once per view. Each build has a
/// [run](crate::SingleFlight::run) of it.
pub(super) fn shared_store() -> &'static crate::SuiteStore {
    static STORE: std::sync::OnceLock<crate::SuiteStore> = std::sync::OnceLock::new();
    STORE.get_or_init(crate::suite_store)
}

/// What a program is built for (`Goal` of `selfhost/src/cases/build.hd`).
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
pub(super) enum Goal {
    /// With instruction origins and the text of the case's own bodies, which
    /// add output and leave the module unchanged.
    Emit,
    /// [`Emit`](Goal::Emit) with every function in Wasm, as `--format wasm` asks.
    Wasm,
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
    // Only the native engine takes functions that are not in Wasm.
    let goal = match goal {
        Goal::Wasm if at.target != EngineTarget::Native => Goal::Emit,
        _ => goal,
    };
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
        Goal::Emit => emit(p, at, None),
        Goal::Wasm => emit(p, at, Some(HostTargets::fixed(WasmFeatures::default()))),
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
    let (sources, package): (Box<dyn SourceSet>, _) = if at.std {
        (Box::new(std_with_case(p)), "std")
    } else {
        (Box::new(p.sources()), &p.package[..])
    };
    let mut packages = packages(p, at);
    packages.instruction_origins = origins;
    if at.std {
        packages.std_leaf = Some(p.std_module.as_deref().unwrap_or(STD_CASE));
    }
    let store = shared_store().run();
    let host = crate::serial_host(&*sources, &store);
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
    let store = shared_store().run();
    let host = Host {
        render_tir: &["app/*"],
        ..crate::serial_host(&src, &store)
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
        modules: None,
        filter,
        link: true,
    }
}

fn emit(p: &Program, at: Build, features: Option<HostTargets<WasmFeatures>>) -> Output {
    let sources: Box<dyn SourceSet> = if at.std {
        Box::new(crate::std_with([(STD_CASE, &p.text[..])]))
    } else {
        Box::new(p.sources())
    };
    let (package, render_tir): (_, &[&str]) = if at.std {
        ("std", &["std/rt_tests.stage_case/*"])
    } else {
        ("app", &["app/*"])
    };
    let store = shared_store().run();
    let host = Host {
        render_tir,
        ..crate::serial_host(&*sources, &store)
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
                features,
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
                cache_verification: cache_verification(p),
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

/// Whether the builds of `p` make again what they take from the shared store,
/// to compare it: a quarter of the cases do, by the hash of their text, and the
/// others trust a hit whose key and dependencies hold, as conformance does
/// outside its determinism quarter (#3130). A case verifies what it makes
/// itself either way.
///
/// cost: a case that compares makes each std body and unit of its program
/// again, which is most of its build.
fn cache_verification(p: &Program) -> CacheVerification {
    if hd_base::hash128(p.text.as_bytes()).0.is_multiple_of(4) {
        CacheVerification::Always
    } else {
        CacheVerification::TrustValidated
    }
}

/// The packages of a build as `hd` would make it: the case's own, its
/// dependencies, and what its header and `at` say.
///
/// Every build verifies the ownership passes' output
/// (`Packages::verify_own`), as a debug-built compiler always does, so a
/// test run of a release-built harness (CI's) checks the same.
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
        cache_verification: cache_verification(p),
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
fn std_with_case(p: &Program) -> Overlay<'static> {
    let Some(path) = &p.std_module else {
        return crate::std_with([(STD_CASE, &p.text[..])]);
    };
    let std = crate::std_library();
    // Cost: one copy of each selected module, only for this fixture.
    // Keeping the case first preserves its diagnostic source offsets.
    let edited: Vec<(&str, String)> = std::iter::once((path, &p.text))
        .chain(p.files.iter().map(|(path, text)| (path, text)))
        .map(|(path, added)| {
            let original = (std.text(path)).unwrap_or_else(|| panic!("no std module `{path}`"));
            let original = crate::jobs::demote_module_doc(&original);
            (&path[..], format!("{added}\n{original}"))
        })
        .collect();
    crate::std_with(edited.iter().map(|(path, text)| (*path, &text[..])))
}

#[cfg(test)]
mod tests {
    use super::{Build, CacheVerification, Goal, Program, cache_verification, make};

    /// The cases that compare and those that do not both verify what they
    /// make, and take std's bodies and units from the store.
    #[test]
    fn a_quarter_of_the_cases_compares_what_the_store_gives() {
        let program = |n: usize| {
            let text = include_str!("programs/stored_std.hd").replace("42", &n.to_string());
            Program::new(&text).expect("a case")
        };
        let compares = |n: &usize| cache_verification(&program(*n)) == CacheVerification::Always;
        let share = (0..400).filter(compares).count();
        assert!((60..140).contains(&share), "{share} of 400 cases compare");

        let audited = (0..400).find(compares).expect("one compares");
        let trusted = (0..400).find(|n| !compares(n)).expect("one trusts");
        for at in [false, true].map(|checked| Build {
            checked,
            ..Build::default()
        }) {
            // The store is warm after a case that is neither of the two.
            make(Goal::Program, &program(400), at);
            for n in [audited, trusted] {
                let counted = make(Goal::Program, &program(n), at).counters;
                let taken = counted.hit("owned");
                assert!(taken > 0 && counted.units_reused > 0, "case {n}");
                let again = if n == audited { taken } else { 0 };
                assert_eq!(counted.stored_verified, again, "case {n}");
                assert_eq!(
                    counted.elaborated_verified,
                    counted.miss("owned") + counted.uncached_owned,
                    "case {n}"
                );
            }
        }
    }

    /// A stage case's build takes std's units from the store and emits only
    /// its own, and prepares only its own bodies for the `own` view.
    #[test]
    fn a_case_emits_only_its_own_units() {
        let program = |n: usize| {
            let text = include_str!("programs/stored_std.hd").replace("42", &n.to_string());
            Program::new(&text).expect("a case")
        };
        for at in [false, true].map(|release| Build {
            release,
            ..Build::default()
        }) {
            make(Goal::Emit, &program(500), at);
            let built = make(Goal::Emit, &program(501), at);
            let counted = &built.counters;
            assert!(counted.units_reused > 0);
            let emitted = &counted.units_emitted;
            assert!(
                emitted.iter().all(|unit| unit.contains("app")),
                "{emitted:?}"
            );
            let shown = &built.own_text;
            assert!(
                shown.keys().all(|name| name.starts_with("app/")),
                "{shown:?}"
            );
        }
    }

    /// The `own` view of a body is the same whether the build made the body or
    /// took it from the store: here a generic local function, which is shown
    /// apart from its item.
    #[test]
    fn a_stored_body_is_shown_as_a_made_one() {
        let program = Program::new(include_str!("programs/generic_local.hd")).expect("a case");
        let shown = |built: &hd_driver::Output| format!("{:?}", built.own_text);
        for at in [false, true].map(|release| Build {
            release,
            ..Build::default()
        }) {
            let made = make(Goal::Emit, &program, at);
            let stored = make(Goal::Emit, &program, at);
            assert!(stored.counters.hit("owned") > made.counters.hit("owned"));
            assert!(made.own_text.keys().any(|name| name.contains('#')));
            assert_eq!(shown(&made), shown(&stored));
        }
    }
}
