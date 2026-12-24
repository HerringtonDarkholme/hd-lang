//! `HD_SELFHOST` (#3389): `hd` runs a ported stage, built from its package
//! by this `hd`'s Rust stages and kept in the cache, in place of the Rust
//! stage. The stub syntax stage gives the Rust stage's columns for an
//! empty file and declines every other file, through the compiler's
//! native provider of its `@host` trait.
use std::path::{Path, PathBuf};

use hd_testkit::Scratch;

/// Stub `name` of the `selfhost` package, as `HD_SELFHOST_PATH` names it.
fn stubs(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hd_driver/tests/programs")
        .join(name)
}

/// An empty package in a fresh directory, with its own cache.
fn empty_package(name: &str) -> Scratch {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), &format!("selfhost-{name}"));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("hd.toml"), "[package]\nname = \"empty\"\n").unwrap();
    std::fs::write(dir.join("src/main.hd"), "").unwrap();
    dir
}

fn check(dir: &Path, work: &Path) -> std::process::Output {
    check_with(dir, work, "selfhost_stub")
}

fn check_with(dir: &Path, work: &Path, stub: &str) -> std::process::Output {
    check_through(dir, work, Some(&stubs(stub)))
}

/// `hd check` in `dir`, with `HD_SELFHOST=syntax` from the `selfhost`
/// package at `package` when one is named, else on the Rust stages.
fn check_through(dir: &Path, work: &Path, package: Option<&Path>) -> std::process::Output {
    // Its own object store: the toolchain key differs anyway, and the work
    // report counts this run's calls, serially (`hd_base::work::uncounted`
    // is process-wide).
    // The Rust run keeps its own, so it reads nothing the ported run wrote.
    let cache = dir.join(package.map_or("cache-rust", |_| "cache"));
    crate::own_objects(&cache);
    let mut command = crate::hd_cmd(dir, &cache);
    if let Some(package) = package {
        command
            .env("HD_SELFHOST", "syntax")
            .env("HD_SELFHOST_PATH", package);
    }
    command
        .env("HD_WORK", work)
        .env("HD_JOBS", "1")
        .arg("check")
        .output()
        .unwrap()
}

fn counter(report: &str, name: &str) -> u64 {
    let at = report.find(&format!("\"{name}\":")).unwrap() + name.len() + 3;
    report[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn an_empty_program_checks_through_the_stub_syntax_stage() {
    let dir = empty_package("empty");
    let work = dir.join("work.json");
    let out = check(&dir, &work);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("check result: ok."),
        "{out:?}"
    );
    let report = std::fs::read_to_string(&work).unwrap();
    let (calls, declined) = (
        counter(&report, "stage_calls"),
        counter(&report, "stage_declined"),
    );
    // `src/main.hd` took the stub's columns; std's files went to it and
    // were declined to the Rust stage.
    assert_eq!(calls - declined, 1, "{report}");
    assert!(declined > 0, "{report}");
    // One copy of each file's source into the stage, and one of each of
    // the 20 columns it gave for the empty file.
    assert_eq!(counter(&report, "stage_copies"), calls + 20, "{report}");
    // The image was built once, under its key, and a second run maps it.
    let images: Vec<_> = std::fs::read_dir(dir.join("cache/selfhost"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(images.len(), 1, "{images:?}");
    let built = std::fs::metadata(&images[0]).unwrap().modified().unwrap();
    let out = check(&dir, &work);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        std::fs::metadata(&images[0]).unwrap().modified().unwrap(),
        built
    );
}

/// A ported stage whose columns make no syntax is a compiler bug:
/// the run stops with stage Parse's internal error, naming the stage and
/// the file, and status 101, as any stage's bug does. No Rust stage
/// stands in for it, and nothing panics.
#[test]
fn malformed_columns_stop_the_run_with_an_internal_error() {
    let dir = empty_package("malformed");
    let work = dir.join("work.json");
    let out = check_with(&dir, &work, "selfhost_malformed");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert!(
        stderr.contains(
            "the compiler hit a bug in stage Parse (the ported `syntax` stage failed on src/main.hd: the stage gave no TokStart column"
        ),
        "{out:?}"
    );
    assert!(stderr.contains("please report it"), "{out:?}");
    assert!(!stderr.contains("panicked"), "{out:?}");
    let report = std::fs::read_to_string(&work).unwrap();
    assert_eq!(counter(&report, "stage_calls"), 0, "{report}");
}

/// The real syntax stage, the checkout's `selfhost` package: every file,
/// std's included, is lexed and parsed by the port, through lent lists
/// with one copy per column, and the check reports what it reports on the
/// Rust stages, a lexer error included.
#[test]
fn a_program_checks_through_the_ported_syntax_as_through_the_rust_one() {
    let dir = empty_package("syntax");
    std::fs::write(
        dir.join("src/main.hd"),
        include_str!("programs/selfhost/lexer_errors.hd"),
    )
    .unwrap();
    let work = dir.join("work.json");
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    let ported = check_through(&dir, &work, Some(&package));
    let report = std::fs::read_to_string(&work).unwrap();
    let rust = check_through(&dir, &dir.join("rust.json"), None);
    // An error `hd` reports exits 101 (cli.exit.hd-failure).
    assert_eq!(ported.status.code(), Some(101), "{ported:?}");
    assert!(
        String::from_utf8_lossy(&ported.stderr).contains("unterminated-string"),
        "{ported:?}"
    );
    assert_eq!(ported.status.code(), rust.status.code());
    assert_eq!(
        String::from_utf8_lossy(&ported.stderr),
        String::from_utf8_lossy(&rust.stderr)
    );
    assert_eq!(ported.stdout, rust.stdout);
    let calls = counter(&report, "stage_calls");
    assert!(calls > 1, "{report}");
    assert_eq!(counter(&report, "stage_declined"), 0, "{report}");
    // The source in, and the 13 token and 7 tree columns out, for each file.
    assert_eq!(counter(&report, "stage_copies"), calls * 21, "{report}");
}

/// The real emit stage: the linker takes the units the port emits, makes
/// the ones it refuses with the Rust emitter, and the program runs as it
/// does on the Rust stages, in a dev and a release build.
#[test]
fn a_program_runs_on_the_units_the_ported_emitter_makes() {
    let dir = empty_package("emit");
    std::fs::write(
        dir.join("src/main.hd"),
        include_str!("programs/selfhost/ported_units.hd"),
    )
    .unwrap();
    std::fs::write(
        dir.join("hd.toml"),
        "[package]\nname = \"units\"\n\n[capabilities]\nConsole = true\n",
    )
    .unwrap();
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    for profile in [&["run"][..], &["run", "--release"][..]] {
        let work = dir.join("work.json");
        let cache = dir.join("cache");
        crate::own_objects(&cache);
        let ported = crate::hd_cmd(&dir, &cache)
            .env("HD_SELFHOST", "emit")
            .env("HD_SELFHOST_PATH", &package)
            .env("HD_WORK", &work)
            .env("HD_JOBS", "1")
            .args(profile)
            .output()
            .unwrap();
        assert!(ported.status.success(), "{ported:?}");
        assert_eq!(String::from_utf8_lossy(&ported.stdout), "216 14 -3 17\n");
        let report = std::fs::read_to_string(&work).unwrap();
        // One call for the whole link: its request in, its answer out.
        assert_eq!(counter(&report, "stage_calls"), 1, "{report}");
        assert_eq!(counter(&report, "stage_copies"), 2, "{report}");
        assert!(counter(&report, "stage_units") > 0, "{report}");
    }
}

/// A rebuild asks the ported emitter for the units an edit reaches, not
/// for the program's: the store keeps the ones it made, with what they
/// read. A rebuild with no change makes no stage call, and neither does
/// one that adds a function no unit reaches. Each module is the one a
/// clean build of the same source makes on the Rust stages. This `hd`
/// checks its cache hits, so each reused unit is also the Rust emitter's.
#[test]
fn a_rebuild_asks_the_ported_emitter_for_what_an_edit_reaches() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    let dir = empty_package("rebuild");
    std::fs::write(
        dir.join("hd.toml"),
        "[package]\nname = \"steps\"\n\n[capabilities]\nConsole = true\n",
    )
    .unwrap();
    // `main` calls `note` and six functions that call `util.bump`.
    let steps = 6;
    let main = include_str!("programs/selfhost/rebuild_main.hd");
    let noted = main.replace("x * 7", "x * 9");
    let unused = format!(
        "{noted}\n{}",
        include_str!("programs/selfhost/rebuild_unused.hd")
    );
    let util = include_str!("programs/selfhost/rebuild_util.hd");
    let bumped = util.replace("x + 1", "x + 2");
    let write = |main: &str, util: &str| {
        std::fs::write(dir.join("src/main.hd"), main).unwrap();
        std::fs::write(dir.join("src/util.hd"), util).unwrap();
    };
    let cache = dir.join("cache");
    crate::own_objects(&cache);
    for (output, profile) in [
        ("debug", &["build"][..]),
        ("release", &["build", "--release"][..]),
    ] {
        let mut builds = 0;
        // The module a build makes, and its counters.
        let mut build = |ported: bool| {
            let work = dir.join("work.json");
            let fresh = dir.join(format!("clean-{output}-{builds}"));
            let mut command = if ported {
                crate::hd_cmd(&dir, &cache)
            } else {
                builds += 1;
                crate::own_objects(&fresh);
                crate::hd_cmd(&dir, &fresh)
            };
            if ported {
                command
                    .env("HD_SELFHOST", "emit")
                    .env("HD_SELFHOST_PATH", &package);
            }
            let out = command
                .env("HD_WORK", &work)
                .env("HD_JOBS", "1")
                .args(profile)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let report = std::fs::read_to_string(&work).unwrap();
            let out = dir.join(format!("build/{output}/steps.wasm"));
            (std::fs::read(out).unwrap(), report)
        };
        let asked =
            |report: &str| counter(report, "stage_units") + counter(report, "stage_declined");
        write(main, util);
        let (cold, report) = build(true);
        assert_eq!(counter(&report, "stage_calls"), 1, "{report}");
        assert!(counter(&report, "stage_units") > steps, "{report}");
        // The first ported build also builds the stage, so the clean one
        // counts the program's units.
        let (clean, report) = build(false);
        let all = counter(&report, "units_emitted");
        assert!(cold == clean, "{profile:?}: the first build");

        let (again, report) = build(true);
        assert_eq!(counter(&report, "stage_calls"), 0, "{report}");
        assert!(cold == again, "{profile:?}: the unchanged build");

        // `note` and `main`, which reads it.
        write(&noted, util);
        let (edited, report) = build(true);
        assert_eq!(asked(&report), 2, "{report}");
        assert_eq!(counter(&report, "units_reused"), all - 2, "{report}");
        assert_eq!(
            counter(&report, "stage_units") + counter(&report, "units_emitted"),
            2,
            "{report}"
        );
        assert!(edited == build(false).0, "{profile:?}: the edited build");

        write(&unused, util);
        let (added, report) = build(true);
        assert_eq!(counter(&report, "stage_calls"), 0, "{report}");
        assert!(
            edited == added,
            "{profile:?}: the build with an unused function"
        );

        // `bump` and its callers, each of which read it.
        write(&unused, &bumped);
        let (edited, report) = build(true);
        assert_eq!(asked(&report), steps + 1, "{report}");
        assert_eq!(counter(&report, "units_reused"), all - steps - 1);
        assert!(
            edited == build(false).0,
            "{profile:?}: the build of the edited callee"
        );
    }
}

#[test]
fn an_unknown_stage_name_is_refused() {
    let dir = empty_package("unknown");
    let out = crate::hd_cmd(&dir, &dir.join("cache"))
        .env("HD_SELFHOST", "resolve")
        .arg("check")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "HD_SELFHOST names `resolve`, which is no ported stage; the stages are: syntax, emit"
        ),
        "{out:?}"
    );
}
