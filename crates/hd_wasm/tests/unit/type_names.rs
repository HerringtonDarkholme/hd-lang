//! Error types are internal metadata, not source-expressible hd types.
use hd_testkit::stages::{Build, Program};
use hd_tir::ir::Body;
use hd_types::TyData;
use hd_wasm::Input;
use std::cell::Cell;

thread_local! {
    static CHECKS: Cell<usize> = const { Cell::new(0) };
}

fn inspect(input: &Input<'_>, _: &str, _: &Body) -> Option<Body> {
    let poison = input.pool.intern_ty(&TyData::Poison);
    let reference = input.pool.intern_ty(&TyData::Ref {
        inner: poison,
        mutable: false,
        counted: false,
    });
    for (ty, expected) in [(poison, "{poison}"), (reference, "&{poison}")] {
        assert_eq!(hd_mono::type_name(input.pool, input.env, ty), expected);
        assert_eq!(
            hd_mono::printed_type_name(input.pool, input.env, ty),
            expected
        );
        assert_eq!(hd_mono::shown_type(input.pool, input.env, ty), expected);
    }
    CHECKS.set(CHECKS.get() + 1);
    None
}

#[test]
fn poison_type_names_remain_readable_inside_compound_types() {
    CHECKS.set(0);
    let program = Program::new(include_str!("../cases/emitter/a-closure-call.hd"))
        .expect("existing checked stage case");
    hd_wasm::testing::emit::with_body_transform(inspect, || {
        assert!(hd_testkit::stages::view("wat", Build::default(), &program).is_some());
    });
    assert!(CHECKS.get() > 0, "the real program metadata was inspected");
}
