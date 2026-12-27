use std::cell::RefCell;
use std::rc::Rc;

use hd_driver::{Host, Output, Packages, build_packages};

/// What names a build: the program's sources and its [`super::Build`].
type Key = (
    super::Build,
    String,
    Vec<(String, String)>,
    Option<Vec<String>>,
    Vec<String>,
    Option<u32>,
);

thread_local! {
    /// The builds of the case that this thread runs. Each view asks for all of
    /// them in turn, so one kept build would be made again for every view.
    static KEPT: RefCell<Vec<(Key, Rc<Output>)>> = const { RefCell::new(Vec::new()) };
}

/// The build the compiled views read: with instruction origins and the text
/// of the case's own bodies, which add output and leave the module unchanged.
///
/// cost: one build for each program and [`super::Build`] of a case, however
/// many views read it, and a look at each kept one, of which a case has a few.
pub(super) fn build(p: &super::Program, at: super::Build) -> Rc<Output> {
    let key = (
        at,
        p.text.clone(),
        p.files.clone(),
        p.profile.clone(),
        p.hosts.clone(),
        p.repl,
    );
    if let Some(built) = KEPT.with_borrow(|kept| {
        kept.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, built)| Rc::clone(built))
    }) {
        return built;
    }
    let built = Rc::new(fresh(p, at));
    KEPT.with_borrow_mut(|kept| kept.push((key, Rc::clone(&built))));
    built
}

/// Drops the kept builds. Each case's views are done with them by the next case.
pub(super) fn forget() {
    KEPT.take();
}

fn fresh(p: &super::Program, at: super::Build) -> Output {
    let mut sources = p.sources();
    if at.std {
        sources = crate::std_sources();
        sources.insert(super::own::STD_CASE, &p.text);
    }
    let (package, render_tir): (_, &[&str]) = if at.std {
        ("std", &["std/rt_tests.stage_case/*"])
    } else {
        ("app", &["app/*"])
    };
    let host = Host {
        render_tir,
        ..crate::serial_host(&sources, super::shared_store())
    };
    let host_packages = super::host_packages(p, package);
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
                std_leaf: at.std.then_some(super::own::STD_CASE),
                profile: p.profile.clone(),
                ..Packages::default()
            },
            goal,
        )
    };
    let Some(last) = p.repl else {
        return run(None, &at.goal());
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
