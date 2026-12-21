//! The body verifier the link runs between cleanup phases in a debug or
//! checked build (`hd_wasm::verify`): a body that keeps its stack and
//! names only its own locals passes; a stack it does not keep, an
//! emission marker, an unknown local and, once tail calls are lowered, a
//! marked call whose results are not its caller's are refused, each at
//! its instruction.

use hd_opt::steps::phases::prop::{FINAL, MARKERS_EXPANDED, WIDE_LOWERED};
use hd_wasm::testing::module::{Ins, Module, Site, SymId, Val};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::verify::body;
use wasm_encoder::BlockType;

/// A function of one `i32` parameter and `results`, holding `code`,
/// which has no closing `end`, as no `Func` body does.
fn check(results: Vec<Val>, code: Vec<Ins>, props: u8) -> Result<(), String> {
    let m = Module::default();
    let mut f = m.func("f", vec![Val::I32], results);
    f.body = code;
    // Callee 0 takes one value and gives one; any other is unknown.
    body(&f, props, &|s| (s == SymId(0)).then_some((1, 1)))
}

#[test]
fn a_body_that_keeps_its_stack_passes() {
    let code = vec![
        Ins::Op(I::Block(BlockType::Result(wasm_encoder::ValType::I32))),
        Ins::Op(I::LocalGet(0)),
        Ins::Op(I::LocalGet(0)),
        Ins::Op(I::BrIf(0)),
        Ins::Call(SymId(0), Site::at(None)),
        Ins::Op(I::End),
    ];
    assert_eq!(check(vec![Val::I32], code, MARKERS_EXPANDED), Ok(()));
}

#[test]
fn code_after_a_branch_is_polymorphic() {
    // `return` leaves the stack polymorphic: the `i32.add` that follows
    // pops values the frame does not hold, as Wasm validation allows.
    let code = vec![
        Ins::Op(I::LocalGet(0)),
        Ins::Op(I::Return),
        Ins::Op(I::I32Add),
    ];
    assert_eq!(check(vec![Val::I32], code, MARKERS_EXPANDED), Ok(()));
}

#[test]
fn an_unbalanced_body_is_refused_at_its_end() {
    let code = vec![Ins::Op(I::LocalGet(0))];
    let e = check(vec![], code, MARKERS_EXPANDED).unwrap_err();
    assert!(e.contains("the body ends with 1 values, not 0"), "{e}");
}

#[test]
fn a_pop_of_an_empty_stack_is_refused() {
    let code = vec![Ins::Op(I::Drop)];
    let e = check(vec![], code, MARKERS_EXPANDED).unwrap_err();
    assert!(e.contains("at 0"), "{e}");
}

#[test]
fn an_emission_marker_is_refused() {
    for marker in [Ins::LoadAll, Ins::SpillBase] {
        let e = check(vec![], vec![marker], MARKERS_EXPANDED).unwrap_err();
        assert!(e.contains("at 0"), "{e}");
    }
}

#[test]
fn a_local_the_function_lacks_is_refused() {
    let code = vec![Ins::Op(I::LocalGet(1)), Ins::Op(I::Drop)];
    let e = check(vec![], code, MARKERS_EXPANDED).unwrap_err();
    assert!(e.contains("at 0"), "{e}");
}

#[test]
fn an_unknown_callee_leaves_the_rest_unchecked() {
    // Callee 7's arity is unknown: the frame turns polymorphic.
    let code = vec![Ins::Call(SymId(7), Site::at(None))];
    assert_eq!(check(vec![Val::I32], code, MARKERS_EXPANDED), Ok(()));
}

#[test]
fn a_marked_call_is_a_return_call_once_final() {
    // Once tail calls are lowered, a marked call encodes as
    // `return_call`: its callee's results must be the function's. Callee
    // 0 gives one value; this function gives none.
    let tail = Site {
        tail: true,
        ..Site::at(None)
    };
    let code = vec![
        Ins::Op(I::LocalGet(0)),
        Ins::Call(SymId(0), tail),
        Ins::Op(I::Drop),
    ];
    let before = MARKERS_EXPANDED | WIDE_LOWERED;
    assert_eq!(check(vec![], code.clone(), before), Ok(()));
    let e = check(vec![], code, before | FINAL).unwrap_err();
    assert!(
        e.contains("at 1") && e.contains("a tail call of 1 results"),
        "{e}"
    );
}
