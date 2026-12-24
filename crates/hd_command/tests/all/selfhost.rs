//! `HD_SELFHOST` (#3389): `hd` runs a ported stage, built from its package
//! by this `hd`'s Rust stages and kept in the cache, in place of the Rust
//! stage. The stub syntax stage returns the Rust stage's columns for an
//! empty file and declines every other file.
use std::path::{Path, PathBuf};

use hd_testkit::Scratch;

fn stub() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../hd_driver/tests/programs/selfhost_stub")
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
    // Its own object store: the toolchain key differs anyway, and the work
    // report counts this run's calls, serially (`hd_base::work::uncounted`
    // is process-wide).
    let cache = dir.join("cache");
    crate::own_objects(&cache);
    crate::hd_cmd(dir, &cache)
        .env("HD_SELFHOST", "syntax")
        .env("HD_SELFHOST_PATH", stub())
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
            "HD_SELFHOST names `resolve`, which is no ported stage; the stages are: syntax"
        ),
        "{out:?}"
    );
}
