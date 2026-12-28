//! The release profile (`cli.profile.release`, `types.arith.release`):
//! `+`, `-`, `*`, `**` and unary `-` wrap at every integer width, and a
//! shift count is masked to the width (`types.arith.shift-count.release`).
//! Division, remainder and `from_i64` behave as in a checked build
//! (`types.arith.always`, `trait.num.from-i64-checked`). That is the stage
//! cases of `tests/cases/release-profile/` and `tests/cases/all-builds/`, and
//! what debug and release builds share is `shared_cache.hd` of the command's
//! tests. Stays in Rust: no command says which source line each instruction of
//! a program that does not panic is from.

use std::path::Path;
use std::process::Output as Run;

use hd_cache::CacheStore;
use hd_driver::{BuildProfile, Goal, Output, Packages, build_packages};
use hd_project::MemorySources;
use hd_testkit::Scratch;

fn build_in(
    store: &dyn CacheStore,
    src: &MemorySources,
    goal: &Goal,
    profile: BuildProfile,
) -> Output {
    let host = hd_testkit::serial_host(src, store);
    let packages = Packages {
        build_profile: profile,
        ..Packages::default()
    };
    let out = build_packages(&host, "app", &packages, goal);
    assert!(out.diags.is_empty(), "{}", out.render());
    out
}

fn program(store: &dyn CacheStore, src: &MemorySources, profile: BuildProfile) -> Output {
    let goal = Goal::Program {
        entry: "main".into(),
    };
    build_in(store, src, &goal, profile)
}

pub(super) fn run_wasm(name: &str, wasm: &[u8]) -> Run {
    let path = Scratch::unmade(
        env!("CARGO_TARGET_TMPDIR"),
        &format!("release-profile-{name}.wasm"),
    );
    std::fs::write(&path, wasm).expect("write wasm");
    let ran = hd_testkit::node::command()
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
        .arg(&path)
        .output()
        .expect("node");
    let _ = std::fs::remove_file(&path);
    ran
}

fn panics(name: &str, ran: &Run, category: &str) {
    let stderr = String::from_utf8_lossy(&ran.stderr);
    assert!(
        !ran.status.success() && stderr.contains(&format!("panic: {category}:")),
        "{name}: expected {category}, got status {:?}, stderr {stderr}",
        ran.status
    );
}

fn one_file(text: &str) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert("main.hd", text);
    src
}

/// #3352: one check entry serves both profiles. The inactive body must not
/// take the active body's path or anchors.
#[test]
fn configured_range_panic_has_the_active_profiles_source_line() {
    let store = hd_testkit::warm_std_store();
    let src = one_file(include_str!("programs/release_profile_run/step.hd"));
    let ops = include_str!("../../../../lib/std/ops.hd");
    let panic_line = ops
        .lines()
        .position(|l| l.contains("unbounded range step exceeds"))
        .unwrap()
        + 1;
    for profile in [
        BuildProfile::Checked,
        BuildProfile::Release,
        BuildProfile::Checked,
    ] {
        let output = program(&store, &src, profile);
        let wasm = output.wasm.as_ref().expect("wasm");
        let ran = run_wasm("configured-step", wasm);
        let asked: Vec<_> = (0..64)
            .map(|inst| ("std/ops/range_step_forward", inst))
            .collect();
        let lines = hd_testkit::stages::spans::lines(&output, &asked);
        let lines: Vec<_> = lines.into_iter().flatten().collect();
        if profile == BuildProfile::Checked {
            panics("configured-step", &ran, "integer-overflow");
            assert!(
                lines
                    .iter()
                    .any(|(file, line)| file.ends_with("ops.hd") && *line as usize == panic_line),
                "{lines:?}"
            );
        } else {
            assert!(ran.status.success());
            assert!(!lines.is_empty());
            assert!(
                lines.iter().all(|(_, line)| *line as usize > panic_line),
                "{lines:?}"
            );
        }
    }
}
