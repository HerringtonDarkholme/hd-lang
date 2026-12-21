//! One forward scan answers where each operand starts and which
//! instruction pushed each value (#3302).
use hd_wasm::testing::module::{Ins, Symbols};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::opt::operands::{Producers, Source, Starts};
use wasm_encoder::{BlockType, ValType};

fn index(ops: &[I]) -> (Vec<Ins>, Starts, Producers) {
    let body: Vec<Ins> = ops.iter().map(|&op| Ins::Op(op)).collect();
    let symbols = Symbols::default();
    let arity = symbols.call_arities(&[]);
    let starts = Starts::new(&body, &arity, &symbols);
    let producers = Producers::new(&body, &arity, &symbols);
    (body, starts, producers)
}

/// A nested block is one instruction of its run: an `if` pops its test
/// and pushes its result, so the operand it gives starts at the test.
/// A start further back than the bound is no start.
#[test]
fn an_operand_starts_where_its_run_pushes_it() {
    let (_, ops, _) = index(&[
        I::LocalGet(0),
        I::LocalGet(1),
        I::If(BlockType::Result(ValType::I32)),
        I::I32Const(1),
        I::Else,
        I::I32Const(2),
        I::End,
        I::I32Add,
        I::Drop,
    ]);
    assert_eq!(ops.start(7, 128), Some(1));
    assert_eq!(ops.start(7, 5), None);
    assert_eq!(ops.start(8, 128), Some(0));
    // The arm's own run starts after the `else`.
    assert_eq!(ops.start(6, 128), Some(5));
    assert_eq!(ops.start(0, 128), None);
}

/// A run that takes a value from below where it began never leaves the
/// stack level, nor does one across a nested block, but a panic guard
/// is straight line.
#[test]
fn a_stretch_is_level_across_a_panic_guard_only() {
    let guard = [
        I::LocalGet(0),
        I::I32Eqz,
        I::If(BlockType::Empty),
        I::Unreachable,
        I::End,
    ];
    let mut body = vec![I::I32Const(7), I::LocalSet(1)];
    body.extend(guard);
    body.push(I::LocalGet(1));
    let (_, ops, _) = index(&body);
    assert_eq!(ops.level(1, 7, 128), Some(true));
    assert_eq!(ops.level(1, 7, 5), None);
    body[4] = I::Block(BlockType::Empty);
    body.remove(3);
    body.insert(3, I::Drop);
    let (_, ops, _) = index(&body);
    assert_eq!(ops.level(1, 7, 128), None);
    let (_, ops, _) = index(&[I::I32Const(7), I::LocalSet(1), I::Drop, I::LocalGet(1)]);
    assert_eq!(ops.level(1, 3, 128), Some(false));
}

/// A tee passes its operand's producer on; a scalar `if`'s value is its
/// join; a value from before a block edge has no producer in reach.
#[test]
fn a_value_names_its_producer_through_a_tee() {
    let (body, _, ops) = index(&[
        I::LocalGet(0),
        I::LocalTee(1),
        I::I32Const(3),
        I::I32Add,
        I::LocalSet(2),
        I::LocalGet(0),
        I::If(BlockType::Result(ValType::I32)),
        I::I32Const(1),
        I::Else,
        I::I32Const(2),
        I::End,
        I::LocalSet(3),
    ]);
    assert_eq!(ops.producer(3, 1, 128), Some(Source::At(0, 0)));
    assert_eq!(ops.producer(3, 0, 128), Some(Source::At(2, 0)));
    assert_eq!(ops.producer(4, 0, 128), Some(Source::At(3, 0)));
    assert_eq!(ops.producer(4, 0, 0), None);
    assert_eq!(ops.producer(11, 0, 128), Some(Source::Join(10)));
    assert_eq!(ops.producer(10, 0, 128), Some(Source::At(9, 0)));
    assert_eq!(ops.producer(7, 0, 128), None);
    // The stack after the body's last instruction.
    assert_eq!(ops.producer(body.len(), 0, 128), None);
}
