//! Each instruction that the translator knows, against Node: one module of a
//! function for each, which reads its operands from the heap and writes its
//! result there, is run by both on the same operands.
//!
//! Prior art: Wasmtime's `differential` fuzz targets compare single
//! instructions between engines the same way.

#[path = "../codegen/compile.rs"]
mod compile;
#[path = "../codegen/names.rs"]
mod names;
#[path = "../codegen/translate.rs"]
mod translate;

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
    add(&[F64], F64, vec![I::F64Abs, I::F64Neg]);
    add(&[F32], F32, vec![I::F32Abs]);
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
            I::I8x16GtU,
            I::I8x16GtS,
            I::I8x16LeU,
            I::I8x16LeS,
            I::I8x16GeU,
            I::I8x16GeS,
            I::I16x8Eq,
            I::I16x8Ne,
            I::I16x8LtU,
            I::I16x8LtS,
            I::I16x8GtU,
            I::I16x8GtS,
            I::I16x8LeU,
            I::I16x8LeS,
            I::I16x8GeU,
            I::I16x8GeS,
            I::I32x4Eq,
            I::I32x4Ne,
            I::I32x4LtU,
            I::I32x4LtS,
            I::I32x4GtU,
            I::I32x4GtS,
            I::I32x4LeU,
            I::I32x4LeS,
            I::I32x4GeU,
            I::I32x4GeS,
            I::I64x2Eq,
            I::I64x2Ne,
            I::I64x2LtS,
            I::I64x2GtS,
            I::I64x2LeS,
            I::I64x2GeS,
            I::I8x16Add,
            I::I8x16Sub,
            I::I8x16SubSatU,
            I::I8x16Swizzle,
            I::I16x8Mul,
            I::I32x4DotI16x8S,
            I::I64x2Add,
            I::I64x2Mul,
            I::V128And,
            I::V128Or,
            I::V128Xor,
            I::I8x16AddSatU,
            I::I8x16AddSatS,
            I::I8x16SubSatS,
            I::I8x16MinU,
            I::I8x16MinS,
            I::I8x16MaxU,
            I::I8x16MaxS,
            I::I16x8Add,
            I::I16x8Sub,
            I::I16x8AddSatU,
            I::I16x8AddSatS,
            I::I16x8SubSatU,
            I::I16x8SubSatS,
            I::I16x8MinU,
            I::I16x8MinS,
            I::I16x8MaxU,
            I::I16x8MaxS,
            I::I32x4Add,
            I::I32x4Sub,
            I::I32x4Mul,
            I::I32x4MinU,
            I::I32x4MinS,
            I::I32x4MaxU,
            I::I32x4MaxS,
            I::I64x2Sub,
            I::V128AndNot,
            I::I8x16NarrowI16x8S,
            I::I8x16NarrowI16x8U,
            I::I16x8NarrowI32x4S,
            I::I16x8NarrowI32x4U,
            I::I8x16Shuffle([31, 0, 16, 1, 17, 2, 18, 3, 19, 4, 20, 5, 21, 6, 22, 15]),
        ],
    );
    add(
        &[V128, I32],
        V128,
        vec![
            I::I8x16ShrU,
            I::I8x16Shl,
            I::I8x16ShrS,
            I::I16x8ShrS,
            I::I32x4Shl,
            I::I32x4ShrS,
            I::I64x2Shl,
            I::I64x2ShrS,
            I::I16x8Shl,
            I::I16x8ShrU,
            I::I32x4ShrU,
            I::I64x2ShrU,
        ],
    );
    add(&[V128, V128, V128], V128, vec![I::V128Bitselect]);
    add(
        &[V128],
        V128,
        vec![
            I::I8x16Neg,
            I::I8x16Abs,
            I::I16x8Neg,
            I::I16x8Abs,
            I::I32x4Neg,
            I::I32x4Abs,
            I::I64x2Neg,
            I::I64x2Abs,
            I::V128Not,
            I::I16x8ExtendLowI8x16S,
            I::I16x8ExtendLowI8x16U,
            I::I16x8ExtendHighI8x16S,
            I::I16x8ExtendHighI8x16U,
            I::I16x8ExtAddPairwiseI8x16S,
            I::I16x8ExtAddPairwiseI8x16U,
            I::I32x4ExtendLowI16x8S,
            I::I32x4ExtendLowI16x8U,
            I::I32x4ExtendHighI16x8S,
            I::I32x4ExtendHighI16x8U,
            I::I32x4ExtAddPairwiseI16x8S,
            I::I32x4ExtAddPairwiseI16x8U,
            I::I64x2ExtendLowI32x4S,
            I::I64x2ExtendLowI32x4U,
            I::I64x2ExtendHighI32x4S,
            I::I64x2ExtendHighI32x4U,
        ],
    );
    add(
        &[V128, I32],
        V128,
        vec![
            I::I8x16ReplaceLane(5),
            I::I16x8ReplaceLane(6),
            I::I32x4ReplaceLane(1),
        ],
    );
    add(&[V128, I64], V128, vec![I::I64x2ReplaceLane(1)]);
    add(
        &[V128],
        I32,
        vec![
            I::I8x16Bitmask,
            I::I16x8Bitmask,
            I::I32x4Bitmask,
            I::I64x2Bitmask,
            I::I8x16AllTrue,
            I::I16x8AllTrue,
            I::I64x2AllTrue,
            I::I8x16ExtractLaneU(15),
            I::I8x16ExtractLaneS(3),
            I::I16x8ExtractLaneU(7),
            I::I16x8ExtractLaneS(2),
            I::I32x4AllTrue,
            I::V128AnyTrue,
        ],
    );
    add(
        &[V128],
        I32,
        vec![I::I32x4ExtractLane(0), I::I32x4ExtractLane(3)],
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
        (
            V128,
            vec![
                I::V128Load32Zero(at(from + 3, 0)),
                I::V128Load64Zero(at(from + 5, 0)),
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
    out.extend(shapes());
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

/// The same in the program that the translated module is linked to.
const IN_RUST: &str = r#"
use hd_cases_root::STAGE;
use hd_native_rt::{Base, Host, Stopped, V, i8x16_bitmask, i8x16_bitmask_of_any_target};
use std::fmt::Write as _;
struct None_;
impl Host for None_ {
    fn ask(&mut self, _: &[u8]) -> Result<usize, String> { Err(String::new()) }
    fn answer(&mut self, _: &mut [u8]) -> Result<(), String> { Err(String::new()) }
    fn give(&mut self, _: u32, _: &[u8]) -> Result<(), String> { Err(String::new()) }
    fn hash_seed(&mut self) -> u64 { 0 }
}
fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let operands = std::fs::read(&arguments[1]).unwrap();
    for bytes in operands.chunks(16) {
        let v = V::of(u128::from_le_bytes(bytes.try_into().unwrap()));
        assert_eq!(i8x16_bitmask(v), i8x16_bitmask_of_any_target(v), "{v:?}");
    }
    // The context ends where the heap starts, at a multiple of 16.
    let front = STAGE.context.next_multiple_of(16);
    let layout = std::alloc::Layout::from_size_align(front + (1 << 16), 16).unwrap();
    let heap = unsafe { std::alloc::alloc_zeroed(layout).add(front) };
    let c: *mut Base = unsafe { heap.sub(STAGE.context) }.cast();
    let at = |from: usize, length| unsafe { std::slice::from_raw_parts_mut(heap.add(from), length) };
    // Room for what `memory.grow` adds, which starts as zeros.
    let mut exchange = vec![0u8; 1 << 28];
    let mut out = String::new();
    unsafe {
        c.write(Base {
            heap, exchange: exchange.as_mut_ptr(), pages: STAGE.pages,
            used: [0; 2], fresh: true,
            host: Box::leak(Box::new(None_)), commit: |_, _| true, error: String::new(),
        });
        for (start, bytes) in STAGE.data {
            at(*start as usize, bytes.len()).copy_from_slice(bytes);
        }
        (STAGE.start)(heap);
        (STAGE.init)(heap);
        for n in 0..arguments[2].parse().unwrap() {
            for row in operands.chunks(48) {
                at(1024, 48).copy_from_slice(row);
                at(1072, 32).fill(0);
                let poll = std::panic::AssertUnwindSafe(|| (STAGE.poll)(heap, n));
                let ran = std::panic::catch_unwind(poll);
                for byte in at(1072, 32) {
                    write!(out, "{byte:02x}").unwrap();
                }
                if let Err(why) = ran {
                    assert!(why.is::<Stopped>());
                    out.push_str(" trap");
                }
                out.push('\n');
            }
        }
    }
    print!("{out}");
}
"#;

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

#[test]
fn every_instruction_gives_what_node_gives() -> Result<()> {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("instructions");
    std::fs::create_dir_all(&out)?;
    let cases = cases();
    let bodies: Vec<Body> = cases.iter().map(|case| case.1.clone()).collect();
    let (wasm, operands) = (module(&bodies)?, operands());
    std::fs::write(out.join("cases.wasm"), &wasm)?;
    std::fs::write(out.join("operands"), &operands)?;
    std::fs::write(out.join("run.mjs"), ON_NODE)?;
    std::fs::write(out.join("run.rs"), IN_RUST)?;
    let compiler = compile::Compiler {
        wrapper: None,
        rustc: std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned()),
        out: out.clone(),
        flags: vec!["-Copt-level=3".to_owned()],
        jobs: 2,
    };
    let sources = translate::translate("cases", &wasm, 2)?;
    compiler.compile(&[("cases", sources)]);
    compiler.rustc(
        "run",
        &out.join("run.rs"),
        &["native_rt", "cases_root"],
        |_| (),
    );
    let (rows, count) = (out.join("operands"), cases.len().to_string());
    let node = run(Command::new(hd_testkit::node::binary())
        .arg(out.join("run.mjs"))
        .arg(out.join("cases.wasm"))
        .args([rows.as_os_str(), count.as_ref()]))?;
    let rust = run(Command::new(out.join("run")).args([rows.as_os_str(), count.as_ref()]))?;
    let (node, rust): (Vec<&str>, Vec<&str>) = (node.lines().collect(), rust.lines().collect());
    let rows = operands.len() / 48;
    assert_eq!(
        (node.len(), rust.len()),
        (rows * cases.len(), rows * cases.len())
    );
    let mut wrong = Vec::new();
    for ((name, _, float), at) in cases.iter().zip((0..).step_by(rows)) {
        let differs = |row: &usize| read(node[at + row], *float) != read(rust[at + row], *float);
        if let Some(row) = (0..rows).find(differs) {
            let given = &operands[row * 48..][..48];
            wrong.push(format!(
                "{name} of {given:02x?}:\n  Node {}\n  Rust {}",
                node[at + row],
                rust[at + row]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
