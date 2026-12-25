//! Compact scalar instructions emitted by the linear backend.
//!
//! Symbolic calls/globals/signatures remain dedicated `Ins` variants.
//! Variable-length `br_table` targets live in the function-local label arena.
use hd_layout::Val;
use wasm_encoder::{BlockType, Ieee32, Ieee64, Instruction as Wasm, MemArg};

use crate::module::wire::{In, Out, Wire};

/// A label list in its function's immutable target arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LabelListId(pub u32);

/// The instruction set, listed once: `ops!` declares [`Op`] from it, its
/// [`Op::to_wasm`] (a variant maps to the `wasm_encoder` instruction of
/// its name and fields unless its entry gives the instruction after
/// `=>`), and its stored form: a variant's tag is its place in the
/// listing (`module/wire.rs`).
macro_rules! ops {
    (
        $labels:ident;
        $(
            $(#[$doc:meta])*
            $v:ident $(($($a:ident: $t:ty),+))? $({$($f:ident: $ft:ty),+})? $(=> $wasm:expr)?
        ),+ $(,)?
    ) => {
        #[derive(Clone, Copy, Debug)]
        pub enum Op {
            $($(#[$doc])* $v $(($($t),+))? $({$($f: $ft),+})?,)+
        }

        /// [`Op`]'s variants without their fields, in listing order: the tags.
        #[derive(Clone, Copy)]
        #[repr(u8)]
        enum Tag {
            $($v,)+
        }

        impl Op {
            /// Resolves the scalar operation without allocation or information loss.
            #[must_use]
            pub fn to_wasm(self, $labels: &[Vec<u32>]) -> Wasm<'_> {
                match self {
                    $(Self::$v $(($($a),+))? $({$($f),+})? => {
                        op_wasm!($v $(($($a),+))? $({$($f),+})? $(=> $wasm)?)
                    })+
                }
            }
        }

        impl Wire for Op {
            fn put(&self, o: &mut Out) {
                match *self {
                    $(Self::$v $(($($a),+))? $({$($f),+})? => {
                        (Tag::$v as u8).put(o);
                        $($($a.put(o);)+)?
                        $($($f.put(o);)+)?
                    })+
                }
            }
            fn get(i: &mut In<'_>) -> Option<Self> {
                const TAGS: &[Tag] = &[$(Tag::$v),+];
                Some(match *TAGS.get(usize::from(u8::get(i)?))? {
                    $(Tag::$v => {
                        $($(let $a = Wire::get(i)?;)+)?
                        $($(let $f = Wire::get(i)?;)+)?
                        Self::$v $(($($a),+))? $({$($f),+})?
                    })+
                })
            }
        }
    };
}

/// One [`Op::to_wasm`] arm's instruction: the listing's, or the
/// `wasm_encoder` instruction of the variant's name and fields.
macro_rules! op_wasm {
    ($v:ident $(($($a:ident),+))? $({$($f:ident),+})? => $wasm:expr) => {
        $wasm
    };
    ($v:ident $(($($a:ident),+))? $({$($f:ident),+})?) => {
        Wasm::$v $(($($a),+))? $({$($f),+})?
    };
}

ops! {
    labels;
    /// `atomic.fence`, and the `i32.atomic.*` instructions on the heap
    /// (`module.rt.memory.atomic`): valid on unshared memory too.
    AtomicFence,
    Block(bt: BlockType),
    Br(n: u32),
    BrIf(n: u32),
    BrTable(id: LabelListId, default: u32) => {
        Wasm::BrTable(labels[id.0 as usize].as_slice().into(), default)
    },
    Drop,
    Else,
    End,
    F32Abs,
    F32Add,
    F32Ceil,
    F32Copysign,
    F32Const(v: Ieee32),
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
    F32Load(m: MemArg),
    F32Lt,
    F32Mul,
    F32Ne,
    F32Nearest,
    F32Neg,
    F32ReinterpretI32,
    F32Sqrt,
    F32Store(m: MemArg),
    F32Sub,
    F32Trunc,
    F64Abs,
    F64Add,
    F64Ceil,
    F64Copysign,
    F64Const(v: Ieee64),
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
    F64Load(m: MemArg),
    F64Lt,
    F64Mul,
    F64Ne,
    F64Nearest,
    F64Neg,
    F64PromoteF32,
    F64ReinterpretI64,
    F64Sqrt,
    F64Store(m: MemArg),
    F64Sub,
    F64Trunc,
    I32Add,
    I32And,
    I32Clz,
    I32Const(v: i32),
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
    I32AtomicLoad(m: MemArg),
    I32AtomicRmwAdd(m: MemArg),
    I32AtomicRmwCmpxchg(m: MemArg),
    I32AtomicRmwSub(m: MemArg),
    I32AtomicStore(m: MemArg),
    I32AtomicRmwAnd(m: MemArg),
    I32AtomicRmwOr(m: MemArg),
    I32AtomicRmwXchg(m: MemArg),
    I32AtomicRmwXor(m: MemArg),
    I64AtomicLoad(m: MemArg),
    I64AtomicRmwAdd(m: MemArg),
    I64AtomicRmwAnd(m: MemArg),
    I64AtomicRmwCmpxchg(m: MemArg),
    I64AtomicRmwOr(m: MemArg),
    I64AtomicRmwSub(m: MemArg),
    I64AtomicRmwXchg(m: MemArg),
    I64AtomicRmwXor(m: MemArg),
    I64AtomicStore(m: MemArg),
    I32Load(m: MemArg),
    I32Load16S(m: MemArg),
    I32Load16U(m: MemArg),
    I32Load8S(m: MemArg),
    I32Load8U(m: MemArg),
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
    I32Store(m: MemArg),
    I32Store16(m: MemArg),
    I32Store8(m: MemArg),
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
    I64Const(v: i64),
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
    I64Load(m: MemArg),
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
    I64Store(m: MemArg),
    I64Sub,
    I64TruncSatF32S,
    I64TruncSatF32U,
    I64TruncSatF64S,
    I64TruncSatF64U,
    I64Xor,
    If(bt: BlockType),
    LocalGet(n: u32),
    LocalSet(n: u32),
    LocalTee(n: u32),
    Loop(bt: BlockType),
    MemoryCopy { src_mem: u32, dst_mem: u32 },
    MemoryFill(n: u32),
    MemoryGrow(n: u32),
    /// `memory.atomic.notify` and `memory.atomic.wait32` (`module.rt.memory.atomic.wait`).
    MemoryAtomicNotify(m: MemArg),
    MemoryAtomicWait32(m: MemArg),
    MemorySize(n: u32),
    Return,
    Select,
    Unreachable,
    /// A SIMD128 instruction (`0xfd` prefix, [`simd`]): its opcode, and the
    /// lane of an `extract_lane` or `replace_lane`.
    // ruled out: `Func`'s encoder writes these by `simd_bytes`.
    Simd(code: u32, lane: u32) => {
        let _ = (code, lane);
        Wasm::Nop
    },
    /// A SIMD128 load or store of a vector piece, lane 0 of a `*_lane`.
    SimdMem(code: u32, m: MemArg) => match code {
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
    /// `v128.const` of the low and high 8 bytes.
    V128Const(lo: u64, hi: u64) => {
        Wasm::V128Const((u128::from(hi) << 64 | u128::from(lo)).cast_signed())
    },
    /// `i8x16.shuffle` of the byte indices, the low 8 and the high 8.
    I8x16Shuffle(lo: u64, hi: u64) => {
        Wasm::I8x16Shuffle((u128::from(hi) << 64 | u128::from(lo)).to_le_bytes())
    },
    I32Rotl,
    I32Rotr,
    I64Rotl,
    I64Rotr,
    /// The unsigned full product, low word followed by high word.
    I64MulWideU,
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
    pub const I64_EXTRACT: u32 = 0x1d;
    pub const I64_REPLACE: u32 = 0x1e;
    /// `i8x16.eq`; the compares of each lane width follow it, ten apart:
    /// `eq ne lt_s lt_u gt_s gt_u le_s le_u ge_s ge_u`, from `0x23` (8
    /// bits), `0x2d` (16) and `0x37` (32); 64-bit lanes have `eq ne lt_s
    /// gt_s le_s ge_s` from `0xd6`.
    pub const I8_EQ: u32 = 0x23;
    pub const AND: u32 = 0x4e;
    pub const OR: u32 = 0x50;
    pub const XOR: u32 = 0x51;
    pub const BITSELECT: u32 = 0x52;
    pub const STORE8_LANE: u32 = 0x58;
    pub const STORE16_LANE: u32 = 0x59;
    pub const STORE32_LANE: u32 = 0x5a;
    pub const STORE64_LANE: u32 = 0x5b;
    pub const LOAD32_ZERO: u32 = 0x5c;
    pub const LOAD64_ZERO: u32 = 0x5d;
    pub const BITMASK: [u32; 4] = [0x64, 0x84, 0xa4, 0xc4];
    pub const SHR_U: [u32; 4] = [0x6d, 0x8d, 0xad, 0xcd];
    pub const SUB: [u32; 4] = [0x71, 0x91, 0xb1, 0xd1];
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
    /// The load of a `v` at `at` in a heap object.
    #[must_use]
    pub fn heap_load(v: Val, at: impl Into<u64>) -> Op {
        Op::load(
            v,
            crate::module::mem(crate::module::HEAP, at.into(), v.bytes().trailing_zeros()),
        )
    }

    /// The store of a `v` at `at` in a heap object.
    #[must_use]
    pub fn heap_store(v: Val, at: impl Into<u64>) -> Op {
        Op::store(
            v,
            crate::module::mem(crate::module::HEAP, at.into(), v.bytes().trailing_zeros()),
        )
    }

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
}
