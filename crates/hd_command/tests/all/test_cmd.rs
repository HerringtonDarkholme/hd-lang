//! `hd test` on `tests/cases/samples/testing` (M4c): exact output and exit
//! status of passing, failing, panicking and ignored cases, a body whose
//! `?` returns an error (`module.testing.err-runner-source-report`),
//! `--filter`, a warm second run, and the same output on one thread and
//! on several (`cli.jobs.result`).

use std::path::{Path, PathBuf};
use std::process::Output;

use hd_testkit::Scratch;

fn package() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases/samples/testing")
}

fn cache(name: &str) -> Scratch {
    Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), name)
}

fn hd_test(cache_dir: &Path, args: &[&str]) -> Output {
    hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"))
        .env("HD_CACHE", crate::shared_objects(cache_dir))
        .env_remove("HD_JOBS")
        .current_dir(package())
        .arg("test")
        .args(args)
        .output()
        .expect("run hd test")
}

fn text(b: &[u8]) -> String {
    crate::normalize_std_lines(&String::from_utf8_lossy(b))
}

/// Every case of the package, in content order: `cart` before `money`,
/// then registration order. Passes are quiet.
const ALL: &str = "\
PANIC cart.hd:50: sums a discount wrong
    panic: assertion-failed: ten less two: actual 8, expected 7
    <std>/testing.hd:LINE std.testing.check_equal
    cart.hd:51 test \"sums a discount wrong\"
    repro: hd test cart.hd --filter \"sums a discount wrong\"
PANIC cart.hd:53: finds the cheapest of none
    panic: index-out-of-bounds: list index out of bounds
    <std>/collections/list.hd:LINE std.collections.list.List.index
    cart.hd:18 checkout.cart.cheapest
    cart.hd:54 test \"finds the cheapest of none\"
    repro: hd test cart.hd --filter \"finds the cheapest of none\"
FAIL cart.hd:59: expects a panic that never comes
    the case completed, but it expects the panic `assertion-failed`
    repro: hd test cart.hd --filter \"expects a panic that never comes\"
IGNORED cart.hd:62: waits for a slow price service (needs the price service)
PANIC cart.hd:65: adds two and two
    panic: assertion-failed: two and two make five
    <std>/testing.hd:LINE std.testing.assert
    cart.hd:66 test \"adds two and two\"
    repro: hd test cart.hd --filter \"adds two and two\"
FAIL cart.hd:68: parses quantities
    not a quantity: lots
    repro: hd test cart.hd --filter \"parses quantities\"
test result: FAILED. 6 passed; 5 failed; 1 ignored
";

#[test]
fn reports_each_outcome_cold_then_warm() {
    let dir = cache("hd-cache-test-all");
    let _ = std::fs::remove_dir_all(&dir);
    for round in ["cold", "warm"] {
        let out = hd_test(&dir, &[]);
        assert_eq!(text(&out.stdout), ALL, "{round}: {}", text(&out.stderr));
        assert_eq!(out.status.code(), Some(1), "{round}");
    }
}

#[test]
fn the_output_is_the_same_on_one_thread_and_on_several() {
    let dir = cache("hd-cache-test-jobs");
    let _ = std::fs::remove_dir_all(&dir);
    for jobs in ["1", "4"] {
        let out = hd_test(&dir, &["--jobs", jobs]);
        assert_eq!(text(&out.stdout), ALL, "--jobs {jobs}");
        assert_eq!(out.status.code(), Some(1));
    }
}

#[test]
fn filter_selects_cases() {
    let dir = cache("hd-cache-test-filter");
    let out = hd_test(&dir, &["--filter", "fresh start"]);
    assert_eq!(
        text(&out.stdout),
        "test result: ok. 2 passed; 0 failed; 0 ignored\n"
    );
    assert_eq!(out.status.code(), Some(0));
    let out = hd_test(&dir, &["cart.hd", "--filter", "cheapest"]);
    assert_eq!(
        text(&out.stdout),
        "PANIC cart.hd:53: finds the cheapest of none\n    \
         panic: index-out-of-bounds: list index out of bounds\n    \
         <std>/collections/list.hd:LINE std.collections.list.List.index\n    \
         cart.hd:18 checkout.cart.cheapest\n    \
         cart.hd:54 test \"finds the cheapest of none\"\n    \
         repro: hd test cart.hd --filter \"finds the cheapest of none\"\n\
         test result: FAILED. 0 passed; 1 failed; 0 ignored\n"
    );
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn a_file_runs_its_module_and_a_missed_filter_is_an_error() {
    let dir = cache("hd-cache-test-file");
    let out = hd_test(&dir, &["money.hd"]);
    assert_eq!(
        text(&out.stdout),
        "test result: ok. 2 passed; 0 failed; 0 ignored\n"
    );
    assert_eq!(out.status.code(), Some(0));
    // cli.test.filter.none
    let out = hd_test(&dir, &["money.hd", "--filter", "euro"]);
    assert_eq!(out.status.code(), Some(101));
    assert_eq!(
        text(&out.stderr),
        "error: no test case of `money.hd` has a name that contains `euro`\n"
    );
    // cli.command.positional.package-directory
    let out = hd_test(&dir, &["."]);
    assert_eq!(out.status.code(), Some(101));
}

/// `cli.json.test.result`, `cli.json.test.order`: one test object per case
/// in content order, then the summary with the counts and status 1 when a
/// case failed. A body that returns an `.Err` fails with the error's
/// report as its message, on standard output (`module.testing.err-runner-source-report`).
#[test]
fn json_lists_test_objects_then_the_summary() {
    let out = hd_test(&cache("hd-cache-test-json"), &["--format", "json"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert_eq!(text(&out.stderr), "");
    let stdout = text(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 13, "{stdout}");
    assert!(
        lines[..12]
            .iter()
            .all(|l| l.starts_with("{\"kind\":\"test\",\"name\":"))
    );
    assert!(
        stdout.contains("{\"kind\":\"test\",\"name\":\"sums a discount wrong\",\"outcome\":\"failed\",\"message\":\"panic: assertion-failed: ten less two: actual 8, expected 7\"}"),
        "{stdout}"
    );
    assert!(
        stdout.contains("\"name\":\"waits for a slow price service\",\"outcome\":\"ignored\",\"message\":\"needs the price service\"}"),
        "{stdout}"
    );
    assert!(
        stdout.contains("{\"kind\":\"test\",\"name\":\"parses quantities\",\"outcome\":\"failed\",\"message\":\"not a quantity: lots\"}"),
        "{stdout}"
    );
    assert_eq!(
        lines[12],
        "{\"kind\":\"summary\",\"errors\":0,\"warnings\":0,\"passed\":6,\"failed\":5,\"ignored\":1,\"status\":1}"
    );
}

/// `cli.exit.hd-failure`: a report that cannot reach standard output
/// fails `hd test` with an error on standard error, in text and JSON
/// alike. Status 1 with nothing on standard error would name no failing
/// case and no reason (#3269).
#[test]
fn a_report_standard_output_refuses_fails_with_its_reason() {
    let dir = cache("hd-cache-test-unwritten");
    for format in ["text", "json"] {
        // A pipe with no reader: every write to it fails.
        let (reader, stdout) = std::io::pipe().expect("pipe");
        drop(reader);
        let out = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"))
            .env("HD_CACHE", crate::shared_objects(&dir))
            .env_remove("HD_JOBS")
            .current_dir(package())
            .args(["test", "--format", format])
            .stdout(stdout)
            .output()
            .expect("run hd test");
        let stderr = text(&out.stderr);
        assert_eq!(out.status.code(), Some(101), "{format}: {stderr}");
        assert!(
            stderr.starts_with("error: `hd test` could not write its report to standard output: "),
            "{format}: {stderr}"
        );
    }
}

/// A package of 5,000 cases, 20 in each of 250 modules that each have five
/// functions of their own, with a failing case in the first module and in
/// the last (#2035's generator).
fn split_suite() -> Vec<(String, String)> {
    use std::fmt::Write as _;
    (0..250)
        .map(|m| {
            let mut text = String::from("use std.testing.assert_equal\n\n");
            for f in 0..5 {
                writeln!(text, "fn f{f}(x: i32) -> i32: x * {} + {m}", f + 2).unwrap();
            }
            text.push_str("\ntests:\n");
            for c in 0..20 {
                let (f, want) = (c % 5, if c == 7 && m % 249 == 0 { 0 } else { c });
                writeln!(
                    text,
                    "    it(\"m{m} case {c}\"):\n        assert_equal(f{f}(+{c}), +{want} * {} + {m})",
                    f + 2
                )
                .unwrap();
            }
            (format!("m{m}/m.hd"), text)
        })
        .collect()
}

/// A suite large enough to split into chunks at the measured price
/// (`docs/compiler/engines-and-test-runner.md` §19.1) reports as one
/// program does: its cases in content order, each failure with its frames
/// and `repro:` line, the same on each engine. Only Node, whose instances
/// cost work per defined function, runs the chunks: wasmtime links and
/// compiles one program.
#[test]
fn a_suite_split_into_chunks_reports_as_one_program() {
    let files = split_suite();
    let mut sources = hd_project::MemorySources::default();
    for (path, text) in &files {
        sources.insert(path, text);
    }
    let packages = hd_driver::Packages {
        test_chunks: Some(hd_driver::ChunkPrice::MEASURED),
        ..hd_driver::Packages::default()
    };
    let goal = hd_driver::Goal::Tests {
        module: None,
        filter: None,
    };
    let store = hd_cache::MemoryStore::default();
    let built = hd_driver::build_packages(
        &hd_testkit::serial_host(&sources, &store),
        "split",
        &packages,
        &goal,
    );
    assert!(built.chunks.len() > 1, "{}", built.render());
    let root = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-test-split");
    std::fs::write(root.join("hd.toml"), "[package]\nname = \"split\"\n").expect("manifest");
    for (path, text) in &files {
        std::fs::create_dir_all(root.join(path).parent().expect("module dir")).expect("dir");
        std::fs::write(root.join(path), text).expect("module");
    }
    let failure = |m: u32| {
        format!(
            "PANIC m{m}/m.hd:{line}: m{m} case 7\n    \
             panic: assertion-failed: actual {actual}, expected {m}\n    \
             <std>/testing.hd:LINE std.testing.check_equal\n    \
             m{m}/m.hd:{body} test \"m{m} case 7\"\n    \
             repro: hd test m{m}/m.hd --filter \"m{m} case 7\"\n",
            line = 24,
            body = 25,
            actual = 7 * 4 + m,
        )
    };
    let want = format!(
        "{}{}test result: FAILED. 4998 passed; 2 failed; 0 ignored\n",
        failure(0),
        failure(249)
    );
    let cache = cache("hd-cache-test-split");
    let engines: &[&str] = if cfg!(feature = "wasmtime") {
        &["node", "wasmtime"]
    } else {
        &["node"]
    };
    for engine in engines {
        let trace = root.join(format!("{engine}.trace.json"));
        let out = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"))
            .env("HD_CACHE", crate::shared_objects(&cache))
            .env("HD_TRACE", &trace)
            .env_remove("HD_JOBS")
            .current_dir(&root)
            .args(["test", "--engine", engine])
            .output()
            .expect("run hd test");
        assert_eq!(text(&out.stdout), want, "{engine}: {}", text(&out.stderr));
        assert_eq!(out.status.code(), Some(1), "{engine}");
        let trace = std::fs::read_to_string(&trace).expect("trace");
        let linked = trace.matches("\"link: program\"").count();
        let want = if *engine == "node" {
            built.chunks.len()
        } else {
            1
        };
        assert_eq!(linked, want, "{engine}: programs linked");
    }
}
