//! The compiler's stages in a Node process, as an `hd` without `native` runs
//! them (`hd_stages::node`). The other tests here run the machine code of the
//! same modules, on every system.

use std::process::Command;

use hd_driver::selfhost::{Ported, install};
use hd_driver::{BuildProfile, Goal, OptLevel, Packages};

/// Set in the process whose stages run on Node: the file it writes.
const ON_NODE: &str = "HD_TEST_STAGES_ON_NODE";

/// The modules of one program, unoptimized and optimized.
fn modules() -> Vec<u8> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", include_str!("../../../../examples/contracts.hd"));
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let module = |level| {
        let packages = Packages {
            level,
            build_profile: BuildProfile::Checked,
            ..Packages::default()
        };
        let entry = "main".into();
        let built = hd_driver::build_packages(&host, "app", &packages, &Goal::Program { entry });
        assert!(built.diags.is_empty(), "{}", built.render());
        built.wasm.expect("a module")
    };
    [module(OptLevel::Dev), module(OptLevel::Optimized)].concat()
}

/// cost: one more process of this binary, one of Node and four builds of a
/// small program.
#[test]
fn stages_on_node_make_the_modules_that_their_machine_code_makes() {
    if let Some(file) = std::env::var_os(ON_NODE) {
        let on_node = hd_stages::testing::embedded();
        let stages = [(Ported::Opt, on_node.opt), (Ported::Code, on_node.code)];
        install(on_node.runner.clone(), on_node.front, &stages).expect("the first stages");
        std::fs::write(file, modules()).expect("the modules");
        return;
    }
    // First, since this also leaves std's entries for the other process.
    let here = modules();
    let scratch = crate::support::scratch();
    let file = scratch.join("modules");
    let test = "node_stages::stages_on_node_make_the_modules_that_their_machine_code_makes";
    let ran = Command::new(std::env::current_exe().expect("this binary"))
        .args(["--exact", test, "--nocapture"])
        .env(ON_NODE, &file)
        .output()
        .expect("this binary starts");
    assert!(ran.status.success(), "{ran:?}");
    let on_node = std::fs::read(&file).expect("the modules made on Node");
    assert!(on_node == here, "the stages' results depend on the engine");
}
