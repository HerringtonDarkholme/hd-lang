//! The syntax stage, which every `hd` holds and runs, and `HD_SELFHOST`
//! (#3389): `hd` runs another ported stage, which it built from its package
//! and keeps in the cache, in place of the Rust one.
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

/// `hd check` in `dir`, with `HD_SELFHOST=STAGE` from the `selfhost` package
/// at `package` when one is named, else with the syntax stage alone, which
/// every `hd` holds.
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
        prime(dir, stage, package);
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

/// Has `hd` build the programs of `stage` from `package`, whose images all
/// these tests share, so the run a test counts asks no stage to build one.
fn prime(dir: &Path, stage: &str, package: &Path) {
    let primer = dir.join("primer");
    std::fs::create_dir_all(primer.join("src")).unwrap();
    std::fs::write(primer.join("hd.toml"), "[package]\nname = \"primer\"\n").unwrap();
    std::fs::write(primer.join("src/main.hd"), "").unwrap();
    // Its result is the test's to judge: a broken stage fails here too. A run
    // that counts its work has stage images of its own.
    crate::hd_cmd(&primer, &dir.join("cache-primer"))
        .env("HD_WORK", primer.join("work.json"))
        .env("HD_SELFHOST", stage)
        .env("HD_SELFHOST_PATH", package)
        .arg("check")
        .output()
        .unwrap();
}

/// How many hd files `dir` holds.
fn hd_files(dir: &Path) -> u64 {
    let entries = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    entries
        .map(|path| {
            if path.is_dir() {
                hd_files(&path)
            } else {
                u64::from(path.extension().is_some_and(|e| e == "hd"))
            }
        })
        .sum()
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

/// The calls of `report` that parsed no file, and the copies they made: a
/// parse takes the source in and gives 22 columns.
fn past_the_parser(report: &str) -> (u64, u64) {
    let of = |name| counter(report, name);
    let parses = of("stage_parses");
    (of("stage_calls") - parses, of("stage_copies") - 22 * parses)
}

/// The calls of `report` that asked for a link's units or its module: neither
/// a parse nor a body's job of the optimizer stage.
fn code_calls(report: &str) -> u64 {
    past_the_parser(report).0 - counter(report, "stage_jobs")
}

/// Every file, std's included, is parsed by the embedded stage, with one
/// copy per column, and its errors are reported.
#[test]
fn a_program_checks_through_the_embedded_syntax_stage() {
    let dir = empty_package("syntax");
    std::fs::write(
        dir.join("src/main.hd"),
        include_str!("programs/selfhost/lexer_errors.hd"),
    )
    .unwrap();
    let work = dir.join("work.json");
    let out = check_stage(&dir, &work, "", None);
    // An error `hd` reports exits 101 (cli.exit.hd-failure).
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("unterminated-string"),
        "{out:?}"
    );
    let report = std::fs::read_to_string(&work).unwrap();
    assert!(counter(&report, "stage_calls") > 1, "{report}");
    assert_eq!(counter(&report, "stage_declined"), 0, "{report}");
    // The source in, and the 13 token and 7 tree columns out, for each file.
    // Then the program that words the report asks for its job, takes it,
    // gives the text, and asks for the next.
    assert_eq!(past_the_parser(&report), (0, 4), "{report}");
}

/// A parser that declines a file ends the run with an internal error that
/// names the file: there is no other parser.
#[test]
fn a_file_the_parser_declines_ends_the_run_with_an_internal_error() {
    let dir = empty_package("declines");
    let work = dir.join("work.json");
    let package = stubs("selfhost_front_declines");
    let out = check_stage(&dir, &work, "syntax,resolve", Some(&package));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert!(
        stderr.contains("the ported `syntax` stage has no result for src/main.hd: it declined it"),
        "{out:?}"
    );
    assert!(!stderr.contains("panicked at"), "{out:?}");
}

/// The code stage makes a link's units in one call and its module in
/// another, in a dev and a release build, and makes them alike when `HD_SELFHOST` builds it from its package.
#[test]
fn a_program_runs_on_the_module_the_code_stage_makes() {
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
    for (profile, built) in [
        (&["run"][..], false),
        (&["run"][..], true),
        (&["run", "--release"][..], false),
    ] {
        let work = dir.join("work.json");
        let cache = dir.join(if built { "cache-built" } else { "cache" });
        crate::own_objects(&cache);
        let mut command = crate::hd_cmd(&dir, &cache);
        if built {
            prime(&dir, "code", &package);
            command
                .env("HD_SELFHOST", "code")
                .env("HD_SELFHOST_PATH", &package);
        }
        let ported = command
            .env("HD_WORK", &work)
            .env("HD_JOBS", "1")
            .args(profile)
            .output()
            .unwrap();
        assert!(ported.status.success(), "{ported:?}");
        assert_eq!(String::from_utf8_lossy(&ported.stdout), "216 14 -3 17\n");
        let report = std::fs::read_to_string(&work).unwrap();
        // One for the units and one for the module.
        assert_eq!(code_calls(&report), 2, "{report}");
        assert!(counter(&report, "stage_units") > 0, "{report}");
    }
}

/// A link runs in as many instances of the code stage as the build has
/// threads for, and its module is the same with one: a program this long is
/// emitted in more than one request, and its functions are optimized in parts.
#[test]
fn a_link_gives_the_same_module_on_any_number_of_threads() {
    let dir = empty_package("threads");
    let step = include_str!("programs/selfhost/long_step.hd");
    let call = "    stepNUMBER(&mut all)\n";
    let numbered = |text: &str| -> String {
        (0..600)
            .map(|k| text.replace("NUMBER", &k.to_string()))
            .collect()
    };
    let main = include_str!("programs/selfhost/long_main.hd");
    assert!(main.contains(call));
    let main = main.replace(call, &numbered(call)) + "\n" + &numbered(step);
    std::fs::write(dir.join("src/main.hd"), main).unwrap();
    std::fs::write(
        dir.join("hd.toml"),
        "[package]\nname = \"long\"\n\n[capabilities]\nConsole = true\n",
    )
    .unwrap();
    let [alone, shared] = ["1", "4"].map(|threads| {
        let cache = dir.join(format!("cache-{threads}"));
        crate::own_objects(&cache);
        let trace = dir.join("trace.json");
        let built = crate::hd_cmd(&dir, &cache)
            .env("HD_JOBS", threads)
            .env("HD_TRACE", &trace)
            .args(["build", "--release", "--engine=node", "--format=wasm"])
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let trace = std::fs::read_to_string(&trace).unwrap();
        let spans = |name: &str| trace.matches(name).count();
        (
            std::fs::read(dir.join("build/release/long.wasm")).unwrap(),
            spans("link: emit batch"),
            spans("link: a part"),
        )
    });
    assert_eq!((alone.1, alone.2), (1, 0));
    assert!(shared.1 > 1 && shared.2 > 1, "{} {}", shared.1, shared.2);
    assert!(alone.0 == shared.0, "the module depends on the threads");
}

/// A rebuild asks the code stage for the units an edit reaches, not for the
/// program's: the store keeps the ones it made, with what they read. A
/// rebuild with no change makes no stage call, and one that adds a function
/// no unit reaches asks for no unit. Each module is the one a clean build of
/// the same source makes.
#[test]
fn a_rebuild_asks_the_code_stage_for_what_an_edit_reaches() {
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
    // Named, since a `dist` build's release output is a `.cwasm` module.
    let portable = ["build", "--engine=node", "--format=wasm"];
    let release = [&portable[..], &["--release"]].concat();
    for (output, profile) in [("debug", &portable[..]), ("release", &release[..])] {
        let mut builds = 0;
        // The module a build makes, and its counters.
        let mut build = |warm: bool| {
            let work = dir.join("work.json");
            let fresh = dir.join(format!("clean-{output}-{builds}"));
            let mut command = if warm {
                crate::hd_cmd(&dir, &cache)
            } else {
                builds += 1;
                crate::own_objects(&fresh);
                crate::hd_cmd(&dir, &fresh)
            };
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
        // The build made `units` anew, and asked the stage for no other. A
        // debug `hd` asks for the units its store holds too, to compare them
        // (`hd_wasm::UnitStore::verify`), so there only the first is known.
        let made = |report: &str, units: u64| {
            assert_eq!(counter(report, "units_emitted"), units, "{report}");
            if !cfg!(debug_assertions) {
                assert_eq!(counter(report, "stage_units"), units, "{report}");
                let calls = 1 + u64::from(units > 0);
                assert_eq!(code_calls(report), calls, "{report}");
            }
        };
        write(main, util);
        let (cold, report) = build(true);
        // Its units, and its module.
        assert_eq!(code_calls(&report), 2, "{report}");
        assert!(counter(&report, "stage_units") > steps, "{report}");
        let (clean, report) = build(false);
        let all = counter(&report, "units_emitted");
        assert!(cold == clean, "{profile:?}: the first build");

        let (again, report) = build(true);
        assert_eq!(past_the_parser(&report).0, 0, "{report}");
        assert!(cold == again, "{profile:?}: the unchanged build");

        // `note` and `main`, which reads it.
        write(&noted, util);
        let (edited, report) = build(true);
        made(&report, 2);
        assert_eq!(counter(&report, "units_reused"), all - 2, "{report}");
        assert!(edited == build(false).0, "{profile:?}: the edited build");

        write(&unused, util);
        let (added, report) = build(true);
        // The link alone: no unit.
        made(&report, 0);
        assert!(
            edited == added,
            "{profile:?}: the build with an unused function"
        );

        // `bump` and its callers, each of which read it.
        write(&unused, &bumped);
        let (edited, report) = build(true);
        made(&report, steps + 1);
        assert_eq!(counter(&report, "units_reused"), all - steps - 1);
        assert!(
            edited == build(false).0,
            "{profile:?}: the build of the edited callee"
        );
    }
}

/// The front stage, the parser and the resolver in one program: hd writes
/// the interface of every unit, std's included, and the Rust checker
/// reads those. Each check reports what it reports on the Rust stages: a
/// unit that does not parse, a warm run, an edit that leaves another
/// unit's interface as it was, and one that makes it anew. The same instance
/// gives each file's columns, and a unit is resolved from the parse it kept.
/// A REPL session sees `src/lib.hd`'s private names and what earlier inputs
/// left, which the stage nests.
#[test]
fn a_program_checks_through_the_front_stage_which_parses_each_file_once() {
    let dir = empty_package("front");
    let work = dir.join("work.json");
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    // The stage is built here, so no count below holds its own files.
    let built = check_stage(&dir, &work, "resolve", Some(&package));
    assert!(built.status.success(), "{built:?}");
    let shapes = include_str!("programs/selfhost/shapes.hd");
    for (file, text) in [
        (
            "src/main.hd",
            include_str!("programs/selfhost/resolver_main.hd"),
        ),
        ("src/shapes.hd", shapes),
        ("src/broken.hd", include_str!("programs/selfhost/broken.hd")),
    ] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    // A run's units and parses, once it agrees with the Rust resolver.
    let agrees = || {
        let rust = check_stage(&dir, &dir.join("rust.json"), "resolve", None);
        let ported = check_stage(&dir, &work, "resolve", Some(&package));
        let stderr = String::from_utf8_lossy(&rust.stderr).into_owned();
        assert_eq!(String::from_utf8_lossy(&ported.stderr), stderr);
        assert_eq!(ported.status.code(), rust.status.code());
        assert_eq!(ported.stdout, rust.stdout);
        let report = std::fs::read_to_string(&work).unwrap();
        assert_eq!(counter(&report, "stage_declined"), 0, "{report}");
        let [units, parses] = ["stage_units", "stage_parses"].map(|name| counter(&report, name));
        (stderr, units, parses)
    };
    let (stderr, units, files) = agrees();
    for code in [
        "private-import",
        "unknown-import",
        "unknown-type",
        "syntax-error",
    ] {
        assert!(stderr.contains(code), "{stderr}");
    }
    // The hint for the unknown type reads all of std, so every file is parsed,
    // and once: std's, the package's three and the driver's `std.rt.entry`.
    let std = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/std");
    assert_eq!(files, hd_files(&std) + 4);
    assert!(units > 1, "{units}");
    // The entries answer a second run.
    let (_, units, parses) = agrees();
    assert_eq!((units, parses), (0, 0));
    // An edit parses the package's files and the few of std's that the
    // report reads. A private name is no part of what `main` read, but a failed use of
    // it reports another code.
    std::fs::write(
        dir.join("src/shapes.hd"),
        shapes.replace("fn hidden", "fn hidden_no_more"),
    )
    .unwrap();
    let (edited, _, parses) = agrees();
    assert_ne!(edited, stderr);
    assert!(parses > 0 && 4 * parses < files, "{parses} {files}");
    std::fs::write(
        dir.join("src/shapes.hd"),
        shapes.replace("fn hidden", "pub fn hidden"),
    )
    .unwrap();
    let (_, _, parses) = agrees();
    assert!(parses > 0 && 4 * parses < files, "{parses} {files}");
    // The conformance session of a library with a private function. Its last
    // input uses that name and one an earlier input's `use` brought in.
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/conformance/cli/repl-package-lib");
    std::fs::remove_file(dir.join("src/main.hd")).unwrap();
    for file in ["session.in", "src/lib.hd", "src/util.hd"] {
        std::fs::copy(fixture.join(file), dir.join(file)).unwrap();
    }
    let args = ["--repl", "session.in"];
    let out = run_stage(&dir, &work, "syntax,resolve", Some(&package), &args);
    let transcript = std::fs::read_to_string(fixture.join("transcript.txt")).unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), transcript, "{out:?}");
    let report = std::fs::read_to_string(&work).unwrap();
    assert!(counter(&report, "stage_units") >= 4, "{report}");
    assert_eq!(counter(&report, "stage_declined"), 0, "{report}");
}

/// The work of an import cycle grows with its modules, not with their
/// square. A unit resolved from cached syntax parses its files then, and
/// each is asked for by its module, so its text is hashed once more. The
/// unit is built once, and gives each of its modules to be checked. An
/// edit that leaves its interface builds no unit: the module edited is
/// lowered alone.
#[test]
fn a_cycle_of_modules_is_built_once_and_gives_each_module_once() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    // The cycle's bytes, and what the check after an edit of one module's
    // interface hashes and copies.
    let edited = |modules: usize| {
        let dir = empty_package(&format!("cycle-{modules}"));
        // Module `k` of the cycle, which calls the next one's function,
        // with `from` replaced by `to`.
        let module = |k: usize, (from, to): (&str, &str)| {
            let next = ((k + 1) % modules).to_string();
            let text = include_str!("programs/selfhost/cycle.hd")
                .replace("NEXT", &next)
                .replace("HERE", &k.to_string())
                .replace(from, to);
            std::fs::write(dir.join(format!("src/m{k}.hd")), &text).unwrap();
            text.len() as u64
        };
        let text: u64 = (0..modules).map(|k| module(k, ("", ""))).sum();
        let work = dir.join("work.json");
        let check = || {
            let out = check_stage(&dir, &work, "syntax,resolve", Some(&package));
            assert!(out.status.success(), "{out:?}");
            let report = std::fs::read_to_string(&work).unwrap();
            let of = |name| counter(&report, name);
            assert_eq!(of("stage_declined"), 0, "{report}");
            let built = [of("stage_units"), of("stage_modules")];
            (built, [of("stage_key_bytes"), of("stage_copied_bytes")])
        };
        check();
        let interface = ("(n: i32)", "(n: i32, more: i32 = 0)");
        module(0, interface);
        let (built, bytes) = check();
        assert_eq!(built, [1, modules as u64]);
        module(0, ("== 0: 0", "== 0: 1"));
        // Back to the first interface, so the unit is built again, and
        // then only its body differs.
        check();
        module(0, ("== 0: 0", "== 0: 2"));
        assert_eq!(check().0, [0, 1]);
        (text, bytes)
    };
    let (small, few) = edited(8);
    let (large, many) = edited(40);
    // A file is named once for its own columns and once in its unit's job.
    assert!(
        many[0] - few[0] <= 3 * (large - small),
        "{few:?} bytes for {small}, {many:?} for {large}"
    );
    // What crosses for one more module: its job, columns and answers.
    assert!(many[1] - few[1] <= 32 * 5000, "{few:?} {many:?}");
}

/// A front stage that stops fails the job it runs with an internal error
/// that names the stage and the file, and each job after it: nothing
/// waits for it and no Rust stage stands in.
#[test]
fn a_front_stage_that_stops_ends_the_run_with_an_internal_error() {
    let dir = empty_package("front-stops");
    let work = dir.join("work.json");
    let out = check_stage(
        &dir,
        &work,
        "syntax,resolve",
        Some(&stubs("selfhost_front_stops")),
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert!(
        stderr.contains("the ported `syntax` stage failed on src/main.hd: the `front` stage ended"),
        "{out:?}"
    );
    assert!(stderr.contains("no job for me"), "{out:?}");
    assert!(!stderr.contains("panicked at"), "{out:?}");
}

/// An interface that names a unit its own does not reach is an internal
/// error that names both, and the run ends: that unit may wait for this one.
#[test]
fn an_interface_that_names_a_unit_it_does_not_reach_is_an_internal_error() {
    let dir = empty_package("out-of-order");
    let work = dir.join("work.json");
    let stub = stubs("selfhost_front_out_of_order");
    let out = check_stage(&dir, &work, "resolve", Some(&stub));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert!(
        stderr.contains("its interface names an item of unit std.http, which it does not use"),
        "{out:?}"
    );
    assert!(!stderr.contains("module-cycle"), "{out:?}");
}

/// A name no `use` brought in: the front stage builds std's import index
/// for the resolver's hint, the store keeps it, and the checker's hint
/// reads it back. A checker that asks first has the stage build it.
#[test]
fn a_hint_reads_the_import_index_the_front_stage_built_once() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    let resolver = (
        include_str!("programs/selfhost/hint_type.hd"),
        "unknown-type: no type named `StringBuilder`; add `use std.text.StringBuilder`",
    );
    let checker = (
        include_str!("programs/selfhost/hint_value.hd"),
        "unknown-name: `min` is not defined; add `use std.cmp.min`",
    );
    for (name, order) in [
        ("hint-type", [resolver, checker]),
        ("hint-value", [checker, resolver]),
    ] {
        let dir = empty_package(name);
        let work = dir.join("work.json");
        // Std's modules are parsed for the index, in the first run only.
        for (k, (text, hint)) in order.into_iter().enumerate() {
            std::fs::write(dir.join("src/main.hd"), text).unwrap();
            let out = check_stage(&dir, &work, "syntax,resolve", Some(&package));
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains(hint), "{stderr}");
            let report = std::fs::read_to_string(&work).unwrap();
            let parses = counter(&report, "stage_parses");
            assert_eq!(parses > 50, k == 0, "{name} {k}: {report}");
            assert_eq!(counter(&report, "stage_declined"), 0, "{report}");
        }
    }
}

/// The real check stage: the bodies hd checked are taken in place of the
/// Rust checker's. The program builds to the bytes it builds to without
/// the stage, a binding that a ported function assigns is read again and not
/// taken for a constant, a module's initialization order sees the calls of a ported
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
    let mut taken = Vec::new();
    // Without a stage, through the check stage alone, and through the front
    // stage, which checks the units it resolved.
    for (stages, package) in [
        ("check", None),
        ("check", Some(package.as_path())),
        ("syntax,resolve,check", Some(package.as_path())),
    ] {
        let out = run_stage(&dir, &work, stages, package, &build);
        assert!(out.status.success(), "{out:?}");
        images.push(std::fs::read(built(&dir)).unwrap());
        let report = std::fs::read_to_string(&work).unwrap();
        taken.push(counter(&report, "stage_bodies"));
    }
    assert!(images[0] == images[1], "the check stage's build differs");
    assert!(images[0] == images[2], "the front stage's build differs");
    // `numbers.hd`'s twenty-eight functions, three defaults, its
    // initialization, four methods of its errors, a forwarded one and a
    // function's facts, and what std's modules give.
    assert!(taken[1] >= 38, "{taken:?}");
    assert_eq!(taken[1], taken[2], "{taken:?}");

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
    for stages in ["check", "syntax,resolve,check"] {
        let ported = check_stage(&dir, &work, stages, Some(&package));
        assert_eq!(String::from_utf8_lossy(&ported.stderr), stderr);
        assert_eq!(ported.status.code(), rust.status.code());
        let report = std::fs::read_to_string(&work).unwrap();
        // `through` and `limit`: `wrong` reports an error.
        assert_eq!(counter(&report, "stage_bodies"), 2, "{report}");
    }
}

/// A match just under `MATCH_WORK` is the port's and builds to the same
/// bytes; with one arm more it is `match-too-complex`, which the Rust
/// checker reports. 500 guarded arms and `arms` arms `(0, k, _)` before a
/// final `_` take `1009 * arms + 4016` steps: `match_of_work` of
/// `crates/hd_driver/tests/all/match_work.rs`, for these numbers.
#[test]
fn a_match_at_the_work_limit_is_the_ported_checkers() {
    let dir = empty_package("match-work");
    let write = |arms: u64| {
        let mut text = String::new();
        for line in include_str!("programs/selfhost/match_work.hd").split_inclusive('\n') {
            if line.contains("if g") {
                text.push_str(&line.repeat(500));
            } else if line.contains("=> 8") {
                text.extend((0..arms).map(|k| line.replace('8', &k.to_string())));
            } else {
                text.push_str(line);
            }
        }
        std::fs::write(dir.join("src/main.hd"), text).unwrap();
    };
    let work = dir.join("work.json");
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    let most = (u64::from(hd_base::limits::MATCH_WORK) - 4016) / 1009;
    write(most);
    let mut images = Vec::new();
    for package in [None, Some(package.as_path())] {
        let out = run_stage(&dir, &work, "check", package, &["build"]);
        assert!(out.status.success(), "{out:?}");
        images.push(std::fs::read(built(&dir)).unwrap());
    }
    assert!(images[0] == images[1], "the two builds differ");
    let taken = |report: &Path| counter(&std::fs::read_to_string(report).unwrap(), "stage_bodies");
    // The build counts std's bodies too, so a check of an edit counts these.
    write(most - 1);
    let out = check_stage(&dir, &work, "check", Some(&package));
    assert!(out.status.success(), "{out:?}");
    assert_eq!(taken(&work), 2);
    write(most + 1);
    let rust = check_stage(&dir, &dir.join("rust.json"), "check", None);
    let ported = check_stage(&dir, &work, "check", Some(&package));
    let stderr = String::from_utf8_lossy(&rust.stderr);
    assert!(stderr.contains("match-too-complex"), "{stderr}");
    assert_eq!(String::from_utf8_lossy(&ported.stderr), stderr);
    assert_eq!(ported.status.code(), rust.status.code());
    // `main` calls `pick`, whose requirements Rust infers, so it is left too.
    assert_eq!(taken(&work), 0);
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
        .env("HD_SELFHOST", "assemble")
        .arg("check")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "HD_SELFHOST names `assemble`, which is no ported stage; the stages are: syntax, resolve, check, opt, code"
        ),
        "{out:?}"
    );
}

/// `hd build --release` of `main` through the ported optimizer's stage on
/// `jobs` threads: the module, and the work report.
fn optimized(name: &str, main: &str, jobs: &str) -> (Vec<u8>, String) {
    optimized_in(&empty_package(name), main, jobs)
}

/// The same in `dir`, with the cache its last build left.
fn optimized_in(dir: &Path, main: &str, jobs: &str) -> (Vec<u8>, String) {
    std::fs::write(dir.join("src/main.hd"), main).unwrap();
    let manifest = "[package]\nname = \"empty\"\n\n[[executable]]\nname = \"out\"\nmodule = \"main\"\n\n[capabilities]\nConsole = true\n";
    std::fs::write(dir.join("hd.toml"), manifest).unwrap();
    let cache = dir.join("cache");
    crate::own_objects(&cache);
    let work = dir.join("work.json");
    let out = crate::hd_cmd(dir, &cache)
        .env("HD_WORK", &work)
        .env("HD_JOBS", jobs)
        .args(["build", "--release", "--format", "wasm"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let report = std::fs::read_to_string(&work).unwrap();
    (
        std::fs::read(dir.join("build/release/out.wasm")).unwrap(),
        report,
    )
}

/// An edit to a callee's body changes what the ownership passes know of it:
/// `keep` first reads its row, then holds it, and `down` and `up`, which
/// call each other, reach it. A build over the last one's cache makes the
/// module of a clean one, and takes fewer jobs. An `hd` with debug
/// assertions makes each stored body again to compare the two
/// (`CacheVerification::Always`), so there the units it reuses show it.
#[test]
fn a_rebuild_after_a_callees_edit_makes_the_module_of_a_clean_build() {
    let reads = include_str!("programs/selfhost/shelf.hd");
    let holds = reads.replace("shelf.seen += row.len()", "shelf.rows.push(row)");
    assert_ne!(reads, holds);
    let dir = empty_package("opt-edit");
    let (before, _) = optimized_in(&dir, reads, "1");
    let (after, warm) = optimized_in(&dir, &holds, "1");
    let (clean, cold) = optimized("opt-edit-clean", &holds, "1");
    assert!(before != after, "the edit is not seen");
    assert!(after == clean, "the rebuild differs from a clean build");
    assert_eq!(counter(&cold, "units_reused"), 0, "{cold}");
    assert!(counter(&warm, "units_reused") > 0, "{warm}");
    let (warm, cold) = (counter(&warm, "stage_calls"), counter(&cold, "stage_calls"));
    let most = if cfg!(debug_assertions) {
        cold
    } else {
        cold - 1
    };
    assert!((1..=most).contains(&warm), "{warm} of {cold}");
}

/// The optimizer's stage gives a body that no other job shaped: one
/// instance that takes every body and eight that share them make the same
/// module, whichever took which.
#[test]
fn the_optimizers_stage_makes_the_same_module_on_any_number_of_threads() {
    use std::fmt::Write as _;
    let mut main = String::new();
    for k in 0..40 {
        writeln!(
            main,
            "fn link{k}(items: &List[i32]) -> i32:\n    let all = {k}\n    for x in items:\n        all += x * {k}\n    all\n"
        )
        .unwrap();
    }
    main.push_str("pub fn main() -> void $ Console:\n    items := [1, 2, 3]\n");
    for k in 0..40 {
        writeln!(main, "    println(link{k}(&items))").unwrap();
    }
    let (one, report) = optimized("opt-one", &main, "1");
    assert!(past_the_parser(&report).0 > 40, "{report}");
    let (eight, _) = optimized("opt-eight", &main, "8");
    assert!(one == eight, "the module depends on the threads");
}

/// A chain of calls thousands deep starts no job inside another, so it
/// takes neither native stack nor an instance per link, nor a job per copied
/// link, and its jobs grow with its functions.
#[test]
fn a_deep_chain_of_calls_takes_one_optimizer_job_at_a_time() {
    use std::fmt::Write as _;
    let calls = |depth: usize| {
        let mut main = String::from("fn link0(n: i32) -> i32: n\n\n");
        for k in 1..=depth {
            writeln!(
                main,
                "fn link{k}(n: i32) -> i32:\n    if n == {k}: 0 else: link{}(n + 1)\n",
                k - 1
            )
            .unwrap();
        }
        writeln!(
            main,
            "pub fn main() -> void $ Console:\n    println(link{depth}(1))"
        )
        .unwrap();
        let (_, report) = optimized(&format!("opt-chain-{depth}"), &main, "1");
        past_the_parser(&report).0
    };
    // The jobs of std's functions, and the link's calls, which every build has.
    let fixed = calls(1);
    let (short, long) = (calls(1000) - fixed, calls(4000) - fixed);
    // The caller's job cleans the links it copies: fewer jobs than links.
    // A job that starts another fails the build.
    assert!(short < 1000, "{short} {long}");
    // Four times the links, about four times the jobs.
    assert!(long >= 3 * short, "{short} {long}");
    assert!(long <= 5 * short, "{short} {long}");
}

/// The uses of a module that `main` never reaches are judged by their
/// paths, in hd, though no unit of it is built.
#[test]
fn a_wrong_use_path_of_an_unreached_module_is_an_error() {
    let dir = empty_package("unbuilt");
    std::fs::write(dir.join("src/main.hd"), "pub fn main() -> void: pass\n").unwrap();
    let unreached = include_str!("programs/selfhost/unbuilt_uses.hd");
    std::fs::write(dir.join("src/unreached.hd"), unreached).unwrap();
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost");
    let work = dir.join("work.json");
    let cache = dir.join("cache");
    crate::own_objects(&cache);
    let out = crate::hd_cmd(&dir, &cache)
        .env("HD_SELFHOST", "syntax,resolve")
        .env("HD_SELFHOST_PATH", package)
        .env("HD_WORK", &work)
        .env("HD_JOBS", "1")
        .arg("run")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    for error in [
        "src/unreached.hd:1:1: unknown-module: no module named `empty.nowhere`",
        "src/unreached.hd:2:1: unknown-module: `dep.none` names no dependency of this package",
        "src/unreached.hd:3:1: unknown-module: the path goes above the root",
    ] {
        assert!(stderr.contains(error), "{stderr}");
    }
    let report = std::fs::read_to_string(&work).unwrap();
    assert_eq!(counter(&report, "stage_declined"), 0, "{report}");
}
