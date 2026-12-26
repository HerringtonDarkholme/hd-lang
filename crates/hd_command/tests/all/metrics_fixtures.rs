//! The goal-metrics fixtures (`bench/metrics/fixtures/`) check clean with
//! this `hd`, and each mistake program reports its expected code, so a
//! language change that breaks one fails here rather than in the next
//! daily metrics run (`check-metrics-fixtures` hd task, #831).
use std::path::Path;
use std::process::Command;

use hd_testkit::Scratch;

#[test]
fn metrics_fixtures_check_with_this_hd() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Of the tool and of the checks it makes, which share what the other tests
    // compiled.
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "metrics-cache");
    crate::shared_objects(&cache);
    let output = Command::new("bash")
        .arg(repo.join("scripts/hd-tools.sh"))
        .arg("check-metrics-fixtures")
        .arg("--hd")
        .arg(format!("\"{}\"", env!("CARGO_BIN_EXE_hd")))
        .arg("--cache")
        .arg(cache.path())
        .env("HD", env!("CARGO_BIN_EXE_hd"))
        .env("HD_CACHE", cache.path())
        .current_dir(&repo)
        .env_remove("HD_ENGINE")
        .env_remove("HD_STD")
        .output()
        .expect("released hd runs the check-metrics-fixtures task");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "metrics fixtures fail with this hd; update bench/metrics/fixtures/:\n{report}"
    );
}
