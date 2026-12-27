//! `hd test` tunes what it builds for the engine that runs it
//! (`docs/compiler/optimizer.md` (optimization pipelines) §5): `--engine NAME`,
//! else `HD_ENGINE`, else Node, at the level `--release` selects. The test
//! runs the jobs of the command and reads the pipeline that the driver reports
//! for each build. (`selfhost/src/command` chooses the engine, and how the
//! programs that a test starts are built.)

use hd_driver::{EngineTarget, OptLevel};
use hd_testkit::Scratch;

use crate::engine::EngineKind;
use crate::{Pipeline, take_built};

const SCRATCH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp");

fn pipeline(target: EngineTarget, level: OptLevel) -> Pipeline {
    Pipeline {
        target,
        level,
        features: None,
    }
}

/// A package `shop` with `files`, below the scratch directory `name`.
fn package(name: &str, files: &[(&str, &str)]) -> Scratch {
    let dir = Scratch::new(SCRATCH, name);
    let mut all = vec![("hd.toml", "[package]\nname = \"shop\"\n")];
    all.extend_from_slice(files);
    for (path, text) in all {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, text).expect("file");
    }
    dir
}

/// The engines a test names, each with the target of its builds: Node,
/// and wasmtime in a build with the feature.
fn engines() -> Vec<(EngineKind, EngineTarget)> {
    let mut engines = vec![(EngineKind::Node, EngineTarget::V8)];
    if cfg!(feature = "wasmtime") {
        engines.push((EngineKind::Wasmtime, EngineTarget::Wasmtime));
    }
    engines
}

/// `hd test` builds its test programs for the engine that runs them.
#[test]
fn a_test_run_builds_for_its_engine() {
    let dir = package(
        "pipeline-test",
        &[(
            "tests/seed.hd",
            include_str!("tests/programs/pipeline_tests/a_test_run_builds_for_its_engine.hd"),
        )],
    );
    for (engine, target) in engines() {
        for (release, level) in [(false, OptLevel::Dev), (true, OptLevel::Optimized)] {
            take_built();
            crate::test_cmd::build_tests(&dir, "tests/seed.hd", engine, release);
            assert_eq!(
                take_built(),
                [pipeline(target, level)],
                "{engine:?} {level:?}"
            );
        }
    }
}
