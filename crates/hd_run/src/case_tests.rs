use super::{CaseRun, PanicInfo, Recorded};

#[test]
fn result_protocol_round_trips_and_only_time_is_ignored() {
    let result = CaseRun {
        test: 7,
        status: 3,
        trapped: true,
        stdout: "hi\n\"\\\u{0}é".into(),
        stderr: "panic".into(),
        us: 123,
        row: Some((1, 2)),
        input: Some("x".into()),
        failure: Some("state left by an earlier case".into()),
        panic: Some(PanicInfo {
            category: "explicit-panic".into(),
            message: "a\npanic: integer-overflow: \"b\"".into(),
        }),
        frames: vec![(4, 120), (9, 77)],
        snapshots: vec![Recorded {
            text: "a\tb\n\"".into(),
        }],
        notice: Some("a notice".into()),
        overruns: Some("1 case dropped past the draw limits".into()),
        skipped: Some("runtime reason".into()),
        shrink: Some("attempts 1".into()),
    };
    assert_eq!(
        CaseRun::from_json_line(&result.to_json_line()).expect("round trip"),
        result
    );
    let mut different = result.clone();
    different.us += 1;
    different.frames.clear();
    assert!(result.equivalent(&different));
    different.input = None;
    assert!(!result.equivalent(&different));
    let mut different = result.clone();
    different.overruns = None;
    assert!(!result.equivalent(&different));
    let mut different = result.clone();
    different.panic = None;
    assert!(!result.equivalent(&different));
    let empty = CaseRun {
        test: 2,
        row: Some((0, 0)),
        ..CaseRun::default()
    };
    assert_eq!(
        CaseRun::from_json_line(&empty.to_json_line()).expect("empty table"),
        empty
    );
    assert_eq!(empty.to_json_line(), "{\"test\":2,\"row\":0,\"rows\":0}");
}

#[test]
fn malformed_result_lines_are_errors_not_fallbacks() {
    for line in [
        "not JSON",
        "[]",
        "{}",
        "{\"test\":-1}",
        "{\"test\":0,\"row\":0}",
        "{\"test\":0,\"row\":2,\"rows\":2}",
        "{\"test\":0,\"status\":0,\"trapped\":false,\"stdout\":0,\"stderr\":\"\",\"us\":0}",
    ] {
        assert!(CaseRun::from_json_line(line).is_err(), "{line}");
    }
}

#[test]
fn reads_a_case_line() {
    let r = CaseRun::from_json_line(
        r#"{"test":2,"status":3,"trapped":true,"stdout":"a\"b\n","stderr":"xé😀","us":15}"#,
    )
    .expect("parses");
    assert_eq!(r.test, 2);
    assert_eq!(r.status, 3);
    assert!(r.trapped);
    assert_eq!(r.stdout, "a\"b\n");
    assert_eq!(r.stderr, "x\u{e9}\u{1f600}");
    assert_eq!(r.us, 15);
    assert!(r.last());
    let row = CaseRun::from_json_line(
        r#"{"test":2,"row":1,"rows":3,"status":0,"trapped":false,"stdout":"","stderr":"","us":1}"#,
    )
    .expect("parses");
    assert_eq!(row.row, Some((1, 3)));
    assert!(!row.last());
    let failed = CaseRun::from_json_line(
        r#"{"test":4,"status":3,"trapped":true,"stdout":"","stderr":"","us":1,"input":"Point { x: 50 }"}"#,
    )
    .expect("parses");
    assert_eq!(failed.input.as_deref(), Some("Point { x: 50 }"));
    let empty = CaseRun::from_json_line(r#"{"test":2,"row":0,"rows":0}"#).expect("parses");
    assert!(empty.last());
    let trapped = CaseRun::from_json_line(
        r#"{"test":1,"status":3,"trapped":true,"stdout":"","stderr":"","us":1,"frames":[[12,4096],[7,300]]}"#,
    )
    .expect("parses");
    assert_eq!(trapped.frames, [(12, 4096), (7, 300)]);
    assert_eq!(trapped.us, 1);
    assert_eq!(trapped.panic, None);
    let panicked = CaseRun::from_json_line(
        r#"{"test":1,"status":3,"trapped":true,"stdout":"","stderr":"panic: explicit-panic: x\npanic: integer-overflow: y\n","us":1,"category":"explicit-panic","message":"x\npanic: integer-overflow: y"}"#,
    )
    .expect("parses");
    let panic = panicked.panic.expect("a panic");
    assert_eq!(panic.category, "explicit-panic");
    assert_eq!(panic.message, "x\npanic: integer-overflow: y");
}
