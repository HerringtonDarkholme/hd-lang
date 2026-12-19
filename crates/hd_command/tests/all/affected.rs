//! `hd test --affected` (spec/cli/command-line.md, "Affected Tests"): a
//! full pass records each test program's fingerprint
//! (`cli.test.affected.record`), and `--affected` then runs only the
//! programs whose fingerprint changed (`cli.test.affected`,
//! `cli.test.fingerprint`). A failing case removes its program's record
//! (`cli.test.affected.failed`), a filtered run records nothing, and
//! `hd clean` removes the records (`cli.test.affected.where`).
//!
//! The package has five test programs (`cli.test.program`): the unit tests
//! of `src/billing.hd`, of `src/invoice.hd`, which uses billing, and of
//! `src/stock.hd`, and the integration test files `tests/bill.hd`, which
//! uses billing, and `tests/count.hd`, which uses stock.

use hd_base::SliceSort as _;
use std::path::Path;

use crate::hd;
use hd_testkit::Scratch;

const BILLING: &str = include_str!("programs/affected/billing.hd");

const STOCK: &str = include_str!("programs/affected/stock.hd");

/// A fresh package with the five test programs.
fn package(name: &str) -> Scratch {
    let root = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), name);
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::create_dir_all(root.join("tests")).expect("tests");
    std::fs::write(root.join("hd.toml"), "[package]\nname = \"shop\"\n").expect("hd.toml");
    std::fs::write(root.join("src/billing.hd"), BILLING).expect("billing");
    std::fs::write(root.join("src/stock.hd"), STOCK).expect("stock");
    std::fs::write(
        root.join("src/invoice.hd"),
        include_str!("programs/affected/package.hd"),
    )
    .expect("invoice");
    std::fs::write(
        root.join("tests/bill.hd"),
        include_str!("programs/affected/package_2.hd"),
    )
    .expect("bill");
    std::fs::write(
        root.join("tests/count.hd"),
        include_str!("programs/affected/package_3.hd"),
    )
    .expect("count");
    root
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Runs `hd test ARGS` and returns its summary line, after checking that
/// it passed.
fn summary(root: &Path, args: &[&str]) -> String {
    let out = hd(root, &[&["test"], args].concat());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{args:?}: {}",
        text(&out.stderr)
    );
    text(&out.stdout)
}

/// The names of the cases `hd test --format json ARGS` ran, sorted.
fn ran(root: &Path, args: &[&str]) -> Vec<String> {
    let out = hd(root, &[&["test", "--format", "json"], args].concat());
    let mut names: Vec<String> = text(&out.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix("{\"kind\":\"test\",\"name\":\""))
        .filter_map(|l| l.split_once('"').map(|(n, _)| n.to_owned()))
        .collect();
    names.sort_stable();
    names
}

const ALL_PASS: &str = "test result: ok. 5 passed; 0 failed; 0 ignored\n";
const ALL_SKIPPED: &str = "test result: ok. 0 passed; 0 failed; 0 ignored; 5 programs skipped\n";

/// `cli.test.affected.record`, `cli.test.affected`: after a full pass,
/// `--affected` runs nothing and says how many programs it skipped.
#[test]
fn a_full_pass_records_and_affected_then_runs_nothing() {
    let root = package("hd-affected-pass");
    assert_eq!(summary(&root, &[]), ALL_PASS);
    assert_eq!(summary(&root, &["--affected"]), ALL_SKIPPED);
    assert_eq!(summary(&root, &["--affected"]), ALL_SKIPPED);
    // Without `--affected`, every program runs.
    assert_eq!(summary(&root, &[]), ALL_PASS);
}

/// A full run still executes every test, but publishes only changed
/// fingerprints. Use a fixed old time so this works on coarse clocks.
#[test]
fn full_runs_rewrite_only_changed_records() -> std::io::Result<()> {
    let root = package("hd-affected-rewrite");
    assert_eq!(summary(&root, &[]), ALL_PASS);
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let mut records = Vec::new();
    for entry in std::fs::read_dir(root.join("build/test-records"))? {
        let entry = entry?;
        if entry.file_name() != "stamps" {
            let path = entry.path();
            std::fs::File::options()
                .write(true)
                .open(&path)?
                .set_modified(old)?;
            let modified = path.metadata()?.modified()?;
            records.push((path, modified));
        }
    }
    assert_eq!(records.len(), 5);
    assert_eq!(summary(&root, &[]), ALL_PASS);
    for (path, time) in &records {
        assert_eq!(path.metadata()?.modified()?, *time);
    }
    std::fs::write(
        root.join("src/billing.hd"),
        BILLING.replace("    3\n", "    1 + 2\n"),
    )?;
    assert_eq!(summary(&root, &[]), ALL_PASS);
    let mut changed = 0;
    for (path, time) in records {
        changed += usize::from(path.metadata()?.modified()? != time);
    }
    assert_eq!(changed, 3);
    assert_eq!(summary(&root, &["--affected"]), ALL_SKIPPED);
    Ok(())
}

/// `cli.test.fingerprint`: an edit of `src/billing.hd` reruns its unit
/// tests and those of `src/invoice.hd` and `tests/bill.hd`, which reach
/// it, and skips `src/stock.hd` and `tests/count.hd`, which do not.
#[test]
fn an_edit_reruns_only_the_programs_that_reach_it() {
    let root = package("hd-affected-edit");
    assert_eq!(summary(&root, &[]), ALL_PASS);
    std::fs::write(
        root.join("src/billing.hd"),
        BILLING.replace("    3\n", "    1 + 2\n"),
    )
    .expect("edit");
    assert_eq!(ran(&root, &["--affected"]), ["bills", "invoices", "prices"]);
    // That run passed in full, so it recorded the new fingerprints.
    assert_eq!(summary(&root, &["--affected"]), ALL_SKIPPED);
    // An integration test file's edit reruns that file alone.
    let count = root.join("tests/count.hd");
    let edited = std::fs::read_to_string(&count).expect("count") + "\n# edited\n";
    std::fs::write(&count, edited).expect("edit count");
    assert_eq!(ran(&root, &["--affected"]), ["counts"]);
    // A data file of the package reaches the integration tests alone,
    // which may read it.
    std::fs::write(root.join("orders.csv"), "1,2\n").expect("data");
    assert_eq!(ran(&root, &["--affected"]), ["bills", "counts"]);
}

/// `cli.test.affected.failed`: a failing case removes its program's
/// record, so after the fix is undone `--affected` still runs it.
#[test]
fn a_failing_case_removes_the_record() {
    let root = package("hd-affected-fail");
    assert_eq!(summary(&root, &[]), ALL_PASS);
    let stock = root.join("src/stock.hd");
    std::fs::write(&stock, STOCK.replace("    5\n", "    6\n")).expect("break");
    let out = hd(&root, &["test"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).ends_with("test result: FAILED. 3 passed; 2 failed; 0 ignored\n"),
        "{}",
        text(&out.stdout)
    );
    // Back to the text whose fingerprint was recorded: the failure removed
    // the records, so both programs that reach stock run again.
    std::fs::write(&stock, STOCK).expect("restore");
    assert_eq!(ran(&root, &["--affected"]), ["counts", "stocks"]);
}

/// `cli.test.affected.record`: a filtered run records nothing, also for
/// the programs whose every case it ran.
#[test]
fn a_filtered_run_records_nothing() {
    let root = package("hd-affected-filter");
    let out = summary(&root, &["--filter", "s"]);
    assert_eq!(out, ALL_PASS);
    assert_eq!(summary(&root, &["--affected"]), ALL_PASS);
    assert_eq!(summary(&root, &["--affected"]), ALL_SKIPPED);
    // `--affected` with a filter runs the filtered cases of the changed
    // programs, and records nothing either.
    std::fs::write(
        root.join("src/billing.hd"),
        BILLING.replace("    3\n", "    1 + 2\n"),
    )
    .expect("edit");
    assert_eq!(ran(&root, &["--affected", "--filter", "bill"]), ["bills"]);
    assert_eq!(ran(&root, &["--affected"]), ["bills", "invoices", "prices"]);
}

/// `cli.test.fingerprint`: a test option such as `--seed` or `--release`
/// is part of every fingerprint, so changing it reruns every program.
#[test]
fn seed_and_release_rerun_everything() {
    let root = package("hd-affected-options");
    assert_eq!(summary(&root, &[]), ALL_PASS);
    assert_eq!(summary(&root, &["--affected", "--seed", "7"]), ALL_PASS);
    assert_eq!(summary(&root, &["--affected", "--seed", "7"]), ALL_SKIPPED);
    assert_eq!(summary(&root, &["--affected", "--seed", "8"]), ALL_PASS);
    assert_eq!(summary(&root, &["--affected", "--release"]), ALL_PASS);
    assert_eq!(summary(&root, &["--affected", "--release"]), ALL_SKIPPED);
    assert_eq!(summary(&root, &["--affected"]), ALL_PASS);
    assert_eq!(summary(&root, &["--affected"]), ALL_SKIPPED);
}

/// `cli.test.affected.where`: the records live in the build directory, so
/// after `hd clean`, `--affected` runs every program.
#[test]
fn hd_clean_resets_the_records() {
    let root = package("hd-affected-clean");
    assert_eq!(summary(&root, &[]), ALL_PASS);
    assert!(root.join("build").is_dir());
    let out = hd(&root, &["clean"]);
    assert_eq!(text(&out.stdout), "removed build\n");
    assert_eq!(summary(&root, &["--affected"]), ALL_PASS);
    assert_eq!(summary(&root, &["--affected"]), ALL_SKIPPED);
}

/// `cli.test.affected` with a FILE: `hd test FILE` records the programs
/// of FILE's module, which a whole-package `--affected` then skips.
#[test]
fn a_file_run_records_its_programs() {
    let root = package("hd-affected-file");
    assert_eq!(
        summary(&root, &["src/billing.hd"]),
        "test result: ok. 1 passed; 0 failed; 0 ignored\n"
    );
    assert_eq!(
        ran(&root, &["--affected"]),
        ["bills", "counts", "invoices", "stocks"]
    );
    assert_eq!(
        summary(&root, &["src/stock.hd", "--affected"]),
        "test result: ok. 0 passed; 0 failed; 0 ignored; 1 program skipped\n"
    );
}

/// `cli.test.fingerprint`: the engine is part of every fingerprint, and
/// `--affected` works on wasmtime as on Node.
#[cfg(feature = "wasmtime")]
#[test]
fn affected_works_on_wasmtime_and_the_engine_reruns() {
    let root = package("hd-affected-wasmtime");
    let wasmtime = ["--engine", "wasmtime"];
    assert_eq!(summary(&root, &wasmtime), ALL_PASS);
    assert_eq!(
        summary(&root, &["--engine", "wasmtime", "--affected"]),
        ALL_SKIPPED
    );
    std::fs::write(
        root.join("src/billing.hd"),
        BILLING.replace("    3\n", "    1 + 2\n"),
    )
    .expect("edit");
    assert_eq!(
        ran(&root, &["--engine", "wasmtime", "--affected"]),
        ["bills", "invoices", "prices"]
    );
    // Name the other engine: the shipped default is now Wasmtime too.
    assert_eq!(
        summary(&root, &["--engine", "node", "--affected"]),
        ALL_PASS
    );
    assert_eq!(
        summary(&root, &["--engine", "node", "--affected"]),
        ALL_SKIPPED
    );
    assert_eq!(
        summary(&root, &["--engine", "wasmtime", "--affected"]),
        ALL_PASS
    );
}

/// `cli.test.fingerprint` for uses only test code makes (#238): a
/// `tests:` block, a test module, an integration test file and a doc test
/// use `money.coins`, which no library code uses, and an integration test
/// file uses a dev dependency. An edit of either reruns the programs
/// that read it.
#[test]
fn an_edit_reruns_the_programs_whose_test_code_reaches_it() {
    let world = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-affected-test-only");
    let root = world.join("shop");
    let files: [(&str, &str); 10] = [
        (
            "shop/hd.toml",
            "[package]\nname = \"shop\"\n\n[dev-dependencies]\nfixtures = { path = \"../fixtures\" }\n",
        ),
        (
            "shop/src/money/coins.hd",
            include_str!(
                "programs/affected/an_edit_reruns_the_programs_whose_test_code_reaches_it.hd"
            ),
        ),
        // A folder's modules are private to it (`module.vis.parent`).
        (
            "shop/src/money/mod.hd",
            include_str!("programs/facades/money_coins.hd"),
        ),
        ("shop/src/stock.hd", STOCK),
        (
            "shop/src/ledger.hd",
            include_str!(
                "programs/affected/an_edit_reruns_the_programs_whose_test_code_reaches_it_2.hd"
            ),
        ),
        (
            "shop/src/ledger_test.hd",
            include_str!(
                "programs/affected/an_edit_reruns_the_programs_whose_test_code_reaches_it_3.hd"
            ),
        ),
        (
            "shop/tests/bill.hd",
            include_str!(
                "programs/affected/an_edit_reruns_the_programs_whose_test_code_reaches_it_4.hd"
            ),
        ),
        (
            "shop/tests/sample.hd",
            include_str!(
                "programs/affected/an_edit_reruns_the_programs_whose_test_code_reaches_it_5.hd"
            ),
        ),
        ("fixtures/hd.toml", "[package]\nname = \"fixtures\"\n"),
        (
            "fixtures/src/lib.hd",
            include_str!(
                "programs/affected/an_edit_reruns_the_programs_whose_test_code_reaches_it_6.hd"
            ),
        ),
    ];
    for (path, text) in files {
        let path = world.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }
    assert_eq!(
        summary(&root, &[]),
        "test result: ok. 6 passed; 0 failed; 0 ignored\n"
    );
    std::fs::write(
        root.join("src/money/coins.hd"),
        include_str!(
            "programs/affected/an_edit_reruns_the_programs_whose_test_code_reaches_it_7.hd"
        ),
    )
    .expect("edit");
    assert_eq!(
        ran(&root, &["--affected"]),
        ["adds cents", "bills", "checks cents", "doc ledger.total[0]"]
    );
    std::fs::write(
        world.join("fixtures/src/lib.hd"),
        include_str!(
            "programs/affected/an_edit_reruns_the_programs_whose_test_code_reaches_it_8.hd"
        ),
    )
    .expect("edit");
    assert!(ran(&root, &["--affected"]).contains(&"samples".to_owned()));
}
