use hd_base::diag::{Code, Severity};
use hd_driver::diagnostics::{Diag, decode, encode};

#[test]
fn encoded_diagnostics_decode_equal() {
    let mut warned = Diag::new(Some(Code::named("unknown-name")), Severity::Warning, "w");
    warned.file = Some("src/a.hd".to_owned());
    (
        warned.line,
        warned.column,
        warned.end_line,
        warned.end_column,
    ) = (Some(1), Some(2), Some(3), Some(4));
    warned.more = vec![1, 2, 3];
    let diags = vec![warned, Diag::error(None, "no code")];
    assert_eq!(decode(&encode(&diags)), Some(diags));
    assert_eq!(decode(&[1, 0, 0]), None);
}
