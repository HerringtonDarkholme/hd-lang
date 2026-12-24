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
    check_stage(dir, work, "syntax", package)
}

/// [`check_through`] with stage `stage`.
fn check_stage(
    dir: &Path,
    work: &Path,
    stage: &str,
    package: Option<&Path>,
) -> std::process::Output {
    run_stage(dir, work, stage, package, &["check"])
}

/// `hd ARGS` in `dir` with stage `stage` from `package`, if one is named.
fn run_stage(
    dir: &Path,
    work: &Path,
    stage: &str,
    package: Option<&Path>,
    args: &[&str],
) -> std::process::Output {
    // Its own object store: the toolchain key differs anyway, and the work
    // report counts this run's calls, serially (`hd_base::work::uncounted`
    // is process-wide).
    // The Rust run keeps its own, so it reads nothing the ported run wrote.
    let cache = dir.join(package.map_or("cache-rust", |_| "cache"));
    crate::own_objects(&cache);
    let mut command = crate::hd_cmd(dir, &cache);
    if let Some(package) = package {
        command
            .env("HD_SELFHOST", stage)
            .env("HD_SELFHOST_PATH", package);
    }
    command
        .env("HD_WORK", work)
        .env("HD_JOBS", "1")
        .args(args)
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

/// The real resolve stage: hd writes the interface of every unit, std's
/// included, and the Rust checker reads those. The check reports what it
/// reports on the Rust stages, a unit that does not parse included, and a
/// second run reads the stored entries.
#[test]
fn a_program_checks_through_the_interfaces_the_ported_resolver_writes() {
    let dir = empty_package("resolver");
    for (file, text) in [
        (
            "src/main.hd",
            include_str!("programs/selfhost/resolver_main.hd"),
        ),
        ("src/shapes.hd", include_str!("programs/selfhost/shapes.hd")),
        ("src/broken.hd", include_str!("programs/selfhost/broken.hd")),
    ] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let work = dir.join("work.json");
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    let rust = check_stage(&dir, &dir.join("rust.json"), "resolve", None);
    let stderr = String::from_utf8_lossy(&rust.stderr);
    for code in [
        "private-import",
        "unknown-import",
        "unknown-type",
        "syntax-error",
    ] {
        assert!(stderr.contains(code), "{stderr}");
    }
    let mut calls = [0; 2];
    for calls in &mut calls {
        let ported = check_stage(&dir, &work, "resolve", Some(&package));
        assert_eq!(String::from_utf8_lossy(&ported.stderr), stderr);
        assert_eq!(ported.status.code(), rust.status.code());
        assert_eq!(ported.stdout, rust.stdout);
        let report = std::fs::read_to_string(&work).unwrap();
        *calls = counter(&report, "stage_calls");
        assert_eq!(counter(&report, "stage_declined"), 0, "{report}");
    }
    assert!(calls[0] > 10, "{calls:?}");
    assert_eq!(calls[1], 0, "{calls:?}");
}

/// The real check stage: the bodies hd checked are taken in place of the
/// Rust checker's. The program builds to the bytes it builds to without
/// the stage, a module's initialization order sees the calls of a ported
/// body, and a body with an error is the Rust checker's to report.
#[test]
fn a_program_is_checked_and_built_through_the_ported_bodies() {
    let dir = empty_package("checker");
    for (file, text) in [
        (
            "hd.toml",
            "[package]\nname = \"empty\"\n[capabilities]\nConsole = true\n",
        ),
        (
            "src/main.hd",
            include_str!("programs/selfhost/checker_main.hd"),
        ),
        (
            "src/numbers.hd",
            include_str!("programs/selfhost/numbers.hd"),
        ),
    ] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let work = dir.join("work.json");
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    let build = ["build"];
    let mut images = Vec::new();
    for package in [None, Some(package.as_path())] {
        let out = run_stage(&dir, &work, "check", package, &build);
        assert!(out.status.success(), "{out:?}");
        images.push(std::fs::read(built(&dir)).unwrap());
    }
    assert!(images[0] == images[1], "the two builds differ");
    let report = std::fs::read_to_string(&work).unwrap();
    // `gcd`, `doubled` and `power_of_two`, and what std's modules give.
    assert!(counter(&report, "stage_bodies") >= 3, "{report}");

    std::fs::write(
        dir.join("src/early.hd"),
        include_str!("programs/selfhost/early.hd"),
    )
    .unwrap();
    let rust = check_stage(&dir, &dir.join("rust.json"), "check", None);
    let stderr = String::from_utf8_lossy(&rust.stderr);
    for code in ["top-level-read-before-initialization", "type-mismatch"] {
        assert!(stderr.contains(code), "{stderr}");
    }
    let ported = check_stage(&dir, &work, "check", Some(&package));
    assert_eq!(String::from_utf8_lossy(&ported.stderr), stderr);
    assert_eq!(ported.status.code(), rust.status.code());
    let report = std::fs::read_to_string(&work).unwrap();
    // `through`: `limit` reads a binding and `wrong` reports an error.
    assert_eq!(counter(&report, "stage_bodies"), 1, "{report}");
}

/// The one Wasm module `hd build` left in `dir`.
fn built(dir: &Path) -> PathBuf {
    let mut dirs = vec![dir.join("build")];
    while let Some(at) = dirs.pop() {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "wasm") {
                return path;
            }
        }
    }
    panic!("no module under {}", dir.display())
}

#[test]
fn an_unknown_stage_name_is_refused() {
    let dir = empty_package("unknown");
    let out = crate::hd_cmd(&dir, &dir.join("cache"))
        .env("HD_SELFHOST", "link")
        .arg("check")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "HD_SELFHOST names `link`, which is no ported stage; the stages are: syntax, resolve, check"
        ),
        "{out:?}"
    );
}
