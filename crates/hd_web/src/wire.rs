//! The wire format of the wasm exports (`crates/hd_web/DESIGN.md` §3.1).
//! Request decoding and JSON response formatting live in hd
//! (`selfhost/src/lsp/web_wire.hd`, `selfhost/src/lsp/page.hd`); this module
//! bridges the decoded command to [`Session`].

use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::{Diag, quote};

use crate::{CompileResult, Goal, ReplBuild, ReplError, ReplOutcome, Session};

/// Stage opcodes matching `selfhost/src/lsp/page.hd`.
const OP_DECODE: u8 = 1;
const OP_COMPILE_JSON: u8 = 2;
const OP_REPL_JSON: u8 = 3;

/// `hd_compile`'s status: compiled, and no diagnostic is an error.
pub const STATUS_OK: u32 = 0;
/// Compiled, and some diagnostic is an error.
pub const STATUS_ERRORS: u32 = 1;
/// The request did not decode; the JSON holds the reason.
pub const STATUS_MALFORMED: u32 = 2;

/// What one request produced: the status, the JSON text and the program.
pub struct Response {
    pub status: u32,
    pub json: String,
    /// The programs one after another; empty when the compile produced none.
    pub wasm: Vec<u8>,
}

/// Decodes `request` in the page's stage and runs it in `session`.
pub fn respond(session: &mut Session, request: &[u8]) -> Response {
    let mut job = Vec::with_capacity(1 + request.len());
    job.push(OP_DECODE);
    job.extend_from_slice(request);
    let decoded = match crate::stage::editor(job, &mut |_| Vec::new()) {
        Ok(bytes) => bytes,
        Err(why) => return refused(&why),
    };
    let mut r = Reader::new(&decoded);
    if r.u8() == 0 {
        return Response {
            status: STATUS_MALFORMED,
            json: r.str().to_owned(),
            wasm: Vec::new(),
        };
    }
    let goal = r.u8();
    let count = r.count();
    let mut files = Vec::with_capacity(count);
    for _ in 0..count {
        files.push((r.str().to_owned(), r.str().to_owned()));
    }
    let entry = r.str().to_owned();
    let ok = |json: Result<String, String>| match json {
        Ok(json) => Response {
            status: STATUS_OK,
            json,
            wasm: Vec::new(),
        },
        Err(reason) => refused(&reason),
    };
    match goal {
        0 => compile(session, files, &entry, Goal::Run),
        1 => compile(session, files, &entry, Goal::Check),
        2 => compile(session, files, &entry, Goal::Test),
        4 => repl_build(session.repl_start(files)),
        5 => {
            let text = r.str();
            let res = if r.u8() == 0 {
                session.repl_input(text)
            } else {
                session.repl_input_as(r.u32(), text)
            };
            repl_build(res)
        }
        6 => {
            let input = r.u32();
            let outcome = match r.u8() {
                0 => ReplOutcome::Joined,
                1 => ReplOutcome::Dropped,
                _ => ReplOutcome::Failed,
            };
            match session.repl_outcome(input, outcome) {
                Ok(()) => Response {
                    status: STATUS_OK,
                    json: format!(
                        "{{\"diagnostics\":[],\"input\":{input},\"outcome\":\"{}\"}}",
                        match outcome {
                            ReplOutcome::Joined => "joined",
                            ReplOutcome::Dropped => "dropped",
                            ReplOutcome::Failed => "failed",
                        }
                    ),
                    wasm: Vec::new(),
                },
                Err(ReplError(reason)) => refused(&reason),
            }
        }
        7 => {
            let text = r.str();
            let number = r.u32();
            repl_build(session.repl_rebuild_input_as(number, text))
        }
        8 | 9 => {
            let placed = (r.u8() != 0).then(|| (r.u32(), r.str()));
            if goal == 8 {
                ok(session.hover_at(&files, &entry, placed))
            } else {
                ok(session.complete_at(&files, &entry, placed))
            }
        }
        10 => ok(session.resolve([r.u32(), r.u32()])),
        11 => match files.iter().find(|(path, _)| *path == entry) {
            Some((path, text)) => {
                let diagnostics = crate::parse(path, text);
                let mut w = Writer::default();
                w.u8(OP_COMPILE_JSON);
                w.u8(0);
                write_diagnostics(&mut w, &diagnostics);
                encode_response(status(&diagnostics), w.bytes, Vec::new())
            }
            None => refused("the entry is none of the files"),
        },
        _ => refused("unknown goal byte"),
    }
}

fn refused(reason: &str) -> Response {
    Response {
        status: STATUS_MALFORMED,
        json: format!("{{\"error\":{}}}", quote(reason)),
        wasm: Vec::new(),
    }
}

fn compile(
    session: &mut Session,
    files: Vec<(String, String)>,
    entry: &str,
    goal: Goal,
) -> Response {
    let result = session.compile(files, entry, goal);
    let wasm: Vec<u8> = result
        .programs
        .iter()
        .filter_map(|p| p.wasm.as_deref())
        .flatten()
        .copied()
        .collect();
    let mut w = Writer::default();
    w.u8(OP_COMPILE_JSON);
    w.u8(u8::from(goal == Goal::Test));
    write_diagnostics(&mut w, &result.diagnostics);
    if goal == Goal::Test {
        write_test_result(&mut w, &result);
    }
    encode_response(status(&result.diagnostics), w.bytes, wasm)
}

fn repl_build(result: Result<ReplBuild, ReplError>) -> Response {
    match result {
        Ok(build) => {
            let mut w = Writer::default();
            w.u8(OP_REPL_JSON);
            w.u32(build.input);
            write_diagnostics(&mut w, &build.diagnostics);
            encode_response(
                status(&build.diagnostics),
                w.bytes,
                build.wasm.unwrap_or_default(),
            )
        }
        Err(ReplError(reason)) => refused(&reason),
    }
}

fn encode_response(status: u32, job: Vec<u8>, wasm: Vec<u8>) -> Response {
    match crate::stage::editor(job, &mut |_| Vec::new())
        .and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()))
    {
        Ok(json) => Response { status, json, wasm },
        Err(why) => refused(&why),
    }
}

fn status(diagnostics: &[Diag]) -> u32 {
    if diagnostics.iter().any(Diag::is_error) {
        STATUS_ERRORS
    } else {
        STATUS_OK
    }
}

fn write_opt_str(w: &mut Writer, value: Option<&str>) {
    match value {
        Some(s) => {
            w.u8(1);
            w.str(s);
        }
        None => w.u8(0),
    }
}

fn write_opt_usize(w: &mut Writer, value: Option<usize>) {
    match value {
        Some(n) => {
            w.u8(1);
            w.u32(u32::try_from(n).unwrap_or(u32::MAX));
        }
        None => w.u8(0),
    }
}

fn write_diagnostics(w: &mut Writer, diagnostics: &[Diag]) {
    w.len_of(diagnostics);
    for d in diagnostics {
        write_opt_str(w, d.file.as_deref());
        write_opt_str(w, d.code.as_ref().map(hd_base::diag::Code::as_str));
        w.str(d.severity_word());
        w.str(&d.message);
        write_opt_usize(w, d.line);
        write_opt_usize(w, d.column);
        write_opt_usize(w, d.end_line);
        write_opt_usize(w, d.end_column);
    }
}

fn write_test_result(w: &mut Writer, result: &CompileResult) {
    w.len_of(&result.programs);
    for p in &result.programs {
        write_opt_str(w, p.file.as_deref());
        w.u32(u32::try_from(p.wasm.as_ref().map_or(0, Vec::len)).unwrap_or(u32::MAX));
    }
    w.len_of(&result.tests);
    for (program, t) in &result.tests {
        w.u32(u32::try_from(*program).unwrap_or(u32::MAX));
        w.str(&t.name);
        w.str(&t.file);
        w.u32(t.line);
        w.str(&t.kind);
        write_opt_str(w, t.ignore.as_deref());
        write_opt_str(w, t.expect_panic.as_deref());
        match t.base_seed(None) {
            Some(seed) => {
                w.u8(1);
                w.u64(seed.cast_unsigned());
            }
            None => w.u8(0),
        }
        match t.run {
            Some((i, j)) => {
                w.u8(1);
                w.u32(i);
                w.u32(j);
            }
            None => w.u8(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leb(out: &mut Vec<u8>, n: usize) {
        hd_base::leb::put(out, n as u64);
    }

    fn string(out: &mut Vec<u8>, s: &str) {
        leb(out, s.len());
        out.extend_from_slice(s.as_bytes());
    }

    fn request(files: &[(&str, &str)], entry: &str, goal: u8) -> Vec<u8> {
        let mut out = Vec::new();
        leb(&mut out, files.len());
        for (path, text) in files {
            string(&mut out, path);
            string(&mut out, text);
        }
        string(&mut out, entry);
        out.push(goal);
        out
    }

    fn repl_input(text: &str) -> Vec<u8> {
        let mut out = request(&[], "", 5);
        string(&mut out, text);
        out
    }

    fn repl_outcome(input: usize, outcome: u8) -> Vec<u8> {
        let mut out = request(&[], "", 6);
        leb(&mut out, input);
        out.push(outcome);
        out
    }

    #[test]
    fn a_parse_answers_only_what_the_parser_reports() {
        crate::stage::edit_with(hd_stages::testing::editor);
        hd_stages::testing::install_lexer();
        let mut session = Session::new(crate::std_fixture::std().clone());
        let mut ask = |text: &str, goal: u8| {
            let r = respond(
                &mut session,
                &request(&[("src/main.hd", text)], "src/main.hd", goal),
            );
            assert!(r.wasm.is_empty());
            (r.status, r.json)
        };
        let unclosed = include_str!("../tests/all/inputs/unclosed.hd");
        let parsed = ask(unclosed, 11);
        assert_eq!(parsed.0, STATUS_ERRORS);
        assert!(parsed.1.contains("\"code\":\"unclosed-delimiter\""));
        assert_eq!(parsed, ask(unclosed, 1));
        let unknown = include_str!("../tests/all/inputs/unknown_name.hd");
        assert_eq!(ask(unknown, 1).0, STATUS_ERRORS);
        assert_eq!(
            ask(unknown, 11),
            (STATUS_OK, "{\"diagnostics\":[]}".to_owned())
        );
        let absent = respond(&mut session, &request(&[("a.hd", "")], "b.hd", 11));
        assert_eq!(absent.status, STATUS_MALFORMED);
    }

    #[test]
    fn hover_completion_and_resolve_answer_json() {
        crate::stage::edit_with(hd_stages::testing::editor);
        let main = include_str!("../tests/all/inputs/lsp_hover.hd");
        let mut session = Session::new(crate::std_fixture::std().clone());
        let at = |goal: u8, line: usize, character: usize| {
            let mut bytes = request(&[("src/main.hd", main)], "src/main.hd", goal);
            leb(&mut bytes, line);
            leb(&mut bytes, character);
            bytes
        };
        let h = respond(&mut session, &at(8, 5, 12));
        assert_eq!(h.status, STATUS_OK, "{}", h.json);
        assert!(
            h.json
                .starts_with("{\"hover\":\"```hd\\nfn area(side: i64) -> i64"),
            "{}",
            h.json
        );
        assert_eq!(respond(&mut session, &at(8, 3, 0)).json, "{\"hover\":null}");
        let mut cut = at(8, 5, 12);
        cut.pop();
        assert_eq!(respond(&mut session, &cut).status, STATUS_MALFORMED);

        let c = respond(&mut session, &at(9, 5, 14));
        assert_eq!(c.status, STATUS_OK, "{}", c.json);
        let lead = "{\"label\":\"area\",\"kind\":\"item\",\"detail\":null,\"key\":[";
        let pos = c.json.find(lead).expect("area's item") + lead.len();
        let key: Vec<usize> = c.json[pos..c.json[pos..].find(']').unwrap() + pos]
            .split(',')
            .map(|w| w.parse().unwrap())
            .collect();
        let mut resolve = |k: &[usize]| {
            let mut bytes = request(&[], "", 10);
            for &w in k {
                leb(&mut bytes, w);
            }
            respond(&mut session, &bytes)
        };
        let doc = resolve(&key);
        assert_eq!(
            (doc.status, doc.json.as_str()),
            (
                STATUS_OK,
                "{\"documentation\":\"```hd\\nfn area(side: i64) -> i64\\n```\\n\\nThe area of a square.\"}"
            )
        );
        assert_eq!(resolve(&[0; 2]).json, "{\"documentation\":null}");
        assert_eq!(resolve(&key[..1]).status, STATUS_MALFORMED);
    }

    #[test]
    fn compile_diagnostics_and_test_programs_encode() {
        crate::stage::edit_with(hd_stages::testing::editor);
        let mut session = Session::new(crate::std_fixture::std().clone());
        let ok = respond(
            &mut session,
            &request(
                &[(
                    "src/main.hd",
                    "pub fn main() -> void $ Console:\n    println(42)\n",
                )],
                "src/main.hd",
                0,
            ),
        );
        assert_eq!(
            (ok.status, ok.json.as_str()),
            (STATUS_OK, "{\"diagnostics\":[]}")
        );
        assert_eq!(&ok.wasm[..4], b"\0asm");

        let bad = respond(
            &mut session,
            &request(&[("main.hd", "x := \"a\\b\" + 1\n")], "main.hd", 1),
        );
        assert_eq!(bad.status, STATUS_ERRORS);
        assert!(bad.wasm.is_empty());
        assert!(
            bad.json
                .starts_with("{\"diagnostics\":[{\"path\":\"main.hd\",\"code\":\""),
            "{}",
            bad.json
        );

        let lib = "pub fn add(a: i32, b: i32) -> i32:\n    a + b\n\ntests:\n    it(\"adds\"):\n        pass\n";
        let it = "use pkg.{add}\nuse std.testing.assert_equal\n\nit(\"sums\"):\n    assert_equal(add(1, 2), 3, reason=\"sum\")\n";
        let r = respond(
            &mut session,
            &request(
                &[("src/lib.hd", lib), ("tests/sums.hd", it)],
                "src/lib.hd",
                2,
            ),
        );
        assert_eq!(r.status, STATUS_OK, "{}", r.json);
        let sizes: Vec<usize> = r
            .json
            .split("\"size\":")
            .skip(1)
            .map(|rest| rest[..rest.find('}').unwrap()].parse().unwrap())
            .collect();
        assert_eq!(sizes.len(), 2, "{}", r.json);
        assert_eq!(sizes.iter().sum::<usize>(), r.wasm.len());
        assert_eq!(&r.wasm[sizes[0]..sizes[0] + 4], b"\0asm");
    }

    #[test]
    fn a_repl_session_and_malformed_requests_answer_expected_json() {
        crate::stage::edit_with(hd_stages::testing::editor);
        let mut session = Session::new(crate::std_fixture::std().clone());
        let bad = respond(&mut session, &[1]);
        assert_eq!(
            (bad.status, bad.json.as_str()),
            (STATUS_MALFORMED, "{\"error\":\"request ends early\"}")
        );
        let refused = respond(&mut session, &repl_input("1\n"));
        assert_eq!(
            (refused.status, refused.json.as_str()),
            (
                STATUS_MALFORMED,
                "{\"error\":\"no REPL session: start one first\"}"
            )
        );
        assert_eq!(
            respond(&mut session, &request(&[], "", 4)).json,
            "{\"diagnostics\":[],\"input\":0}"
        );
        let input = respond(&mut session, &repl_input("x := 20\n"));
        assert_eq!(
            (input.status, input.json.as_str()),
            (STATUS_OK, "{\"diagnostics\":[],\"input\":1}")
        );
        assert_eq!(&input.wasm[..4], b"\0asm");
        assert_eq!(
            respond(&mut session, &repl_input("1\n")).json,
            "{\"error\":\"input 1 has no outcome yet\"}"
        );
        assert_eq!(
            respond(&mut session, &repl_outcome(1, 1)).json,
            "{\"diagnostics\":[],\"input\":1,\"outcome\":\"dropped\"}"
        );
        let mut numbered = repl_input("y\n");
        leb(&mut numbered, 7);
        let seven = respond(&mut session, &numbered);
        assert_eq!(seven.status, STATUS_ERRORS);
        assert!(seven.json.ends_with("\"input\":7}"), "{}", seven.json);
    }
}
