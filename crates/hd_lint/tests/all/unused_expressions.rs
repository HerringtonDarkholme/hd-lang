use super::checked;
use hd_cache::MemoryStore;
use hd_diag::Code;
use hd_driver::Executor;
use hd_lint::Policy;
use hd_sched::SerialOrder;

const CASES: &[(&str, &str, usize)] = &[
    (
        "polynomial",
        include_str!("../../../../spec/conformance/cli/lint-unused-expression/src/main.hd"),
        1,
    ),
    (
        "forms",
        include_str!("../../../../spec/conformance/cli/lint-unused-expression-forms/src/main.hd"),
        4,
    ),
    (
        "i64",
        include_str!("../../../../spec/conformance/cli/lint-unused-expression-i64/src/main.hd"),
        1,
    ),
    (
        "nested call",
        include_str!(
            "../../../../spec/conformance/cli/lint-unused-expression-nested-call/src/main.hd"
        ),
        0,
    ),
    (
        "user Add",
        include_str!(
            "../../../../spec/conformance/cli/lint-unused-expression-user-add/src/main.hd"
        ),
        0,
    ),
    (
        "exclusions",
        include_str!("../../../../spec/conformance/cli/lint-unused-expression-quiet/src/main.hd"),
        0,
    ),
];

#[test]
fn effect_free_statements_preserve_check_and_warm_analysis_boundaries() {
    for &(name, source, expected) in CASES {
        for executor in [Executor::Serial(SerialOrder::Priority), Executor::Pool(2)] {
            let store = MemoryStore::default();
            let normal = checked(source, &store, false, executor);
            assert!(normal.diags.is_empty(), "{name}: {}", normal.render());
            assert!(normal.analysis_diags.is_empty());
            for _ in 0..2 {
                let lint = checked(source, &store, true, executor);
                assert!(!lint.diags.has_errors(), "{name}: {}", lint.render());
                let findings = Policy::default().apply(&lint.analysis_diags);
                assert_eq!(
                    findings.code,
                    vec![Code::UnusedExpression; expected],
                    "{name}: {}",
                    findings.render_json()
                );
                if name == "polynomial" {
                    let span = findings.primary[0];
                    assert_eq!(&source[span.lo as usize..span.hi as usize], "+ 5.0");
                    assert!(
                        findings
                            .get_text(findings.message[0])
                            .contains("wrap a continued expression in parentheses")
                    );
                    assert!(findings.fix_title.is_empty());
                }
            }
            let normal = checked(source, &store, false, executor);
            assert!(normal.analysis_diags.is_empty());
            assert!(normal.counters.modules_checked.is_empty());
        }
    }
}
