//! Generated work counts for the real diagnostic query, without body checking.
use std::fmt::Write as _;

use hd_check::testing::{CaptureFixQueries, with_checker};
use hd_resolve::{Binding, BindingKind, ModuleScope, Origin, Src};

#[test]
fn capture_fix_index_and_fresh_names_are_linear_and_warm_queries_scan_nothing() {
    with_checker(|checker| {
        let names = checker.cx().names;
        let mut totals = Vec::new();
        for width in [100, 1_000] {
            let mut text = String::new();
            let mut scope = ModuleScope::default();
            // Canonical Fn is occupied; each candidate fresh name is occupied
            // too. Across all declarations, these collisions are visited once.
            for name in
                std::iter::once("Fn".to_owned()).chain((0..width).map(|i| format!("CaptureFn{i}")))
            {
                scope.bind(
                    names.syms.intern(&name),
                    Binding {
                        kind: BindingKind::Item,
                        value: names.item("app.main", &name).raw(),
                    },
                    Origin::Own,
                    0,
                );
            }
            for i in 0..width {
                writeln!(
                    text,
                    "fn apply{i}[CaptureFn{}](seed: CaptureFn{}, callback: fn() -> i32) -> void: pass",
                    width + i,
                    width + i,
                ).unwrap();
            }
            let parsed = hd_syntax::parse(text.as_bytes());
            assert!(parsed.diagnostics.is_empty());
            let source = Src {
                parse: &parsed,
                text: &text,
                file: hd_base::FileId::from_raw(0),
            };
            let functions: Vec<_> = (0..width)
                .map(|i| names.syms.intern(&format!("apply{i}")))
                .collect();
            let ((queries, selected), cold) = hd_check::work::count_scan_work(|| {
                let queries = CaptureFixQueries::new(source, &scope, names);
                let selected: Vec<_> = functions
                    .iter()
                    .map(|&f| queries.parameter_name(f, 1, false).unwrap())
                    .collect();
                (queries, selected)
            });
            assert_eq!(
                selected.iter().collect::<hd_base::HashSet<_>>().len(),
                width,
                "distinct declarations get distinct fresh imports"
            );
            for repeats in [1, 20] {
                let ((), warm) = hd_check::work::count_scan_work(|| {
                    for _ in 0..repeats {
                        for (i, &f) in functions.iter().enumerate() {
                            assert_eq!(queries.parameter_name(f, 1, false), Some(selected[i]));
                        }
                    }
                });
                assert_eq!(warm, 0, "warm queries never rescan source or bindings");
            }
            assert!(cold > 0);
            totals.push(cold);
        }
        assert!(totals[1] <= totals[0] * 10, "{totals:?}");
    });
}

#[test]
fn non_declarations_and_missing_parameters_do_not_direct_an_edit() {
    with_checker(|checker| {
        let names = checker.cx().names;
        let text = include_str!("programs/capture_fixes/non-declarations.hd");
        let parsed = hd_syntax::parse(text.as_bytes());
        assert!(parsed.diagnostics.is_empty());
        let source = Src {
            parse: &parsed,
            text,
            file: hd_base::FileId::from_raw(0),
        };
        let scope = ModuleScope::default();
        let queries = CaptureFixQueries::new(source, &scope, names);
        let valid = names.syms.intern("valid");
        assert_eq!(
            queries.parameter_name(valid, 0, false),
            Some(names.syms.intern("Fn"))
        );
        assert!(queries.parameter_name(valid, 1, false).is_none());
        assert!(
            queries
                .parameter_name(names.syms.intern("missing"), 0, false)
                .is_none()
        );
    });
}
