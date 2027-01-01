//! Each instruction that the translator knows, against Node: one module of a
//! function for each, which reads its operands from the heap and writes its
//! result there, is run by both on the same operands.
//!
//! Prior art: Wasmtime's `differential` fuzz targets compare single
//! instructions between engines the same way.

use std::path::Path;
use std::process::Command;

use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, ElementSection, Elements, ExportKind,
    ExportSection, Function, FunctionSection, GlobalSection, GlobalType, Instruction, MemArg,
    MemorySection, MemoryType, Module, RefType, TableSection, TableType, TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Body = Vec<Instruction<'static>>;

/// Where a case finds its operands, 16 bytes each, and leaves its result.
const OPERANDS: u64 = 1024;
const RESULT: u64 = 1024 + 48;

const fn at(offset: u64, memory_index: u32) -> MemArg {
    MemArg {
        offset,
        align: 0,
        memory_index,
    }
}

fn load(ty: ValType, offset: u64) -> Instruction<'static> {
    let at = at(offset, 0);
    match ty {
        ValType::I32 => Instruction::I32Load(at),
        ValType::I64 => Instruction::I64Load(at),
        ValType::F32 => Instruction::F32Load(at),
        ValType::F64 => Instruction::F64Load(at),
        _ => Instruction::V128Load(at),
    }
}

/// The result on the stack, of type `ty`, to the heap. The address is below
/// the value, so it goes first (`function`).
fn store(ty: ValType, offset: u64) -> Instruction<'static> {
    let at = at(offset, 0);
    match ty {
        ValType::I32 => Instruction::I32Store(at),
        ValType::I64 => Instruction::I64Store(at),
        ValType::F32 => Instruction::F32Store(at),
        ValType::F64 => Instruction::F64Store(at),
        _ => Instruction::V128Store(at),
    }
}

/// A case that runs `instruction` on operands of `types`.
fn one(types: &[ValType], instruction: Instruction<'static>, result: ValType) -> Body {
    let mut body = vec![Instruction::I32Const(0)];
    for (index, ty) in types.iter().enumerate() {
        body.push(Instruction::I32Const(0));
        body.push(load(*ty, OPERANDS + 16 * index as u64));
    }
    body.extend([instruction, store(result, RESULT)]);
    body
}

/// The cases by name: a result that is a float is compared as one.
fn cases() -> Vec<(String, Body, Option<ValType>)> {
    use Instruction as I;
    use ValType::{F32, F64, I32, I64, V128};
    let mut out = Vec::new();
    let mut add = |types: &[ValType], result: ValType, list: Vec<Instruction<'static>>| {
        for instruction in list {
            let name = format!("{instruction:?}");
            let float = matches!(result, F32 | F64).then_some(result);
            let mut unused = one(types, instruction.clone(), result);
            unused.truncate(unused.len() - 1);
            unused.extend([I::Drop, I::Drop]);
            out.push((format!("{name}, unused"), unused, None));
            out.push((name, one(types, instruction, result), float));
        }
    };
    add(
        &[I32, I32],
        I32,
        vec![
            I::I32Add,
            I::I32Sub,
            I::I32Mul,
            I::I32And,
            I::I32Or,
            I::I32Xor,
            I::I32DivU,
            I::I32RemU,
            I::I32DivS,
            I::I32RemS,
            I::I32Shl,
            I::I32ShrU,
            I::I32ShrS,
            I::I32Rotl,
            I::I32Rotr,
            I::I32Eq,
            I::I32Ne,
            I::I32LtU,
            I::I32LeU,
            I::I32GtU,
            I::I32GeU,
            I::I32LtS,
            I::I32LeS,
            I::I32GtS,
            I::I32GeS,
        ],
    );
    add(
        &[I64, I64],
        I64,
        vec![
            I::I64Add,
            I::I64Sub,
            I::I64Mul,
            I::I64And,
            I::I64Or,
            I::I64Xor,
            I::I64DivU,
            I::I64RemU,
            I::I64DivS,
            I::I64RemS,
            I::I64Shl,
            I::I64ShrU,
            I::I64ShrS,
            I::I64Rotl,
            I::I64Rotr,
        ],
    );
    add(
        &[I64, I64],
        I32,
        vec![
            I::I64Eq,
            I::I64Ne,
            I::I64LtU,
            I::I64LeU,
            I::I64GtU,
            I::I64GeU,
            I::I64LtS,
            I::I64LeS,
            I::I64GtS,
            I::I64GeS,
        ],
    );
    add(
        &[I32],
        I32,
        vec![
            I::I32Eqz,
            I::I32Clz,
            I::I32Ctz,
            I::I32Popcnt,
            I::I32Extend8S,
            I::I32Extend16S,
        ],
    );
    add(
        &[I64],
        I64,
        vec![
            I::I64Clz,
            I::I64Ctz,
            I::I64Popcnt,
            I::I64Extend8S,
            I::I64Extend16S,
            I::I64Extend32S,
        ],
    );
    add(&[I64], I32, vec![I::I64Eqz, I::I32WrapI64]);
    add(&[I32], I64, vec![I::I64ExtendI32U, I::I64ExtendI32S]);
    add(
        &[F64, F64],
        F64,
        vec![I::F64Add, I::F64Sub, I::F64Mul, I::F64Div, I::F64Copysign],
    );
    add(
        &[F64, F64],
        I32,
        vec![I::F64Eq, I::F64Ne, I::F64Lt, I::F64Le, I::F64Gt, I::F64Ge],
    );
    add(
        &[F32, F32],
        I32,
        vec![I::F32Eq, I::F32Ne, I::F32Lt, I::F32Le, I::F32Gt, I::F32Ge],
    );
    add(&[F64, F64], F64, vec![I::F64Min, I::F64Max]);
    add(
        &[F32, F32],
        F32,
        vec![
            I::F32Add,
            I::F32Sub,
            I::F32Mul,
            I::F32Div,
            I::F32Min,
            I::F32Max,
            I::F32Copysign,
        ],
    );
    add(
        &[F64],
        F64,
        vec![
            I::F64Abs,
            I::F64Neg,
            I::F64Sqrt,
            I::F64Floor,
            I::F64Ceil,
            I::F64Trunc,
            I::F64Nearest,
        ],
    );
    add(
        &[F32],
        F32,
        vec![
            I::F32Abs,
            I::F32Neg,
            I::F32Sqrt,
            I::F32Floor,
            I::F32Ceil,
            I::F32Trunc,
            I::F32Nearest,
        ],
    );
    add(&[F64], I32, vec![I::I32TruncF64U, I::I32TruncF64S]);
    add(&[F64], I64, vec![I::I64TruncF64U, I::I64TruncF64S]);
    add(
        &[F32],
        I32,
        vec![
            I::I32TruncF32U,
            I::I32TruncF32S,
            I::I32TruncSatF32U,
            I::I32TruncSatF32S,
        ],
    );
    add(
        &[F32],
        I64,
        vec![
            I::I64TruncF32U,
            I::I64TruncF32S,
            I::I64TruncSatF32U,
            I::I64TruncSatF32S,
        ],
    );
    add(
        &[I32],
        F32,
        vec![I::F32ReinterpretI32, I::F32ConvertI32U, I::F32ConvertI32S],
    );
    add(
        &[I64],
        F64,
        vec![I::F64ReinterpretI64, I::F64ConvertI64U, I::F64ConvertI64S],
    );
    add(&[I32], F64, vec![I::F64ConvertI32U, I::F64ConvertI32S]);
    add(&[I64], F32, vec![I::F32ConvertI64U, I::F32ConvertI64S]);
    add(&[F32], F64, vec![I::F64PromoteF32]);
    add(&[F64], F32, vec![I::F32DemoteF64]);
    add(&[F64], I32, vec![I::I32TruncSatF64U, I::I32TruncSatF64S]);
    add(
        &[F64],
        I64,
        vec![I::I64TruncSatF64U, I::I64TruncSatF64S, I::I64ReinterpretF64],
    );
    add(&[F32], I32, vec![I::I32ReinterpretF32]);
    add(
        &[V128, V128],
        V128,
        vec![
            I::I8x16Eq,
            I::I8x16Ne,
            I::I8x16LtU,
            I::I8x16LtS,
            I::I8x16Add,
            I::I8x16Sub,
            I::I8x16SubSatU,
            I::I8x16Swizzle,
            I::I16x8Mul,
            I::I32x4DotI16x8S,
            I::I32x4Eq,
            I::I32x4LeU,
            I::I64x2Add,
            I::I64x2Mul,
            I::I64x2Eq,
            I::V128And,
            I::V128Or,
            I::V128Xor,
            I::I8x16Shuffle([31, 0, 16, 1, 17, 2, 18, 3, 19, 4, 20, 5, 21, 6, 22, 15]),
        ],
    );
    add(
        &[V128, I32],
        V128,
        vec![
            I::I8x16ShrU,
            I::I16x8Shl,
            I::I16x8ShrU,
            I::I32x4ShrU,
            I::I64x2ShrU,
        ],
    );
    add(&[V128, V128, V128], V128, vec![I::V128Bitselect]);
    add(
        &[V128],
        I32,
        vec![
            I::I8x16Bitmask,
            I::I16x8Bitmask,
            I::I32x4Bitmask,
            I::I64x2Bitmask,
            I::I8x16AllTrue,
            I::I32x4AllTrue,
            I::V128AnyTrue,
        ],
    );
    add(
        &[V128],
        I64,
        vec![I::I64x2ExtractLane(0), I::I64x2ExtractLane(1)],
    );
    add(
        &[I32],
        V128,
        vec![I::I8x16Splat, I::I16x8Splat, I::I32x4Splat],
    );
    add(&[I64], V128, vec![I::I64x2Splat]);
    add(&[I64, I64, I32], I64, vec![I::Select]);
    add(
        &[],
        V128,
        vec![I::V128Const(0x0f0e_0d0c_0b0a_0908_8706_0504_0302_01ff)],
    );
    add(
        &[],
        F64,
        vec![
            I::F64Const(f64::NAN.into()),
            I::F64Const((-0.0).into()),
            I::F64Const(0.1.into()),
            I::F64Const(f64::NEG_INFINITY.into()),
            I::F64Const(5e-324.into()),
        ],
    );
    add(
        &[],
        F32,
        vec![I::F32Const(0.1.into()), I::F32Const(f32::INFINITY.into())],
    );
    // The operand's own address, so that the read is of its bytes.
    let from = OPERANDS;
    add(&[], I32, vec![I::MemorySize(0), I::MemorySize(1)]);
    for (result, loads) in [
        (
            I32,
            vec![
                I::I32Load8U(at(from, 0)),
                I::I32Load8S(at(from + 3, 0)),
                I::I32Load16U(at(from + 1, 0)),
                I::I32Load16S(at(from + 2, 0)),
            ],
        ),
        (
            I64,
            vec![
                I::I64Load8U(at(from, 0)),
                I::I64Load8S(at(from + 7, 0)),
                I::I64Load16U(at(from + 1, 0)),
                I::I64Load16S(at(from + 6, 0)),
                I::I64Load32U(at(from + 3, 0)),
                I::I64Load32S(at(from + 4, 0)),
            ],
        ),
    ] {
        for instruction in loads {
            let name = format!("{instruction:?}");
            let zero = I::I32Const(0);
            out.push((
                name,
                vec![zero.clone(), zero, instruction, store(result, RESULT)],
                None,
            ));
        }
    }
    for (ty, narrow) in [
        (I32, I::I32Store8(at(RESULT, 0))),
        (I32, I::I32Store16(at(RESULT, 0))),
        (I64, I::I64Store8(at(RESULT, 0))),
        (I64, I::I64Store16(at(RESULT, 0))),
        (I64, I::I64Store32(at(RESULT, 0))),
    ] {
        let name = format!("{narrow:?}");
        out.push((
            name,
            vec![I::I32Const(0), I::I32Const(0), load(ty, from), narrow],
            None,
        ));
    }
    // Most operands are past the end.
    for load in [
        I::I32Load(at(0, 0)),
        I::I64Load8U(at(7, 0)),
        I::F64Load(at(0, 1)),
        I::V128Load(at(0, 0)),
        I::V128Load8x8S(at(0, 0)),
        I::V128Load32Splat(at(0, 0)),
    ] {
        let name = format!("{load:?}, unused");
        let address = [I::I32Const(0), self::load(I32, OPERANDS)];
        out.push((name, [&address[..], &[load, I::Drop]].concat(), None));
    }
    out.extend(shapes());
    out.extend(shared());
    out.extend(atomics());
    out
}

/// The cases that are more than one instruction on its operands.
fn shapes() -> Vec<(String, Body, Option<ValType>)> {
    use Instruction as I;
    use ValType::{I32, I64};
    let result = || at(RESULT, 0);
    let operand = || load(I32, OPERANDS);
    let value = |n| I::I32Const(n);
    let small = |by| [value(0), operand(), value(by), I::I32And];
    let (from, to) = (
        i32::try_from(OPERANDS).unwrap_or(0),
        i32::try_from(RESULT).unwrap_or(0),
    );
    let mut out: Vec<(&str, Body)> = vec![
        ("unreachable", vec![I::Unreachable]),
        // To the other memory and back, of a length from the operand, and
        // over itself.
        (
            "memory.copy",
            [
                vec![value(8), value(from)],
                small(31).to_vec(),
                vec![
                    I::MemoryCopy {
                        src_mem: 0,
                        dst_mem: 1,
                    },
                    value(to),
                    value(8),
                    value(16),
                    I::MemoryCopy {
                        src_mem: 1,
                        dst_mem: 0,
                    },
                    value(to + 3),
                    value(to),
                    value(9),
                    I::MemoryCopy {
                        src_mem: 0,
                        dst_mem: 0,
                    },
                ],
            ]
            .concat(),
        ),
        (
            "memory.fill",
            [
                vec![value(to), value(0), operand()],
                small(15).to_vec(),
                vec![I::MemoryFill(0)],
            ]
            .concat(),
        ),
        // One page more each time, until the test's limit.
        (
            "memory.grow",
            vec![
                value(0),
                value(1),
                I::MemoryGrow(1),
                I::I32Store(result()),
                value(0),
                I::MemorySize(1),
                I::I32Store(at(RESULT + 4, 0)),
                value(0),
                value(-1),
                I::MemoryGrow(0),
                I::I32Store(at(RESULT + 8, 0)),
            ],
        ),
        // The stack's values that a later write changes keep their own.
        (
            "local.set after a read",
            vec![
                value(0),
                operand(),
                I::LocalSet(0),
                value(0),
                I::LocalGet(0),
                I::LocalGet(0),
                value(7),
                I::I32Add,
                I::LocalTee(0),
                I::I32Mul,
                I::LocalGet(0),
                I::I32Xor,
                I::I32Store(result()),
            ],
        ),
        (
            "global.set after a read",
            vec![
                value(0),
                operand(),
                I::GlobalSet(1),
                value(0),
                I::GlobalGet(1),
                value(5),
                I::GlobalSet(1),
                I::GlobalGet(1),
                I::I32Add,
                I::GlobalGet(0),
                I::I32Add,
                I::I32Store(result()),
            ],
        ),
        (
            "a load before a store",
            vec![
                value(0),
                value(0),
                I::I32Load(result()),
                value(0),
                value(9),
                I::I32Store(result()),
                value(0),
                I::I32Load(result()),
                I::I32Sub,
                I::I32Store(at(RESULT + 4, 0)),
            ],
        ),
    ];
    // Branches with values, out of a loop and through a table.
    let mut branches = vec![value(0), I::Block(BlockType::Result(I64)), I::I64Const(10)];
    branches.extend([
        value(0),
        operand(),
        I::BrIf(0),
        I::Drop,
        I::I64Const(20),
        I::End,
    ]);
    branches.push(I::I64Store(result()));
    out.push(("br_if with a value", branches));
    // The low half of 64 bits decides, not all of them.
    for change in [I::I64And, I::I64Or, I::I64Xor, I::I64Add, I::I64Sub] {
        let low = [
            value(0),
            load(I64, OPERANDS),
            value(0),
            load(I64, OPERANDS + 16),
            change,
        ];
        let mut chosen = vec![value(0), value(3), value(4)];
        chosen.extend(low.clone());
        chosen.extend([I::I32WrapI64, I::Select, I::I32Store(result())]);
        out.push(("select by a low half", chosen));
        let mut branch = low.to_vec();
        branch.extend([I::I32WrapI64, I::If(BlockType::Empty), value(0), value(5)]);
        branch.extend([I::I32Store(result()), I::End]);
        out.push(("if by a low half", branch));
    }
    let mut table = vec![
        value(0),
        I::Block(BlockType::Empty),
        I::Block(BlockType::Empty),
    ];
    table.extend([I::Block(BlockType::Empty), value(0), operand()]);
    table.extend([I::BrTable(vec![0, 2, 1, 0].into(), 1), I::End]);
    table.extend([value(0), value(1), I::I32Store(result()), I::End]);
    table.extend([value(0), value(2), I::I32Store(at(RESULT + 4, 0)), I::End]);
    table.extend([value(3), I::I32Store(at(RESULT + 8, 0))]);
    out.push(("br_table", table));
    let mut looped = vec![value(0), operand(), value(63), I::I32And, I::LocalSet(0)];
    looped.extend([
        I::Loop(BlockType::Empty),
        I::LocalGet(0),
        I::If(BlockType::Empty),
    ]);
    looped.extend([
        I::LocalGet(0),
        value(1),
        I::I32Sub,
        I::LocalSet(0),
        I::LocalGet(1),
    ]);
    looped.extend([
        value(3),
        I::I32Mul,
        I::LocalGet(0),
        I::I32Add,
        I::LocalSet(1),
        I::Br(1),
    ]);
    looped.extend([
        I::End,
        I::End,
        value(0),
        I::LocalGet(1),
        I::I32Store(result()),
    ]);
    out.push(("loop", looped));
    let mut chosen = vec![
        value(0),
        value(0),
        operand(),
        I::If(BlockType::Result(I32)),
        value(3),
    ];
    chosen.extend([I::Else, value(4), I::End, I::I32Store(result())]);
    out.push(("if with a value", chosen));
    // Slot 0 has no function, 1 one of another type, 2 one of this one, 3 and
    // on are the cases, and the operand may be past the end.
    let mut called = vec![value(0), value(0), operand()];
    called.extend([
        I::CallIndirect {
            type_index: PAIR,
            table_index: 0,
        },
        I::I32Add,
    ]);
    called.push(I::I32Store(result()));
    out.push(("call_indirect", called));
    let mut tail = vec![
        value(0),
        value(0),
        operand(),
        I::Call(1),
        I::I32Store(result()),
    ];
    tail.extend([value(0), operand(), I::Call(2), I::Drop]);
    out.push(("return_call", tail));
    out.into_iter()
        .map(|(name, body)| (name.to_owned(), body, None))
        .collect()
}

/// Cases where what one instruction reads is also in a register that another
/// one next to it reads or writes.
fn shared() -> Vec<(String, Body, Option<ValType>)> {
    use Instruction as I;
    use ValType::{I32, I64, V128};
    let zero = || I::I32Const(0);
    let atomic = |align| MemArg {
        align,
        ..at(RESULT + 16, 0)
    };
    let mut out = Vec::new();
    // Bytes of both operands, which are one vector.
    let lanes = [31, 0, 16, 1, 17, 2, 18, 3, 19, 4, 20, 5, 21, 6, 22, 15];
    let twice = [zero(), load(V128, OPERANDS), zero(), load(V128, OPERANDS)];
    let mut shuffle = vec![zero()];
    shuffle.extend(twice);
    shuffle.extend([I::I8x16Shuffle(lanes), store(V128, RESULT)]);
    out.push(("a shuffle of one vector", shuffle));
    // All of a vector that a condition chooses.
    let (one, other) = (0x0f1e_2d3c_4b5a_6978_8796_a5b4_c3d2_e1f0, 7 << 100);
    let chosen = |by: Vec<Instruction<'static>>| {
        let mut body = vec![zero()];
        body.extend(by);
        body.push(store(V128, RESULT));
        body
    };
    let condition = [zero(), load(I32, OPERANDS)];
    let mut by = condition.to_vec();
    by.extend([I::If(BlockType::Result(V128)), I::V128Const(one), I::Else]);
    by.extend([I::V128Const(other), I::End]);
    out.push(("if with a vector", chosen(by)));
    let mut by = vec![I::V128Const(one), I::V128Const(other)];
    by.extend(condition);
    by.push(I::TypedSelect(V128));
    out.push(("select of vectors", chosen(by)));
    // What was there goes to 16 bytes past the result. The value that the
    // exchange expects is it when the first operand is 1, and the new value
    // is made of it by the next instruction.
    for (name, ty, multiply, add, exchange) in [
        (
            "an i32 exchange whose new value is of the expected one",
            I32,
            I::I32Mul,
            I::I32Add,
            I::I32AtomicRmwCmpxchg(atomic(2)),
        ),
        (
            "an i64 exchange whose new value is of the expected one",
            I64,
            I::I64Mul,
            I::I64Add,
            I::I64AtomicRmwCmpxchg(atomic(3)),
        ),
    ] {
        let expected = [
            zero(),
            load(ty, OPERANDS),
            zero(),
            load(ty, OPERANDS + 16),
            multiply,
        ];
        let mut body = vec![zero(), zero(), load(I64, OPERANDS + 16)];
        body.extend([store(I64, RESULT + 16), zero()]);
        body.extend(expected.clone());
        body.extend(expected);
        body.extend([zero(), load(ty, OPERANDS + 32), add, exchange, I::Drop]);
        out.push((name, body));
    }
    // The exchange gives 64 bits where it was told 32.
    let mut wide = vec![zero(), zero(), load(I64, OPERANDS + 16)];
    wide.extend([store(I64, RESULT + 16), zero(), zero()]);
    wide.extend([zero(), I::I64Load32U(at(OPERANDS, 0)), I::I64Const(5)]);
    wide.extend([I::I64AtomicRmwCmpxchg(atomic(3)), I::I32WrapI64]);
    wide.extend([I::I64ExtendI32U, store(I64, RESULT)]);
    out.push(("the low half of an i64 exchange", wide));
    out.into_iter()
        .map(|(name, body)| (name.to_owned(), body, None))
        .collect()
}

/// The atomic operations, on an address that the operand gives: it's not a
/// multiple of the size in most rows, which traps.
fn atomics() -> Vec<(String, Body, Option<ValType>)> {
    use Instruction as I;
    use ValType::{I32, I64};
    let at_log = |make: fn(MemArg) -> Instruction<'static>, align| {
        make(MemArg {
            offset: 0,
            align,
            memory_index: 0,
        })
    };
    macro_rules! each {
        ($ty:expr, $($log:literal: $load:ident $store:ident $($change:ident)*, $exchange:ident;)*) => {
            [$(($ty, at_log(I::$load, $log), at_log(I::$store, $log),
                vec![$(at_log(I::$change, $log)),*], at_log(I::$exchange, $log))),*]
        };
    }
    let words = each!(I32,
        0: I32AtomicLoad8U I32AtomicStore8 I32AtomicRmw8AddU I32AtomicRmw8SubU I32AtomicRmw8AndU
            I32AtomicRmw8OrU I32AtomicRmw8XorU I32AtomicRmw8XchgU, I32AtomicRmw8CmpxchgU;
        1: I32AtomicLoad16U I32AtomicStore16 I32AtomicRmw16AddU I32AtomicRmw16SubU I32AtomicRmw16AndU
            I32AtomicRmw16OrU I32AtomicRmw16XorU I32AtomicRmw16XchgU, I32AtomicRmw16CmpxchgU;
        2: I32AtomicLoad I32AtomicStore I32AtomicRmwAdd I32AtomicRmwSub I32AtomicRmwAnd
            I32AtomicRmwOr I32AtomicRmwXor I32AtomicRmwXchg, I32AtomicRmwCmpxchg;
    );
    let longs = each!(I64,
        0: I64AtomicLoad8U I64AtomicStore8 I64AtomicRmw8AddU I64AtomicRmw8SubU I64AtomicRmw8AndU
            I64AtomicRmw8OrU I64AtomicRmw8XorU I64AtomicRmw8XchgU, I64AtomicRmw8CmpxchgU;
        1: I64AtomicLoad16U I64AtomicStore16 I64AtomicRmw16AddU I64AtomicRmw16SubU I64AtomicRmw16AndU
            I64AtomicRmw16OrU I64AtomicRmw16XorU I64AtomicRmw16XchgU, I64AtomicRmw16CmpxchgU;
        2: I64AtomicLoad32U I64AtomicStore32 I64AtomicRmw32AddU I64AtomicRmw32SubU I64AtomicRmw32AndU
            I64AtomicRmw32OrU I64AtomicRmw32XorU I64AtomicRmw32XchgU, I64AtomicRmw32CmpxchgU;
        3: I64AtomicLoad I64AtomicStore I64AtomicRmwAdd I64AtomicRmwSub I64AtomicRmwAnd
            I64AtomicRmwOr I64AtomicRmwXor I64AtomicRmwXchg, I64AtomicRmwCmpxchg;
    );
    let mut out = Vec::new();
    let mut add = |ty, instruction: Instruction<'static>, takes: u64, gives: bool| {
        // What is there before, the address of the result, and that of the
        // operation, which is up to 15 bytes further.
        let mut body = vec![I::I32Const(0), I::I32Const(0), load(I64, OPERANDS + 16)];
        body.push(store(I64, RESULT + 16));
        body.extend([I::I32Const(0), I::I32Const(0), load(I32, OPERANDS + 32)]);
        let place = i32::try_from(RESULT + 16).unwrap_or(0);
        body.extend([I::I32Const(15), I::I32And, I::I32Const(place), I::I32Or]);
        for index in 0..takes {
            body.extend([
                I::I32Const(0),
                load(ty, OPERANDS + 16 * (index ^ (takes - 1))),
            ]);
        }
        let name = format!("{instruction:?}");
        body.push(instruction);
        if gives {
            let mut unused = body.clone();
            unused.extend([I::Drop, I::Drop]);
            out.push((format!("{name}, unused"), unused, None));
            body.push(store(ty, RESULT));
        } else {
            body.push(I::Drop);
        }
        out.push((name, body, None));
    };
    for (ty, load, store, changes, exchange) in words.into_iter().chain(longs) {
        add(ty, load, 0, true);
        add(ty, store, 1, false);
        for change in changes {
            add(ty, change, 1, true);
        }
        // What it expects is what is there.
        add(ty, exchange, 2, true);
    }
    out
}

/// The types: of a case, of `poll`, and of [`pair`].
const CASE: u32 = 0;
const POLL: u32 = 1;
const PAIR: u32 = 2;

/// Slots of the table before the cases' own.
const BEFORE: u32 = 3;

/// The module: `poll(n)` runs case `n`, through the table.
fn module(cases: &[Body]) -> Result<Vec<u8>> {
    use Instruction as I;
    let mut types = TypeSection::new();
    types.ty().function([], []);
    types.ty().function([ValType::I32], [ValType::I32]);
    types.ty().function([], [ValType::I32, ValType::I32]);
    // `init`, two that call each other in tail position, `pair`, and `poll`.
    let mut functions = FunctionSection::new();
    for ty in [CASE, POLL, POLL, PAIR, POLL] {
        functions.function(ty);
    }
    let mut code = CodeSection::new();
    let mut define = |locals: Vec<(u32, ValType)>, body: &[Instruction<'static>]| {
        let mut function = Function::new(locals);
        for instruction in body {
            function.instruction(instruction);
        }
        function.instruction(&I::End);
        code.function(&function);
    };
    define(vec![], &[]);
    // Past 1,000 the number is the result, and below it the other's of 7 more.
    let tail = |next: &[Instruction<'static>]| {
        let mut body = vec![I::LocalGet(0), I::I32Const(1000), I::I32GtU];
        body.extend([I::If(BlockType::Empty), I::LocalGet(0), I::Return, I::End]);
        body.extend([I::LocalGet(0), I::I32Const(7), I::I32Add]);
        body.extend_from_slice(next);
        body
    };
    let through = I::ReturnCallIndirect {
        type_index: POLL,
        table_index: 0,
    };
    define(vec![], &tail(&[I::ReturnCall(2)]));
    define(vec![], &tail(&[I::I32Const(1), through]));
    define(vec![], &[I::I32Const(40), I::I32Const(2)]);
    let call = I::CallIndirect {
        type_index: CASE,
        table_index: 0,
    };
    let before = I::I32Const(BEFORE.cast_signed());
    define(
        vec![],
        &[I::LocalGet(0), before, I::I32Add, call, I::I32Const(0)],
    );
    for body in cases {
        functions.function(CASE);
        define(vec![(2, ValType::I32)], body);
    }
    let count = u32::try_from(cases.len())?;
    let mut tables = TableSection::new();
    tables.table(TableType {
        element_type: RefType::FUNCREF,
        table64: false,
        minimum: u64::from(BEFORE + count),
        maximum: None,
        shared: false,
    });
    let mut slots = vec![1, 3];
    slots.extend(5..5 + count);
    let mut elements = ElementSection::new();
    elements.active(
        None,
        &ConstExpr::i32_const(1),
        Elements::Functions(slots.into()),
    );
    let mut memories = MemorySection::new();
    let mut exports = ExportSection::new();
    for (index, name) in ["hd.heap", "hd.x"].into_iter().enumerate() {
        memories.memory(MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        exports.export(name, ExportKind::Memory, u32::try_from(index)?);
    }
    exports.export("hd.init", ExportKind::Func, 0);
    exports.export("hd.poll", ExportKind::Func, 4);
    let mut globals = GlobalSection::new();
    for mutable in [false, true] {
        let ty = GlobalType {
            val_type: ValType::I32,
            mutable,
            shared: false,
        };
        globals.global(ty, &ConstExpr::i32_const(11));
    }
    let mut data = DataSection::new();
    data.active(0, &ConstExpr::i32_const(2048), *b"data of the heap");
    let mut out = Module::new();
    out.section(&types)
        .section(&functions)
        .section(&tables)
        .section(&memories);
    out.section(&globals)
        .section(&exports)
        .section(&elements)
        .section(&code)
        .section(&data);
    Ok(out.finish())
}

/// The operands: each value with each other, and a third that both choose.
fn operands() -> Vec<u8> {
    let pairs = |low: u64, high: u64| u128::from(low) | u128::from(high) << 64;
    let values: Vec<u128> = [
        0,
        1,
        2,
        3,
        7,
        31,
        32,
        33,
        64,
        u64::MAX,
        1 << 31,
        1 << 63,
        0x7fff_ffff,
    ]
    .into_iter()
    .chain([
        i64::MAX.cast_unsigned(),
        0x8081_7f01_0080_ff10,
        0xffff_ffff,
        0x1_0000_0000,
    ])
    .map(|low| pairs(low, low.rotate_left(17) ^ 0x55))
    .chain(
        [
            0.0,
            -0.0,
            0.5,
            -1.5,
            1e300,
            -1e10,
            4_294_967_295.5,
            9.3e18,
            1.9e19,
            5e-324,
        ]
        .into_iter()
        .chain([f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e-40])
        .map(|value: f64| pairs(value.to_bits(), 0x55)),
    )
    .chain([0.1f32, -2.5, f32::NAN, f32::INFINITY, -0.0].map(|v| u128::from(v.to_bits())))
    .chain([u128::MAX, 0x1f1e_0d0c_0b0a_0908_8706_0504_0302_0110])
    .chain([0x0101_0101_0101_0101_0101_0101_0101_0101])
    .collect();
    let mut out = Vec::new();
    for (index, a) in values.iter().enumerate() {
        for b in &values {
            for value in [*a, *b, values[(index * 5 + 2) % values.len()]] {
                out.extend(value.to_le_bytes());
            }
        }
    }
    out
}

/// Runs each case on each row of operands, and prints a line for each.
const ON_NODE: &str = r#"
import fs from "node:fs";
const [, , wasm, rows, cases] = process.argv;
const { exports } = new WebAssembly.Instance(new WebAssembly.Module(fs.readFileSync(wasm)));
const operands = fs.readFileSync(rows);
const out = [];
exports["hd.init"]();
for (let n = 0; n < Number(cases); n++) {
  for (let row = 0; row < operands.length; row += 48) {
    const heap = new Uint8Array(exports["hd.heap"].buffer);
    heap.set(operands.subarray(row, row + 48), 1024);
    heap.fill(0, 1072, 1104);
    let end = "";
    try {
      exports["hd.poll"](n);
    } catch (error) {
      if (!(error instanceof WebAssembly.RuntimeError)) throw error;
      end = " trap";
    }
    out.push(Buffer.from(heap.subarray(1072, 1104)).toString("hex") + end);
  }
}
fs.writeFileSync(1, out.join("\n") + "\n");
"#;

/// The same on this engine.
fn on_engine(wasm: &[u8], operands: &[u8], cases: usize) -> Result<Vec<String>> {
    let engine = hd_engine::Engine::default();
    let module = hd_engine::Module::new(&engine, wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &module)?;
    let init = instance.get_typed_func::<(), ()>(&mut store, "hd.init")?;
    init.call(&mut store, ())?;
    let poll = instance.get_typed_func::<i32, i32>(&mut store, "hd.poll")?;
    let heap = instance
        .get_memory(&mut store, "hd.heap")
        .ok_or("no heap")?;
    let mut out = Vec::new();
    for n in 0..i32::try_from(cases)? {
        for row in operands.chunks(48) {
            let bytes = heap.data_mut(&mut store);
            bytes[1024..1072].copy_from_slice(row);
            bytes[1072..1104].fill(0);
            let ran = poll.call(&mut store, n);
            let bytes = &heap.data(&store)[1072..1104];
            let mut line: String = bytes
                .iter()
                .fold(String::new(), |line, byte| line + &format!("{byte:02x}"));
            if let Err(why) = ran {
                assert!(why.is::<hd_engine::Trap>(), "{why}");
                line.push_str(" trap");
            }
            out.push(line);
        }
    }
    Ok(out)
}

fn run(command: &mut Command) -> Result<String> {
    let output = command.output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{command:?}: {}: {error}", output.status).into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// `line` with one NaN for all: Wasm leaves a result's payload open.
fn read(line: &str, float: Option<ValType>) -> &str {
    let bits = |digits: usize| {
        let number = line
            .get(..digits)
            .and_then(|text| u64::from_str_radix(text, 16).ok());
        number.map_or(0, u64::swap_bytes)
    };
    let nan = match float {
        Some(ValType::F64) => f64::from_bits(bits(16)).is_nan(),
        Some(_) => f32::from_bits(u32::try_from(bits(8) >> 32).unwrap_or(0)).is_nan(),
        None => false,
    };
    if nan { "nan" } else { line }
}

/// Checks that `cases` give on Node and here the same for each row of
/// `operands`; `name` is that of a folder for them.
fn compare(name: &str, cases: &[(String, Body, Option<ValType>)], operands: &[u8]) -> Result<()> {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&out)?;
    let bodies: Vec<Body> = cases.iter().map(|case| case.1.clone()).collect();
    let wasm = module(&bodies)?;
    std::fs::write(out.join("cases.wasm"), &wasm)?;
    std::fs::write(out.join("operands"), operands)?;
    std::fs::write(out.join("run.mjs"), ON_NODE)?;
    let (rows, count) = (out.join("operands"), cases.len().to_string());
    let node = run(Command::new(hd_testkit::node::binary())
        .arg(out.join("run.mjs"))
        .arg(out.join("cases.wasm"))
        .args([rows.as_os_str(), count.as_ref()]))?;
    let node: Vec<&str> = node.lines().collect();
    let rust = on_engine(&wasm, operands, cases.len())?;
    let rows = operands.len() / 48;
    assert_eq!(
        (node.len(), rust.len()),
        (rows * cases.len(), rows * cases.len())
    );
    let mut wrong = Vec::new();
    for ((name, _, float), at) in cases.iter().zip((0..).step_by(rows)) {
        let differs = |row: &usize| read(node[at + row], *float) != read(&rust[at + row], *float);
        if let Some(row) = (0..rows).find(differs) {
            let given = &operands[row * 48..][..48];
            wrong.push(format!(
                "{name} of {given:02x?}:\n  Node {}\n  here {}",
                node[at + row],
                rust[at + row]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

#[test]
fn every_instruction_gives_what_node_gives() -> Result<()> {
    compare("instructions", &cases(), &operands())
}

/// `body` with the operands of `row` that `known` has, one bit for each, as
/// constants in place of the reads of them.
fn with_constants(body: &Body, row: &[u8], known: usize) -> Body {
    use Instruction as I;
    let mut out = Body::new();
    for instruction in body {
        let (I::I32Load(from)
        | I::I64Load(from)
        | I::F32Load(from)
        | I::F64Load(from)
        | I::V128Load(from)) = instruction
        else {
            out.push(instruction.clone());
            continue;
        };
        let place = usize::try_from(from.offset.wrapping_sub(OPERANDS)).unwrap_or(usize::MAX);
        let read = matches!(out.last(), Some(I::I32Const(0))) && from.memory_index == 0;
        let bytes = row.get(place..).and_then(<[u8]>::first_chunk::<16>);
        let Some(bytes) =
            bytes.filter(|_| read && place % 16 == 0 && known >> (place / 16) & 1 == 1)
        else {
            out.push(instruction.clone());
            continue;
        };
        let value = u128::from_le_bytes(*bytes);
        // The low bits are the operand.
        #[allow(clippy::cast_possible_truncation)]
        let (word, long) = (value as u32, value as u64);
        out.pop();
        out.push(match instruction {
            I::I32Load(_) => I::I32Const(word.cast_signed()),
            I::I64Load(_) => I::I64Const(long.cast_signed()),
            I::F32Load(_) => I::F32Const(f32::from_bits(word).into()),
            I::F64Load(_) => I::F64Const(f64::from_bits(long).into()),
            _ => I::V128Const(value.cast_signed()),
        });
    }
    out
}

/// Constants meet QBE's folding, its rules for an operand that is known, and
/// the instructions that hold one.
#[test]
fn every_instruction_gives_what_node_gives_for_constants() -> Result<()> {
    let operands = operands();
    let rows: Vec<&[u8]> = operands.chunks(48).collect();
    // Each value first with seven others; `operands` has it with each.
    let values = rows.len().isqrt();
    let chosen =
        (0..values).flat_map(|a| (0..7).map(move |n| a * values + (a * 5 + n * 7) % values));
    let chosen: Vec<usize> = chosen.collect();
    let mut constants = Vec::new();
    for (name, body, float) in cases() {
        let mut seen = std::collections::BTreeSet::new();
        for row in &chosen {
            // Both operands, or one of them.
            for known in [7, 1, 2] {
                let made = with_constants(&body, rows[*row], known);
                let said = format!("{made:?}");
                if said != format!("{body:?}") && seen.insert(said.clone()) {
                    constants.push((format!("{name} in {said}"), made, float));
                }
            }
        }
    }
    // What an operand that is no constant is.
    let given: Vec<u8> = (0..5)
        .flat_map(|n| rows[n * (values * 8 + 3)])
        .copied()
        .collect();
    compare("constants", &constants, &given)
}

#[test]
fn code_counts_the_instructions_it_runs() -> Result<()> {
    use Instruction as I;
    // `poll(0)` goes round as often as the operand says, the same instructions
    // each time.
    let mut body = vec![I::I32Const(0), load(ValType::I32, OPERANDS), I::LocalSet(0)];
    body.extend([I::Block(BlockType::Empty), I::Loop(BlockType::Empty)]);
    body.extend([I::LocalGet(0), I::I32Eqz, I::BrIf(1)]);
    body.extend([I::LocalGet(0), I::I32Const(1), I::I32Sub, I::LocalSet(0)]);
    body.extend([I::Br(0), I::End, I::End]);
    let wasm = module(&[body])?;
    let mut config = hd_engine::Config::new();
    config.consume_fuel(true);
    let engine = hd_engine::Engine::new(&config)?;
    let module = hd_engine::Module::new(&engine, &wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    store.set_fuel(u64::MAX)?;
    let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &module)?;
    let poll = instance.get_typed_func::<i32, i32>(&mut store, "hd.poll")?;
    let heap = instance
        .get_memory(&mut store, "hd.heap")
        .ok_or("no heap")?;
    let mut ran = Vec::new();
    for rounds in [0u8, 1, 101] {
        heap.data_mut(&mut store)[1024] = rounds;
        let before = store.get_fuel()?;
        poll.call(&mut store, 0)?;
        ran.push(before - store.get_fuel()?);
    }
    assert!(ran[0] > 0 && ran[1] > ran[0], "{ran:?}");
    assert_eq!(ran[2] - ran[1], 100 * (ran[1] - ran[0]), "{ran:?}");
    let plain = hd_engine::Store::new(&hd_engine::Engine::default(), ());
    assert!(plain.get_fuel().is_err(), "nothing counts there");
    Ok(())
}
