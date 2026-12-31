//! Wire-format round-trips, malformed-request guards, and counted 100-REPL +
//! 100-page-edit bounded-growth proofs over `page_stage.hd` (`WEB = 0x77`).

use hd_driver::testing::with_host_blob_bytes;
use hd_web::{STATUS_ERRORS, STATUS_MALFORMED, STATUS_OK, Session};

use crate::{
    leb, lsp_at, lsp_resolve, repl_input, repl_input_as, repl_outcome, repl_start, request,
};

#[test]
fn a_parse_answers_only_what_the_parser_reports() {
    let mut session = Session::new(crate::std_fixture::std().clone());
    let ask = |session: &mut Session, text: &str, goal: u8| {
        let r = session.respond(&request(&[("src/main.hd", text)], "src/main.hd", goal));
        assert!(r.wasm.is_empty());
        (r.status, r.json)
    };
    let unclosed = include_str!("inputs/unclosed.hd");
    let parsed = ask(&mut session, unclosed, 11);
    assert_eq!(parsed.0, STATUS_ERRORS);
    assert!(parsed.1.contains("\"code\":\"unclosed-delimiter\""));
    // Parse touches neither std nor store!
    assert_eq!(session.store_bytes(), 0);
    assert_eq!(parsed, ask(&mut session, unclosed, 1));
    let unknown = include_str!("inputs/unknown_name.hd");
    assert_eq!(ask(&mut session, unknown, 1).0, STATUS_ERRORS);
    assert_eq!(
        ask(&mut session, unknown, 11),
        (STATUS_OK, "{\"diagnostics\":[]}".to_owned())
    );
    let absent = session.respond(&request(&[("a.hd", "")], "b.hd", 11));
    assert_eq!(absent.status, STATUS_MALFORMED);
}

#[test]
fn hover_completion_and_resolve_answer_json() {
    let main = include_str!("inputs/lsp_hover.hd");
    let mut session = Session::new(crate::std_fixture::std().clone());
    let at = |goal: u8, line: u32, character: u32| {
        lsp_at(
            &[("src/main.hd", main)],
            "src/main.hd",
            goal,
            line,
            character,
        )
    };
    let h = session.respond(&at(8, 5, 12));
    assert_eq!(h.status, STATUS_OK, "{}", h.json);
    assert!(
        h.json
            .starts_with("{\"hover\":\"```hd\\nfn area(side: i64) -> i64"),
        "{}",
        h.json
    );
    assert_eq!(session.respond(&at(8, 3, 0)).json, "{\"hover\":null}");
    let mut cut = at(8, 5, 12);
    cut.pop();
    assert_eq!(session.respond(&cut).status, STATUS_MALFORMED);

    let c = session.respond(&at(9, 5, 14));
    assert_eq!(c.status, STATUS_OK, "{}", c.json);
    let lead = "{\"label\":\"area\",\"kind\":\"item\",\"detail\":null,\"key\":[";
    let pos = c.json.find(lead).expect("area's item") + lead.len();
    let key: Vec<usize> = c.json[pos..c.json[pos..].find(']').unwrap() + pos]
        .split(',')
        .map(|w| w.parse().unwrap())
        .collect();
    let doc = session.respond(&lsp_resolve(&key));
    assert_eq!(
        (doc.status, doc.json.as_str()),
        (
            STATUS_OK,
            "{\"documentation\":\"```hd\\nfn area(side: i64) -> i64\\n```\\n\\nThe area of a square.\"}"
        )
    );
    assert_eq!(
        session.respond(&lsp_resolve(&[0; 2])).json,
        "{\"documentation\":null}"
    );
    assert_eq!(
        session.respond(&lsp_resolve(&key[..1])).status,
        STATUS_MALFORMED
    );
}

#[test]
fn compile_diagnostics_and_test_programs_encode() {
    let mut session = Session::new(crate::std_fixture::std().clone());
    let ok = session.respond(&request(
        &[(
            "src/main.hd",
            "pub fn main() -> void $ Console:\n    println(42)\n",
        )],
        "src/main.hd",
        0,
    ));
    assert_eq!(
        (ok.status, ok.json.as_str()),
        (STATUS_OK, "{\"diagnostics\":[]}")
    );
    assert_eq!(&ok.wasm[..4], b"\0asm");

    let bad = session.respond(&request(
        &[("main.hd", "x := \"a\\b\" + 1\n")],
        "main.hd",
        1,
    ));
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
    let r = session.respond(&request(
        &[("src/lib.hd", lib), ("tests/sums.hd", it)],
        "src/lib.hd",
        2,
    ));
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
    let mut session = Session::new(crate::std_fixture::std().clone());
    let bad = session.respond(&[1]);
    assert_eq!(
        (bad.status, bad.json.as_str()),
        (STATUS_MALFORMED, "{\"error\":\"request ends early\"}")
    );
    let refused = session.respond(&repl_input("1\n"));
    assert_eq!(
        (refused.status, refused.json.as_str()),
        (
            STATUS_MALFORMED,
            "{\"error\":\"no REPL session: start one first\"}"
        )
    );
    assert_eq!(
        session.respond(&repl_start(&[])).json,
        "{\"diagnostics\":[],\"input\":0}"
    );
    let input = session.respond(&repl_input("x := 20\n"));
    assert_eq!(
        (input.status, input.json.as_str()),
        (STATUS_OK, "{\"diagnostics\":[],\"input\":1}")
    );
    assert_eq!(&input.wasm[..4], b"\0asm");
    assert_eq!(
        session.respond(&repl_input("1\n")).json,
        "{\"error\":\"input 1 has no outcome yet\"}"
    );
    assert_eq!(
        session.respond(&repl_outcome(1, 1)).json,
        "{\"diagnostics\":[],\"input\":1,\"outcome\":\"dropped\"}"
    );
    let mut numbered = repl_input("y\n");
    leb(&mut numbered, 7);
    let seven = session.respond(&numbered);
    assert_eq!(seven.status, STATUS_ERRORS);
    assert!(seven.json.ends_with("\"input\":7}"), "{}", seven.json);
}

/// Counted proof (#3384): 100 edits in the page AND 100 inputs of a REPL leave
/// `BlobArena` with 0 leaked live bytes after every run, and leave `MemoryStore`
/// and kept session state growing strictly with what is kept, never with the
/// number of runs.
#[test]
fn one_hundred_page_edits_and_one_hundred_repl_inputs_grow_only_with_kept_state() {
    // 1. 100 edits in the page (cycling 4 variants): store bytes and peak
    //    `BlobArena` bytes stay identical from edit 10 to edit 100; 0 live
    //    `BlobArena` bytes after every single edit; 0 kept session bytes.
    let mut page = Session::new(crate::std_fixture::std().clone());
    let (mut store_10, mut store_100) = (0usize, 0usize);
    let (mut peak_10, mut peak_100) = (0usize, 0usize);
    for edit in 1..=100usize {
        let variant = edit % 4;
        let main =
            format!("use pkg.helper.val\n\npub fn main() -> void:\n    _ := val() + {variant}\n");
        let helper = format!("pub fn val() -> i32:\n    {}\n", 10 + variant);
        let req = request(
            &[("src/main.hd", &main), ("src/helper.hd", &helper)],
            "src/main.hd",
            1,
        );
        let (resp, live_after, peak) = with_host_blob_bytes(|| page.respond(&req));
        assert_eq!(resp.status, STATUS_OK, "edit {edit}: {}", resp.json);
        assert_eq!(live_after, 0, "leaked BlobArena bytes after edit {edit}");
        assert_eq!(page.kept_state_bytes(), 0);
        if edit == 10 {
            store_10 = page.store_bytes();
            peak_10 = peak;
        } else if edit == 100 {
            store_100 = page.store_bytes();
            peak_100 = peak;
        }
    }
    assert!(store_10 > 0, "store holds warm entries");
    assert_eq!(
        store_100, store_10,
        "page store grew with run count: edit 10 = {store_10} B, edit 100 = {store_100} B"
    );
    assert_eq!(
        peak_100, peak_10,
        "peak BlobArena bytes grew with run count: edit 10 = {peak_10} B, edit 100 = {peak_100} B"
    );

    // 2. 100 REPL inputs (90 dropped + 10 joined, cycling 10 inputs per group):
    //    - 0 live `BlobArena` bytes after EVERY input and outcome;
    //    - `kept_repl_deltas() == 10` (ONLY the 10 joined inputs, NOT 100!);
    //    - `kept_state_bytes()` stays strictly proportional to the 10 kept inputs
    //      (dropping 90 inputs leaves zero stale state or deltas).
    let mut repl = Session::new(crate::std_fixture::std().clone());
    assert_eq!(repl.respond(&repl_start(&[])).status, STATUS_OK);
    let mut joined_count = 0usize;
    let mut kept_after_first_join = 0usize;
    for i in 1..=100u32 {
        let keep = i % 10 == 0;
        let text = if keep {
            format!("k{i} := +{i}\n")
        } else {
            "1 + 2\n".to_owned()
        };
        let (resp, live_after_in, _) =
            with_host_blob_bytes(|| repl.respond(&repl_input_as(i, &text)));
        assert_eq!(resp.status, STATUS_OK, "input {i}: {}", resp.json);
        assert!(!resp.wasm.is_empty());
        assert_eq!(
            live_after_in, 0,
            "leaked BlobArena bytes after REPL input {i}"
        );
        let outcome = u8::from(!keep);
        let (out_resp, live_after_out, _) =
            with_host_blob_bytes(|| repl.respond(&repl_outcome(i, outcome)));
        assert_eq!(out_resp.status, STATUS_OK, "outcome {i}: {}", out_resp.json);
        assert_eq!(
            live_after_out, 0,
            "leaked BlobArena bytes after REPL outcome {i}"
        );
        if keep {
            joined_count += 1;
            if joined_count == 1 {
                kept_after_first_join = repl.kept_state_bytes();
            }
        }
        assert_eq!(
            repl.kept_repl_deltas(),
            joined_count,
            "dropped inputs leaked into repl_deltas at input {i}"
        );
    }
    assert_eq!(joined_count, 10);
    assert_eq!(repl.kept_repl_deltas(), 10);
    // Kept state for 10 joined inputs stays bounded by O(kept) (well under 15x
    // the first joined input, never 100x).
    assert!(
        repl.kept_state_bytes() <= kept_after_first_join * 15,
        "kept_state_bytes ({}) grew beyond O(kept) (first join = {kept_after_first_join})",
        repl.kept_state_bytes()
    );
}
