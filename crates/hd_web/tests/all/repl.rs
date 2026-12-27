//! The playground's REPL sessions: each input builds the session program,
//! initialized input modules are imported by later extensions. The host
//! reports an outcome before the compiler commits an extension's ABI.

use hd_driver::diagnostics::Diag;
use hd_web::{ReplBuild, ReplError, ReplOutcome, Session};

fn errors(b: &ReplBuild) -> Vec<String> {
    b.diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect()
}

/// The names of a module's exports.
fn exports(wasm: &[u8]) -> Result<Vec<String>, String> {
    hd_run::module_exports(wasm)
}

/// A started session.
fn started(files: &[(&str, &str)]) -> Session {
    let mut s = Session::new(crate::std_fixture::std().clone());
    let start = s.repl_start(files.iter().copied()).expect("start");
    assert!(errors(&start).is_empty(), "{:?}", errors(&start));
    assert_eq!((start.input, start.wasm.is_none()), (0, true));
    s
}

/// Builds `text` as the next input, which must build, and reports that it
/// ran with status 0.
fn joined(s: &mut Session, text: &str) -> ReplBuild {
    let b = s.repl_input(text).expect("input");
    assert!(errors(&b).is_empty(), "{text}: {:?}", errors(&b));
    assert!(b.wasm.is_some(), "{text}");
    s.repl_outcome(b.input, ReplOutcome::Joined)
        .expect("outcome");
    b
}

/// #3331: a doc example's REPL input keeps its body one function, so a
/// literal's class stays open across its statements
/// (`types.literal.local.class.open`): `box(0)` read as `*mut i32`
/// builds, and so do std.task's examples, unmodified, each in a fresh
/// session as a page's Run starts one.
#[test]
fn doc_examples_build_as_one_repl_input() {
    let read = include_str!("doc_example_local.hd");
    let task = include_str!("../../../../lib/std/task.hd");
    let mut tests = hd_stages::testing::doc_tests("", read);
    tests.extend(hd_stages::testing::doc_tests("task", task));
    for name in [
        "doc pkg.f[0]",
        "doc task.retry[0]",
        "doc task.Retry.when[0]",
        "doc task.apply[0]",
    ] {
        let test = tests.iter().find(|t| t.name == name);
        let input = test.and_then(|t| t.repl_input.clone());
        joined(
            &mut started(&[]),
            &input.unwrap_or_else(|| panic!("{name}")),
        );
    }
}

/// The spec's Redefinition example (`cli.repl.redeclare.binding`): a
/// binding, functions that read it, calls, and a redeclared name. Each
/// input's module imports the earlier initialized modules.
#[test]
fn a_session_returns_one_program_per_input() -> Result<(), String> {
    let mut s = started(&[]);
    let rate = joined(&mut s, "rate := +3\n");
    assert_eq!(rate.input, 1);
    joined(&mut s, "fn price(n: i32) -> i32: n * rate\n");
    joined(&mut s, "fn total() -> i32: price(+2)\n");
    let call = joined(&mut s, "total()\n");
    assert_eq!(call.input, 4);
    let names = exports(call.wasm.as_deref().expect("a module"))?;
    assert!(names.contains(&"hd.init.4".to_owned()), "{names:?}");
    assert!(names.contains(&"hd.poll.4".to_owned()), "{names:?}");
    for n in 1..4 {
        assert!(!names.contains(&format!("hd.init.{n}")), "{names:?}");
        assert!(!names.contains(&format!("hd.poll.{n}")), "{names:?}");
    }
    let base_names = exports(rate.wasm.as_deref().expect("base module"))?;
    assert!(base_names.iter().any(|n| n == "hd.reset"), "{base_names:?}");
    let wat = wasmprinter::print_bytes(call.wasm.as_deref().unwrap()).unwrap();
    assert!(wat.contains("\"hd:session:"), "{wat}");

    let redeclared = s
        .repl_input("fn price(n: i32) -> i32: n * rate + 1\n")
        .expect("input");
    assert!(redeclared.wasm.is_none());
    let codes: Vec<_> = redeclared
        .diagnostics
        .iter()
        .map(|d| {
            (
                d.code.as_ref().map(hd_base::diag::Code::as_str),
                d.file.as_deref(),
            )
        })
        .collect();
    assert_eq!(codes, [(Some("duplicate-binding"), Some("repl#5"))]);
    // A `let` binding is assigned, not declared again.
    joined(&mut s, "let count = +1\n");
    joined(&mut s, "count = count + 1\n");
    Ok(())
}

/// An input that panicked stays in the program but adds nothing
/// (`cli.repl.panic.binding`); one that did not run, or did not build,
/// is dropped. Their names stay free.
#[test]
fn a_failed_input_does_not_join() -> Result<(), String> {
    let mut s = started(&[]);
    let panicked = s.repl_input("x := 1\n").expect("input");
    assert!(panicked.wasm.is_some(), "{:?}", errors(&panicked));
    s.repl_outcome(panicked.input, ReplOutcome::Failed)
        .expect("outcome");
    let unknown = s.repl_input("x + 1\n").expect("input");
    assert!(unknown.wasm.is_none());
    assert!(
        unknown
            .diagnostics
            .iter()
            .any(|d| d.code.as_ref().map(hd_base::diag::Code::as_str) == Some("unknown-name")),
        "{:?}",
        errors(&unknown)
    );
    let x = joined(&mut s, "x := 2\n");
    assert_eq!(x.input, 3);
    // Failed input code remains in its initialized epoch, although the
    // compiler hides its declarations from subsequent source inputs.
    let bytes = x.wasm.as_deref().expect("a module");
    let names = exports(bytes)?;
    assert!(!names.iter().any(|n| n == "hd.init.1"), "{names:?}");
    let wat = wasmprinter::print_bytes(bytes).unwrap();
    assert!(wat.contains("\"hd:session:0\""), "{wat}");

    let stopped = s.repl_input("z := 3\n").expect("input");
    s.repl_outcome(stopped.input, ReplOutcome::Dropped)
        .expect("outcome");
    let broken = s.repl_input("y := missing\n").expect("input");
    assert!(broken.wasm.is_none());
    let y = joined(&mut s, "y := x\nz := 4\n");
    let names = exports(y.wasm.as_deref().expect("a module"))?;
    assert!(!names.iter().any(|n| n == "hd.init.4"), "{names:?}");
    Ok(())
}

/// The session acts as code inside `src/lib.hd` (`cli.repl.package.lib`).
#[test]
fn a_session_sees_the_package_library() {
    let lib = "fn secret() -> i32: +7\n";
    let main = "pub fn main() -> void $ Console:\n    println(1)\n";
    let mut s = started(&[("src/lib.hd", lib), ("src/main.hd", main)]);
    joined(&mut s, "n := secret() * 2\n");
}

/// A package file that does not check stops only the inputs that reach
/// it: `src/main.hd` and a module nothing uses never, and `src/lib.hd`
/// only from the first input that names one of its names, with the
/// library's error. A session started over the fixed library runs it.
#[test]
fn a_broken_package_file_stops_only_the_inputs_that_reach_it() {
    let main = "pub fn main() -> void $ Console:\n    println(missing)\n";
    let junk = "fn (\n";
    let broken = "fn secret() -> i32: \"seven\"\n";
    let mut s = started(&[
        ("src/lib.hd", broken),
        ("src/main.hd", main),
        ("src/junk.hd", junk),
    ]);
    joined(&mut s, "1 + 2\n");
    joined(&mut s, "n := +3\n");
    let named = s.repl_input("n + secret()\n").expect("input");
    assert!(named.wasm.is_none());
    let found = &named.diagnostics;
    let own = |d: &Diag| d.file.as_deref() == Some("src/lib.hd");
    assert!(
        found.iter().any(Diag::is_error) && found.iter().all(own),
        "{found:?}"
    );
    let fixed = "fn secret() -> i32: +7\n";
    let mut s = started(&[
        ("src/lib.hd", fixed),
        ("src/main.hd", main),
        ("src/junk.hd", junk),
    ]);
    joined(&mut s, "n := +3\n");
    joined(&mut s, "n + secret()\n");
}

#[test]
fn a_request_out_of_turn_is_refused() {
    let mut s = Session::new(crate::std_fixture::std().clone());
    assert!(s.repl_input("1\n").is_err());
    assert!(s.repl_outcome(0, ReplOutcome::Joined).is_err());
    s.repl_start(Vec::<(&str, &str)>::new()).expect("start");
    let one = s.repl_input("1\n").expect("input");
    assert_eq!(
        s.repl_input("2\n").err(),
        Some(ReplError("input 1 has no outcome yet".into()))
    );
    assert!(s.repl_outcome(2, ReplOutcome::Joined).is_err());
    s.repl_outcome(one.input, ReplOutcome::Joined)
        .expect("outcome");
    // An outcome is taken once.
    assert!(s.repl_outcome(1, ReplOutcome::Joined).is_err());
    assert!(s.repl_start([("repl#1", "x := 1\n")]).is_err());
}

/// A compiled but unexecuted/stopped input never consumes a linking epoch.
#[test]
fn dropped_inputs_do_not_commit_their_initialized_module_abi() {
    let mut s = started(&[]);
    joined(&mut s, "let count = +1\n");
    let dropped = s.repl_input("ghost := count + 10\n").expect("input");
    assert!(errors(&dropped).is_empty(), "{:?}", errors(&dropped));
    s.repl_outcome(dropped.input, ReplOutcome::Dropped)
        .expect("drop");
    let next = joined(&mut s, "count = count + 1\ncount\n");
    let wat = wasmprinter::print_bytes(next.wasm.as_deref().unwrap()).unwrap();
    assert!(wat.contains("\"hd:session:0\""), "{wat}");
    assert!(!wat.contains("\"hd:session:1\""), "{wat}");
    let missing = s.repl_input("ghost\n").expect("input");
    assert!(missing.wasm.is_none());
    assert!(
        missing
            .diagnostics
            .iter()
            .any(|d| d.code.as_ref().map(hd_base::diag::Code::as_str) == Some("unknown-name"))
    );
}

/// The final historical build is a self-contained base. The next live
/// input imports it as epoch zero, regardless of the source input count.
#[test]
fn rebuilding_sources_publishes_one_initialized_base_abi() -> Result<(), String> {
    let mut session = started(&[]);
    let one = session
        .repl_rebuild_input_as(1, "let count = +1\n")
        .unwrap();
    assert!(errors(&one).is_empty(), "{:?}", errors(&one));
    session.repl_outcome(1, ReplOutcome::Joined).unwrap();
    let two = session
        .repl_rebuild_input_as(2, "count = count + 1\n")
        .unwrap();
    assert!(errors(&two).is_empty(), "{:?}", errors(&two));
    let names = exports(two.wasm.as_deref().unwrap())?;
    assert!(names.iter().any(|name| name == "hd.init.1"));
    assert!(names.iter().any(|name| name == "hd.init.2"));
    let base = wasmprinter::print_bytes(two.wasm.as_deref().unwrap()).unwrap();
    assert!(!base.contains("\"hd:session:0\""));
    session.repl_outcome(2, ReplOutcome::Joined).unwrap();
    let three = joined(&mut session, "count\n");
    let tail = wasmprinter::print_bytes(three.wasm.as_deref().unwrap()).unwrap();
    assert!(tail.contains("\"hd:session:0\""), "{tail}");
    assert!(!tail.contains("\"hd:session:1\""), "{tail}");
    Ok(())
}
