use super::{CaseRun, PanicInfo, Recorded};

#[test]
fn a_result_is_written_whole_and_only_time_is_ignored() {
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
        result.to_json_line(),
        r#"{"test":7,"status":3,"trapped":true,"stdout":"hi\n\"\\\u0000é","stderr":"panic","us":123,"row":1,"rows":2,"category":"explicit-panic","message":"a\npanic: integer-overflow: \"b\"","failure":"state left by an earlier case","input":"x","notice":"a notice","overruns":"1 case dropped past the draw limits","shrink":"attempts 1","skipped":"runtime reason","frames":[[4,120],[9,77]],"updates":"\"a\\tb\\n\\\"\""}"#
    );
    assert!(result.last());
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
    assert!(empty.last());
    assert_eq!(empty.to_json_line(), "{\"test\":2,\"row\":0,\"rows\":0}");
}
