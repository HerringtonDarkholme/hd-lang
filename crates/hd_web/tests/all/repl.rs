//! The playground's REPL sessions: each input builds the session program,
//! initialized input modules are imported by later extensions. The host
//! reports an outcome before the compiler commits an extension's ABI.

use hd_web::{Response, STATUS_ERRORS, STATUS_MALFORMED, STATUS_OK, Session};

use crate::{repl_input, repl_outcome, repl_rebuild_as, repl_start};

const OUTCOME_JOINED: u8 = 0;
const OUTCOME_DROPPED: u8 = 1;
const OUTCOME_FAILED: u8 = 2;

/// The names of a module's exports.
fn exports(wasm: &[u8]) -> Result<Vec<String>, String> {
    hd_run::module_exports(wasm)
}

fn input_num(r: &Response) -> u32 {
    let rest = r.json.split("\"input\":").nth(1).expect("input field");
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().expect("u32 input")
}

/// A started session.
fn started(files: &[(&str, &str)]) -> Session {
    let mut s = Session::new(crate::std_fixture::std().clone());
    let start = s.respond(&repl_start(files));
    assert_eq!(start.status, STATUS_OK, "{}", start.json);
    assert_eq!(start.json, "{\"diagnostics\":[],\"input\":0}");
    assert!(start.wasm.is_empty());
    s
}

/// Builds `text` as the next input, which must build, and reports that it
/// ran with status 0.
fn joined(s: &mut Session, text: &str) -> Response {
    let b = s.respond(&repl_input(text));
    assert_eq!(b.status, STATUS_OK, "{text}: {}", b.json);
    assert!(!b.wasm.is_empty(), "{text}");
    let n = input_num(&b);
    let out = s.respond(&repl_outcome(n, OUTCOME_JOINED));
    assert_eq!(out.status, STATUS_OK, "{}", out.json);
    b
}

/// #3331: a doc example's REPL input keeps its body one function
/// (`DocTest.repl_input` of `selfhost/src/doc/examples.hd`), so a literal's
/// class stays open across its statements (`types.literal.local.class.open`):
/// `box(0)` read as `*mut i32` builds, and so does an example of `std.task`,
/// each in a fresh session as a page's Run starts one.
#[test]
fn doc_examples_build_as_one_repl_input() {
    for input in include_str!("repl_inputs.txt").split("---\n") {
        joined(&mut started(&[]), input);
    }
}

/// The spec's Redefinition example (`cli.repl.redeclare.binding`): a
/// binding, functions that read it, calls, and a redeclared name. Each
/// input's module imports the earlier initialized modules.
#[test]
fn a_session_returns_one_program_per_input() -> Result<(), String> {
    let mut s = started(&[]);
    let rate = joined(&mut s, "rate := +3\n");
    assert_eq!(input_num(&rate), 1);
    joined(&mut s, "fn price(n: i32) -> i32: n * rate\n");
    joined(&mut s, "fn total() -> i32: price(+2)\n");
    let call = joined(&mut s, "total()\n");
    assert_eq!(input_num(&call), 4);
    let names = exports(&call.wasm)?;
    assert!(names.contains(&"hd.init.4".to_owned()), "{names:?}");
    assert!(names.contains(&"hd.poll.4".to_owned()), "{names:?}");
    for n in 1..4 {
        assert!(!names.contains(&format!("hd.init.{n}")), "{names:?}");
        assert!(!names.contains(&format!("hd.poll.{n}")), "{names:?}");
    }
    let base_names = exports(&rate.wasm)?;
    assert!(base_names.iter().any(|n| n == "hd.reset"), "{base_names:?}");
    let wat = wasmprinter::print_bytes(&call.wasm).unwrap();
    assert!(wat.contains("\"hd:session:"), "{wat}");

    let redeclared = s.respond(&repl_input("fn price(n: i32) -> i32: n * rate + 1\n"));
    assert_eq!(redeclared.status, STATUS_ERRORS, "{}", redeclared.json);
    assert!(redeclared.wasm.is_empty());
    assert!(
        redeclared
            .json
            .contains("\"path\":\"repl#5\",\"code\":\"duplicate-binding\""),
        "{}",
        redeclared.json
    );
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
    let panicked = s.respond(&repl_input("x := 1\n"));
    assert_eq!(panicked.status, STATUS_OK, "{}", panicked.json);
    assert!(!panicked.wasm.is_empty());
    assert_eq!(
        s.respond(&repl_outcome(input_num(&panicked), OUTCOME_FAILED))
            .status,
        STATUS_OK
    );
    let unknown = s.respond(&repl_input("x + 1\n"));
    assert_eq!(unknown.status, STATUS_ERRORS, "{}", unknown.json);
    assert!(unknown.wasm.is_empty());
    assert!(
        unknown.json.contains("\"code\":\"unknown-name\""),
        "{}",
        unknown.json
    );
    let x = joined(&mut s, "x := 2\n");
    assert_eq!(input_num(&x), 3);
    // Failed input code remains in its initialized epoch, although the
    // compiler hides its declarations from subsequent source inputs.
    let names = exports(&x.wasm)?;
    assert!(!names.iter().any(|n| n == "hd.init.1"), "{names:?}");
    let wat = wasmprinter::print_bytes(&x.wasm).unwrap();
    assert!(wat.contains("\"hd:session:0\""), "{wat}");

    let stopped = s.respond(&repl_input("z := 3\n"));
    assert_eq!(
        s.respond(&repl_outcome(input_num(&stopped), OUTCOME_DROPPED))
            .status,
        STATUS_OK
    );
    let broken = s.respond(&repl_input("y := missing\n"));
    assert_eq!(broken.status, STATUS_ERRORS);
    assert!(broken.wasm.is_empty());
    let y = joined(&mut s, "y := x\nz := 4\n");
    let names = exports(&y.wasm)?;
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
    let named = s.respond(&repl_input("n + secret()\n"));
    assert_eq!(named.status, STATUS_ERRORS, "{}", named.json);
    assert!(named.wasm.is_empty());
    assert!(
        named.json.contains("\"path\":\"src/lib.hd\""),
        "{}",
        named.json
    );
    assert!(
        !named.json.contains("\"path\":\"src/main.hd\""),
        "{}",
        named.json
    );
    assert!(
        !named.json.contains("\"path\":\"src/junk.hd\""),
        "{}",
        named.json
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
    assert_eq!(s.respond(&repl_input("1\n")).status, STATUS_MALFORMED);
    assert_eq!(
        s.respond(&repl_outcome(0, OUTCOME_JOINED)).status,
        STATUS_MALFORMED
    );
    assert_eq!(s.respond(&repl_start(&[])).status, STATUS_OK);
    let one = s.respond(&repl_input("1\n"));
    assert_eq!(one.status, STATUS_OK);
    let blocked = s.respond(&repl_input("2\n"));
    assert_eq!(
        (blocked.status, blocked.json.as_str()),
        (
            STATUS_MALFORMED,
            "{\"error\":\"input 1 has no outcome yet\"}"
        )
    );
    assert_eq!(
        s.respond(&repl_outcome(2, OUTCOME_JOINED)).status,
        STATUS_MALFORMED
    );
    assert_eq!(
        s.respond(&repl_outcome(input_num(&one), OUTCOME_JOINED))
            .status,
        STATUS_OK
    );
    // An outcome is taken once.
    assert_eq!(
        s.respond(&repl_outcome(1, OUTCOME_JOINED)).status,
        STATUS_MALFORMED
    );
    assert_eq!(
        s.respond(&repl_start(&[("repl#1", "x := 1\n")])).status,
        STATUS_MALFORMED
    );
}

/// A compiled but unexecuted/stopped input never consumes a linking epoch.
#[test]
fn dropped_inputs_do_not_commit_their_initialized_module_abi() {
    let mut s = started(&[]);
    joined(&mut s, "let count = +1\n");
    let dropped = s.respond(&repl_input("ghost := count + 10\n"));
    assert_eq!(dropped.status, STATUS_OK, "{}", dropped.json);
    assert_eq!(
        s.respond(&repl_outcome(input_num(&dropped), OUTCOME_DROPPED))
            .status,
        STATUS_OK
    );
    let next = joined(&mut s, "count = count + 1\ncount\n");
    let wat = wasmprinter::print_bytes(&next.wasm).unwrap();
    assert!(wat.contains("\"hd:session:0\""), "{wat}");
    assert!(!wat.contains("\"hd:session:1\""), "{wat}");
    let missing = s.respond(&repl_input("ghost\n"));
    assert_eq!(missing.status, STATUS_ERRORS);
    assert!(missing.wasm.is_empty());
    assert!(
        missing.json.contains("\"code\":\"unknown-name\""),
        "{}",
        missing.json
    );
}

/// The final historical build is a self-contained base. The next live
/// input imports it as epoch zero, regardless of the source input count.
#[test]
fn rebuilding_sources_publishes_one_initialized_base_abi() -> Result<(), String> {
    let mut session = started(&[]);
    let one = session.respond(&repl_rebuild_as(1, "let count = +1\n"));
    assert_eq!(one.status, STATUS_OK, "{}", one.json);
    assert_eq!(
        session.respond(&repl_outcome(1, OUTCOME_JOINED)).status,
        STATUS_OK
    );
    let two = session.respond(&repl_rebuild_as(2, "count = count + 1\n"));
    assert_eq!(two.status, STATUS_OK, "{}", two.json);
    let names = exports(&two.wasm)?;
    assert!(names.iter().any(|name| name == "hd.init.1"));
    assert!(names.iter().any(|name| name == "hd.init.2"));
    let base = wasmprinter::print_bytes(&two.wasm).unwrap();
    assert!(!base.contains("\"hd:session:0\""));
    assert_eq!(
        session.respond(&repl_outcome(2, OUTCOME_JOINED)).status,
        STATUS_OK
    );
    let three = joined(&mut session, "count\n");
    let tail = wasmprinter::print_bytes(&three.wasm).unwrap();
    assert!(tail.contains("\"hd:session:0\""), "{tail}");
    assert!(!tail.contains("\"hd:session:1\""), "{tail}");
    Ok(())
}
