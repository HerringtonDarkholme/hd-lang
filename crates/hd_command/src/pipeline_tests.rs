//! `hd test` tunes what it builds for the engine that runs it
//! (`crates/hd_opt/DESIGN.md` (optimization pipelines) §5): `--engine NAME`,
//! else `HD_ENGINE`, else Node, at the level `--release` selects. The test
//! runs the command itself and reads the pipeline that the driver reports for
//! each build. A program with a type error stops the command after its build,
//! before anything runs. The engine is always named, so `HD_ENGINE` in the
//! test environment changes nothing. (`hd run` and `hd build` choose theirs in
//! `selfhost/src/command`.)

use std::ffi::OsString;

use hd_driver::{EngineTarget, OptLevel};
use hd_testkit::Scratch;

use crate::{Pipeline, take_built};

const SCRATCH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp");

/// A program that builds to a type error.
const BROKEN: &str = include_str!("tests/programs/pipeline_tests/broken.hd");

fn args(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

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
fn engines() -> Vec<(&'static str, EngineTarget)> {
    let mut engines = vec![("node", EngineTarget::V8)];
    if cfg!(feature = "wasmtime") {
        engines.push(("wasmtime", EngineTarget::Wasmtime));
    }
    engines
}

/// `hd test`: its test programs, and the executables and tasks an
/// integration test starts (`cli.test.builds-executables`), which run on
/// the same engine. The task does not build, which ends the command.
#[test]
fn a_test_run_and_its_executables_build_for_its_engine() {
    let dir = package(
        "pipeline-test",
        &[
            // Let the integration program reach the deliberately broken task.
            (
                "hd.toml",
                "[package]\nname = \"shop\"\n[dev-capabilities]\nProcess = true\n",
            ),
            ("tasks/seed.hd", BROKEN),
            (
                "tests/seed.hd",
                include_str!(
                    "tests/programs/pipeline_tests/a_test_run_and_its_executables_build_for_its_engine.hd"
                ),
            ),
        ],
    );
    let file = dir.join("tests/seed.hd");
    for (engine, target) in engines() {
        for (release, level) in [(false, OptLevel::Dev), (true, OptLevel::Optimized)] {
            let mut words = args(&["--engine", engine]);
            words.extend(release.then(|| "--release".into()));
            words.push(file.clone().into_os_string());
            take_built();
            let _ = crate::test_cmd::command(&words);
            // A child's host providers are resolved apart from the engine.
            let child = Pipeline {
                features: Some(hd_driver::HostTargets {
                    default: hd_driver::WasmFeatures::for_target(target),
                    native: hd_driver::WasmFeatures {
                        wide_arithmetic: cfg!(feature = "wasmtime"),
                    },
                    external: hd_driver::WasmFeatures::default(),
                }),
                ..pipeline(target, level)
            };
            assert_eq!(
                take_built(),
                [pipeline(target, level), child],
                "{engine} {level:?}"
            );
        }
    }
}
