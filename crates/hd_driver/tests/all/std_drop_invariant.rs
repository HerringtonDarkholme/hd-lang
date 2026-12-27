//! The rule that std's `Drop` hooks keep (`module.rt.drop.caller-read`),
//! whose writes `selfhost/tests/std_drop.hd` screens, where a checked build
//! sees it broken.

// Global writes alone cannot reveal a caller's live references syntactically.
// Existing std test hooks legitimately write globals outside such a borrow.
#[test]
fn deliberately_broken_drop_reference_invariant_has_a_checked_boundary_fixture() {
    let source = include_str!("std_drop_reference_boundary.hd");
    let run = run_checked_boundary("drop-reference-boundary", source);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.status.success()
            && stderr.contains("violated Drop live-reference invariant: observed 1"),
        "{stderr}"
    );
    // The ordinary explicit write remains dynamically checked. This control
    // prevents confusing the deliberately invalid hook with accepted semantics.
    let direct = source.replace("    destroy(Token {})", "    counter += 1");
    let run = run_checked_boundary("drop-reference-direct-write", &direct);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.status.success() && stderr.contains("borrow-conflict"),
        "{stderr}"
    );
}

fn run_checked_boundary(label: &str, source: &str) -> std::process::Output {
    use hd_driver::{BuildProfile, Goal, OptLevel, Packages, build_packages};

    let mut sources = hd_testkit::std_sources();
    sources.insert("main.hd", source);
    let store = super::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = build_packages(
        &host,
        "std",
        &Packages {
            build_profile: BuildProfile::Release,
            level: OptLevel::Optimized,
            checked: true,
            verify_own: true,
            std_leaf: Some("main.hd"),
            ..Packages::default()
        },
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    // ruled out: successful Program compilation emits its Wasm program.
    let wasm = out.wasm.expect("boundary program emitted");
    // Cost: one fixed checked std program, one Node process via the existing runner.
    super::release_profile_run::run_wasm(label, &wasm)
}
