//! Compact scalar instructions emitted by the linear backend.
//!
//! Symbolic calls/globals/signatures remain dedicated `Ins` variants.
//! Variable-length `br_table` targets live in the function-local label arena.
use hd_layout::Val;
use wasm_encoder::{BlockType, Ieee32, Ieee64, Instruction as Wasm, MemArg};

/// A label list in its function's immutable target arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LabelListId(pub u32);

#[derive(Clone, Copy, Debug)]
pub enum Op {
    /// `atomic.fence`, and the `i32.atomic.*` instructions on the heap
    /// (`module.rt.memory.atomic`): valid on unshared memory too.
    AtomicFence,
    Block(BlockType),
    Br(u32),
    BrIf(u32),
    BrTable(LabelListId, u32),
    Drop,
    Else,
    End,
    F32Abs,
    F32Add,
    F32Ceil,
    F32Copysign,
    F32Const(Ieee32),
    F32ConvertI32S,
    F32ConvertI32U,
    F32ConvertI64S,
    F32ConvertI64U,
    F32DemoteF64,
    F32Div,
    F32Eq,
    F32Floor,
    F32Ge,
    F32Gt,
    F32Le,
    F32Load(MemArg),
    F32Lt,
    F32Mul,
    F32Ne,
    F32Nearest,
    F32Neg,
    F32ReinterpretI32,
    F32Sqrt,
    F32Store(MemArg),
    F32Sub,
    F32Trunc,
    F64Abs,
    F64Add,
    F64Ceil,
    F64Copysign,
    F64Const(Ieee64),
    F64ConvertI32S,
    F64ConvertI32U,
    F64ConvertI64S,
    F64ConvertI64U,
    F64Div,
    F64Eq,
    F64Floor,
    F64Ge,
    F64Gt,
    F64Le,
    F64Load(MemArg),
    F64Lt,
    F64Mul,
    F64Ne,
    F64Nearest,
    F64Neg,
    F64PromoteF32,
    F64ReinterpretI64,
    F64Sqrt,
    F64Store(MemArg),
    F64Sub,
    F64Trunc,
    I32Add,
    I32And,
    I32Clz,
    I32Const(i32),
    I32Ctz,
    I32DivS,
    I32DivU,
    I32Eq,
    I32Eqz,
    I32Extend16S,
    I32Extend8S,
    I32GeS,
    I32GeU,
    I32GtS,
    I32GtU,
    I32LeS,
    I32LeU,
    I32AtomicLoad(MemArg),
    I32AtomicRmwAdd(MemArg),
    I32AtomicRmwCmpxchg(MemArg),
    I32AtomicRmwSub(MemArg),
    I32AtomicStore(MemArg),
    I32AtomicRmwAnd(MemArg),
    I32AtomicRmwOr(MemArg),
    I32AtomicRmwXchg(MemArg),
    I32AtomicRmwXor(MemArg),
    I64AtomicLoad(MemArg),
    I64AtomicRmwAdd(MemArg),
    I64AtomicRmwAnd(MemArg),
    I64AtomicRmwCmpxchg(MemArg),
    I64AtomicRmwOr(MemArg),
    I64AtomicRmwSub(MemArg),
    I64AtomicRmwXchg(MemArg),
    I64AtomicRmwXor(MemArg),
    I64AtomicStore(MemArg),
    I32Load(MemArg),
    I32Load16S(MemArg),
    I32Load16U(MemArg),
    I32Load8S(MemArg),
    I32Load8U(MemArg),
    I32LtS,
    I32LtU,
    I32Mul,
    I32Ne,
    I32Or,
    I32Popcnt,
    I32ReinterpretF32,
    I32RemS,
    I32RemU,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I32Store(MemArg),
    I32Store16(MemArg),
    I32Store8(MemArg),
    I32Sub,
    I32TruncSatF32S,
    I32TruncSatF32U,
    I32TruncSatF64S,
    I32TruncSatF64U,
    I32WrapI64,
    I32Xor,
    I64Add,
    I64And,
    I64Clz,
    I64Const(i64),
    I64Ctz,
    I64DivS,
    I64DivU,
    I64Eq,
    I64Eqz,
    I64ExtendI32S,
    I64ExtendI32U,
    I64GeS,
    I64GeU,
    I64GtS,
    I64GtU,
    I64LeS,
    I64LeU,
    I64Load(MemArg),
    I64LtS,
    I64LtU,
    I64Mul,
    I64Ne,
    I64Or,
    I64Popcnt,
    I64ReinterpretF64,
    I64RemS,
    I64RemU,
    I64Shl,
    I64ShrS,
    I64ShrU,
    I64Store(MemArg),
    I64Sub,
    I64TruncSatF32S,
    I64TruncSatF32U,
    I64TruncSatF64S,
    I64TruncSatF64U,
    I64Xor,
    If(BlockType),
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    Loop(BlockType),
    MemoryCopy {
        src_mem: u32,
        dst_mem: u32,
    },
    MemoryFill(u32),
    MemoryGrow(u32),
    /// `memory.atomic.notify` and `memory.atomic.wait32` (`module.rt.memory.atomic.wait`).
    MemoryAtomicNotify(MemArg),
    MemoryAtomicWait32(MemArg),
    MemorySize(u32),
    Return,
    Select,
    Unreachable,
    /// A SIMD128 instruction (`0xfd` prefix, [`simd`]): its opcode, and the
    /// lane of an `extract_lane` or `replace_lane`.
    Simd(u32, u32),
    /// A SIMD128 load or store of a vector piece, lane 0 of a `*_lane`.
    SimdMem(u32, MemArg),
    /// `v128.const` of the low and high 8 bytes.
    V128Const(u64, u64),
    /// `i8x16.shuffle` of the byte indices, the low 8 and the high 8.
    I8x16Shuffle(u64, u64),
}

/// The SIMD128 opcodes the linear backend emits (`0xfd` prefix).
pub mod simd {
    pub const LOAD: u32 = 0x00;
    pub const LOAD8_SPLAT: u32 = 0x07;
    pub const LOAD16_SPLAT: u32 = 0x08;
    pub const STORE: u32 = 0x0b;
    pub const SWIZZLE: u32 = 0x0e;
    /// `i8x16.splat`; `+ 1` to `+ 3` for 16, 32 and 64-bit lanes.
    pub const SPLAT: u32 = 0x0f;
    pub const I8_EXTRACT_U: u32 = 0x16;
    pub const I8_REPLACE: u32 = 0x17;
    pub const I16_EXTRACT_U: u32 = 0x19;
    pub const I16_REPLACE: u32 = 0x1a;
    pub const I32_EXTRACT: u32 = 0x1b;
    pub const I32_REPLACE: u32 = 0x1c;
    pub const I64_EXTRACT: u32 = 0x1d;
    pub const I64_REPLACE: u32 = 0x1e;
    /// `i8x16.eq`; the compares of each lane width follow it, ten apart:
    /// `eq ne lt_s lt_u gt_s gt_u le_s le_u ge_s ge_u`, from `0x23` (8
    /// bits), `0x2d` (16) and `0x37` (32); 64-bit lanes have `eq ne lt_s
    /// gt_s le_s ge_s` from `0xd6`.
    pub const I8_EQ: u32 = 0x23;
    pub const I16_EQ: u32 = 0x2d;
    pub const I32_EQ: u32 = 0x37;
    pub const I64_EQ: u32 = 0xd6;
    pub const NOT: u32 = 0x4d;
    pub const AND: u32 = 0x4e;
    pub const OR: u32 = 0x50;
    pub const XOR: u32 = 0x51;
    pub const BITSELECT: u32 = 0x52;
    pub const ANY_TRUE: u32 = 0x53;
    pub const STORE8_LANE: u32 = 0x58;
    pub const STORE16_LANE: u32 = 0x59;
    pub const STORE32_LANE: u32 = 0x5a;
    pub const STORE64_LANE: u32 = 0x5b;
    pub const LOAD32_ZERO: u32 = 0x5c;
    pub const LOAD64_ZERO: u32 = 0x5d;
    /// Per lane width, from 8 bits: `neg`, `all_true`, `bitmask`, `shl`,
    /// `shr_s`, `shr_u`, `add`, `sub`, `mul` (`None` for 8 bits).
    pub const NEG: [u32; 4] = [0x61, 0x81, 0xa1, 0xc1];
    pub const ALL_TRUE: [u32; 4] = [0x63, 0x83, 0xa3, 0xc3];
    pub const BITMASK: [u32; 4] = [0x64, 0x84, 0xa4, 0xc4];
    pub const SHL: [u32; 4] = [0x6b, 0x8b, 0xab, 0xcb];
    pub const SHR_S: [u32; 4] = [0x6c, 0x8c, 0xac, 0xcc];
    pub const SHR_U: [u32; 4] = [0x6d, 0x8d, 0xad, 0xcd];
    pub const ADD: [u32; 4] = [0x6e, 0x8e, 0xae, 0xce];
    pub const SUB: [u32; 4] = [0x71, 0x91, 0xb1, 0xd1];
    pub const MUL: [Option<u32>; 4] = [None, Some(0x95), Some(0xb5), Some(0xd5)];
    /// `i8x16.narrow_i16x8_s`, `i16x8.narrow_i32x4_s`.
    pub const NARROW_S: [u32; 2] = [0x65, 0x85];
    /// `i16x8.extend_low_i8x16_s`, its high and unsigned forms follow:
    /// `low_s high_s low_u high_u`, for 16, 32 and 64-bit results.
    pub const EXTEND_LOW_S: [u32; 3] = [0x87, 0xa7, 0xc7];
    pub const EXTADD_PAIRWISE_U: [u32; 2] = [0x7d, 0x7f];
    /// Per float lane, `f32` then `f64`: `splat`, `extract_lane`,
    /// `replace_lane`, `eq` (the compares follow it: `eq ne lt gt le
    /// ge`), `neg`, and `add` (`sub mul div min max` follow it).
    pub const F_SPLAT: [u32; 2] = [0x13, 0x14];
    pub const F_EXTRACT: [u32; 2] = [0x1f, 0x21];
    pub const F_REPLACE: [u32; 2] = [0x20, 0x22];
    pub const F_EQ: [u32; 2] = [0x41, 0x47];
    pub const F_NEG: [u32; 2] = [0xe1, 0xed];
    pub const F_ADD: [u32; 2] = [0xe4, 0xf0];
    /// `i32x4.trunc_sat_f32x4_s`; `+ 1` unsigned. `+ 2` and `+ 3`:
    /// `f32x4.convert_i32x4_s` and `_u`; `+ 4` to `+ 7`, the same from and
    /// to the low two lanes of an `f64x2` (`_zero`, `convert_low`).
    pub const TRUNC_SAT_F32_S: u32 = 0xf8;
    pub const DEMOTE_F64_ZERO: u32 = 0x5e;
    pub const PROMOTE_LOW_F32: u32 = 0x5f;
    pub const DOT_I16X8_S: u32 = 0xba;
    /// The load of a vector piece of `bytes` bytes (`types.simd.layout`):
    /// a narrower piece moves only its bytes, the rest of the `v128` zero
    /// or a copy of them.
    #[must_use]
    pub fn v128_load(bytes: u8) -> u32 {
        match bytes {
            1 => LOAD8_SPLAT,
            2 => LOAD16_SPLAT,
            4 => LOAD32_ZERO,
            8 => LOAD64_ZERO,
            _ => LOAD,
        }
    }

    /// The store of a vector piece's first `bytes` bytes: lane 0 of a
    /// `store*_lane` below 16.
    #[must_use]
    pub fn v128_store(bytes: u8) -> u32 {
        match bytes {
            1 => STORE8_LANE,
            2 => STORE16_LANE,
            4 => STORE32_LANE,
            8 => STORE64_LANE,
            _ => STORE,
        }
    }
}

impl Op {
    /// The zero of `v`.
    #[must_use]
    pub fn zero(v: Val) -> Op {
        match v {
            Val::I32 => Op::I32Const(0),
            Val::I64 => Op::I64Const(0),
            Val::F32 => Op::F32Const(Ieee32::new(0)),
            Val::F64 => Op::F64Const(Ieee64::new(0)),
            Val::V128 => Op::V128Const(0, 0),
        }
    }

    /// The load of a whole `v` at `m`.
    #[must_use]
    pub fn load(v: Val, m: MemArg) -> Op {
        match v {
            Val::I32 => Op::I32Load(m),
            Val::I64 => Op::I64Load(m),
            Val::F32 => Op::F32Load(m),
            Val::F64 => Op::F64Load(m),
            Val::V128 => Op::SimdMem(simd::LOAD, m),
        }
    }

    /// The store of a whole `v` at `m`.
    #[must_use]
    pub fn store(v: Val, m: MemArg) -> Op {
        match v {
            Val::I32 => Op::I32Store(m),
            Val::I64 => Op::I64Store(m),
            Val::F32 => Op::F32Store(m),
            Val::F64 => Op::F64Store(m),
            Val::V128 => Op::SimdMem(simd::STORE, m),
        }
    }

    /// A lane-wise SIMD instruction's encoding (`wasm_encoder` has no
    /// opcode form), `None` for every other.
    #[must_use]
    pub fn simd_bytes(self) -> Option<Vec<u8>> {
        let Self::Simd(code, lane) = self else {
            return None;
        };
        let mut out = vec![0xfd];
        wasm_encoder::Encode::encode(&code, &mut out);
        if (simd::I8_EXTRACT_U - 1..=0x22).contains(&code) {
            out.push(u8::try_from(lane).unwrap_or(0));
        }
        Some(out)
    }

    /// Resolves the scalar operation without allocation or information loss.
    #[must_use]
    pub fn to_wasm(self, labels: &[Vec<u32>]) -> Wasm<'_> {
        match self {
            Self::AtomicFence => Wasm::AtomicFence,
            Self::Block(x0) => Wasm::Block(x0),
            Self::Br(x0) => Wasm::Br(x0),
            Self::BrIf(x0) => Wasm::BrIf(x0),
            Self::BrTable(id, default) => {
                Wasm::BrTable(labels[id.0 as usize].as_slice().into(), default)
            }
            Self::Drop => Wasm::Drop,
            Self::Else => Wasm::Else,
            Self::End => Wasm::End,
            Self::F32Abs => Wasm::F32Abs,
            Self::F32Add => Wasm::F32Add,
            Self::F32Ceil => Wasm::F32Ceil,
            Self::F32Copysign => Wasm::F32Copysign,
            Self::F32Const(x0) => Wasm::F32Const(x0),
            Self::F32ConvertI32S => Wasm::F32ConvertI32S,
            Self::F32ConvertI32U => Wasm::F32ConvertI32U,
            Self::F32ConvertI64S => Wasm::F32ConvertI64S,
            Self::F32ConvertI64U => Wasm::F32ConvertI64U,
            Self::F32DemoteF64 => Wasm::F32DemoteF64,
            Self::F32Div => Wasm::F32Div,
            Self::F32Eq => Wasm::F32Eq,
            Self::F32Floor => Wasm::F32Floor,
            Self::F32Ge => Wasm::F32Ge,
            Self::F32Gt => Wasm::F32Gt,
            Self::F32Le => Wasm::F32Le,
            Self::F32Load(x0) => Wasm::F32Load(x0),
            Self::F32Lt => Wasm::F32Lt,
            Self::F32Mul => Wasm::F32Mul,
            Self::F32Ne => Wasm::F32Ne,
            Self::F32Nearest => Wasm::F32Nearest,
            Self::F32Neg => Wasm::F32Neg,
            Self::F32ReinterpretI32 => Wasm::F32ReinterpretI32,
            Self::F32Sqrt => Wasm::F32Sqrt,
            Self::F32Store(x0) => Wasm::F32Store(x0),
            Self::F32Sub => Wasm::F32Sub,
            Self::F32Trunc => Wasm::F32Trunc,
            Self::F64Abs => Wasm::F64Abs,
            Self::F64Add => Wasm::F64Add,
            Self::F64Ceil => Wasm::F64Ceil,
            Self::F64Copysign => Wasm::F64Copysign,
            Self::F64Const(x0) => Wasm::F64Const(x0),
            Self::F64ConvertI32S => Wasm::F64ConvertI32S,
            Self::F64ConvertI32U => Wasm::F64ConvertI32U,
            Self::F64ConvertI64S => Wasm::F64ConvertI64S,
            Self::F64ConvertI64U => Wasm::F64ConvertI64U,
            Self::F64Div => Wasm::F64Div,
            Self::F64Eq => Wasm::F64Eq,
            Self::F64Floor => Wasm::F64Floor,
            Self::F64Ge => Wasm::F64Ge,
            Self::F64Gt => Wasm::F64Gt,
            Self::F64Le => Wasm::F64Le,
            Self::F64Load(x0) => Wasm::F64Load(x0),
            Self::F64Lt => Wasm::F64Lt,
            Self::F64Mul => Wasm::F64Mul,
            Self::F64Ne => Wasm::F64Ne,
            Self::F64Nearest => Wasm::F64Nearest,
            Self::F64Neg => Wasm::F64Neg,
            Self::F64PromoteF32 => Wasm::F64PromoteF32,
            Self::F64ReinterpretI64 => Wasm::F64ReinterpretI64,
            Self::F64Sqrt => Wasm::F64Sqrt,
            Self::F64Store(x0) => Wasm::F64Store(x0),
            Self::F64Sub => Wasm::F64Sub,
            Self::F64Trunc => Wasm::F64Trunc,
            Self::I32Add => Wasm::I32Add,
            Self::I32And => Wasm::I32And,
            Self::I32Clz => Wasm::I32Clz,
            Self::I32Const(x0) => Wasm::I32Const(x0),
            Self::I32Ctz => Wasm::I32Ctz,
            Self::I32DivS => Wasm::I32DivS,
            Self::I32DivU => Wasm::I32DivU,
            Self::I32Eq => Wasm::I32Eq,
            Self::I32Eqz => Wasm::I32Eqz,
            Self::I32Extend16S => Wasm::I32Extend16S,
            Self::I32Extend8S => Wasm::I32Extend8S,
            Self::I32GeS => Wasm::I32GeS,
            Self::I32GeU => Wasm::I32GeU,
            Self::I32GtS => Wasm::I32GtS,
            Self::I32GtU => Wasm::I32GtU,
            Self::I32LeS => Wasm::I32LeS,
            Self::I32LeU => Wasm::I32LeU,
            Self::I32AtomicLoad(x0) => Wasm::I32AtomicLoad(x0),
            Self::I32AtomicRmwAdd(x0) => Wasm::I32AtomicRmwAdd(x0),
            Self::I32AtomicRmwCmpxchg(x0) => Wasm::I32AtomicRmwCmpxchg(x0),
            Self::I32AtomicRmwSub(x0) => Wasm::I32AtomicRmwSub(x0),
            Self::I32AtomicStore(x0) => Wasm::I32AtomicStore(x0),
            Self::I32AtomicRmwAnd(x0) => Wasm::I32AtomicRmwAnd(x0),
            Self::I32AtomicRmwOr(x0) => Wasm::I32AtomicRmwOr(x0),
            Self::I32AtomicRmwXchg(x0) => Wasm::I32AtomicRmwXchg(x0),
            Self::I32AtomicRmwXor(x0) => Wasm::I32AtomicRmwXor(x0),
            Self::I64AtomicLoad(x0) => Wasm::I64AtomicLoad(x0),
            Self::I64AtomicRmwAdd(x0) => Wasm::I64AtomicRmwAdd(x0),
            Self::I64AtomicRmwAnd(x0) => Wasm::I64AtomicRmwAnd(x0),
            Self::I64AtomicRmwCmpxchg(x0) => Wasm::I64AtomicRmwCmpxchg(x0),
            Self::I64AtomicRmwOr(x0) => Wasm::I64AtomicRmwOr(x0),
            Self::I64AtomicRmwSub(x0) => Wasm::I64AtomicRmwSub(x0),
            Self::I64AtomicRmwXchg(x0) => Wasm::I64AtomicRmwXchg(x0),
            Self::I64AtomicRmwXor(x0) => Wasm::I64AtomicRmwXor(x0),
            Self::I64AtomicStore(x0) => Wasm::I64AtomicStore(x0),
            Self::I32Load(x0) => Wasm::I32Load(x0),
            Self::I32Load16S(x0) => Wasm::I32Load16S(x0),
            Self::I32Load16U(x0) => Wasm::I32Load16U(x0),
            Self::I32Load8S(x0) => Wasm::I32Load8S(x0),
            Self::I32Load8U(x0) => Wasm::I32Load8U(x0),
            Self::I32LtS => Wasm::I32LtS,
            Self::I32LtU => Wasm::I32LtU,
            Self::I32Mul => Wasm::I32Mul,
            Self::I32Ne => Wasm::I32Ne,
            Self::I32Or => Wasm::I32Or,
            Self::I32Popcnt => Wasm::I32Popcnt,
            Self::I32ReinterpretF32 => Wasm::I32ReinterpretF32,
            Self::I32RemS => Wasm::I32RemS,
            Self::I32RemU => Wasm::I32RemU,
            Self::I32Shl => Wasm::I32Shl,
            Self::I32ShrS => Wasm::I32ShrS,
            Self::I32ShrU => Wasm::I32ShrU,
            Self::I32Store(x0) => Wasm::I32Store(x0),
            Self::I32Store16(x0) => Wasm::I32Store16(x0),
            Self::I32Store8(x0) => Wasm::I32Store8(x0),
            Self::I32Sub => Wasm::I32Sub,
            Self::I32TruncSatF32S => Wasm::I32TruncSatF32S,
            Self::I32TruncSatF32U => Wasm::I32TruncSatF32U,
            Self::I32TruncSatF64S => Wasm::I32TruncSatF64S,
            Self::I32TruncSatF64U => Wasm::I32TruncSatF64U,
            Self::I32WrapI64 => Wasm::I32WrapI64,
            Self::I32Xor => Wasm::I32Xor,
            Self::I64Add => Wasm::I64Add,
            Self::I64And => Wasm::I64And,
            Self::I64Clz => Wasm::I64Clz,
            Self::I64Const(x0) => Wasm::I64Const(x0),
            Self::I64Ctz => Wasm::I64Ctz,
            Self::I64DivS => Wasm::I64DivS,
            Self::I64DivU => Wasm::I64DivU,
            Self::I64Eq => Wasm::I64Eq,
            Self::I64Eqz => Wasm::I64Eqz,
            Self::I64ExtendI32S => Wasm::I64ExtendI32S,
            Self::I64ExtendI32U => Wasm::I64ExtendI32U,
            Self::I64GeS => Wasm::I64GeS,
            Self::I64GeU => Wasm::I64GeU,
            Self::I64GtS => Wasm::I64GtS,
            Self::I64GtU => Wasm::I64GtU,
            Self::I64LeS => Wasm::I64LeS,
            Self::I64LeU => Wasm::I64LeU,
            Self::I64Load(x0) => Wasm::I64Load(x0),
            Self::I64LtS => Wasm::I64LtS,
            Self::I64LtU => Wasm::I64LtU,
            Self::I64Mul => Wasm::I64Mul,
            Self::I64Ne => Wasm::I64Ne,
            Self::I64Or => Wasm::I64Or,
            Self::I64Popcnt => Wasm::I64Popcnt,
            Self::I64ReinterpretF64 => Wasm::I64ReinterpretF64,
            Self::I64RemS => Wasm::I64RemS,
            Self::I64RemU => Wasm::I64RemU,
            Self::I64Shl => Wasm::I64Shl,
            Self::I64ShrS => Wasm::I64ShrS,
            Self::I64ShrU => Wasm::I64ShrU,
            Self::I64Store(x0) => Wasm::I64Store(x0),
            Self::I64Sub => Wasm::I64Sub,
            Self::I64TruncSatF32S => Wasm::I64TruncSatF32S,
            Self::I64TruncSatF32U => Wasm::I64TruncSatF32U,
            Self::I64TruncSatF64S => Wasm::I64TruncSatF64S,
            Self::I64TruncSatF64U => Wasm::I64TruncSatF64U,
            Self::I64Xor => Wasm::I64Xor,
            Self::If(x0) => Wasm::If(x0),
            Self::LocalGet(x0) => Wasm::LocalGet(x0),
            Self::LocalSet(x0) => Wasm::LocalSet(x0),
            Self::LocalTee(x0) => Wasm::LocalTee(x0),
            Self::Loop(x0) => Wasm::Loop(x0),
            Self::MemoryCopy { src_mem, dst_mem } => Wasm::MemoryCopy { src_mem, dst_mem },
            Self::MemoryFill(x0) => Wasm::MemoryFill(x0),
            Self::MemoryGrow(x0) => Wasm::MemoryGrow(x0),
            Self::MemoryAtomicNotify(x0) => Wasm::MemoryAtomicNotify(x0),
            Self::MemoryAtomicWait32(x0) => Wasm::MemoryAtomicWait32(x0),
            Self::MemorySize(x0) => Wasm::MemorySize(x0),
            Self::Return => Wasm::Return,
            Self::Select => Wasm::Select,
            Self::Unreachable => Wasm::Unreachable,
            Self::SimdMem(code, m) => match code {
                simd::LOAD8_SPLAT => Wasm::V128Load8Splat(m),
                simd::LOAD16_SPLAT => Wasm::V128Load16Splat(m),
                simd::LOAD32_ZERO => Wasm::V128Load32Zero(m),
                simd::LOAD64_ZERO => Wasm::V128Load64Zero(m),
                simd::STORE => Wasm::V128Store(m),
                simd::STORE8_LANE => Wasm::V128Store8Lane { memarg: m, lane: 0 },
                simd::STORE16_LANE => Wasm::V128Store16Lane { memarg: m, lane: 0 },
                simd::STORE32_LANE => Wasm::V128Store32Lane { memarg: m, lane: 0 },
                simd::STORE64_LANE => Wasm::V128Store64Lane { memarg: m, lane: 0 },
                _ => Wasm::V128Load(m),
            },
            Self::V128Const(lo, hi) => {
                Wasm::V128Const((u128::from(hi) << 64 | u128::from(lo)).cast_signed())
            }
            Self::I8x16Shuffle(lo, hi) => {
                let b = u128::from(hi) << 64 | u128::from(lo);
                Wasm::I8x16Shuffle(b.to_le_bytes())
            }
            // ruled out: `Func`'s encoder writes these by `simd_bytes`.
            Self::Simd(..) => Wasm::Nop,
        }
    }
}
