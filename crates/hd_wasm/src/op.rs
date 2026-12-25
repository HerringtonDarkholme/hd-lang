//! Compact scalar instructions emitted by the linear backend.
//!
//! Symbolic calls/globals/signatures remain dedicated `Ins` variants.
//! Variable-length `br_table` targets live in the function-local label arena.
use wasm_encoder::{BlockType, Ieee32, Ieee64, MemArg};

use crate::module::wire::{In, Out, Wire};

/// A label list in its function's immutable target arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LabelListId(pub u32);

/// The instruction set, listed once: `ops!` declares [`Op`] from it, and its
/// stored form: a variant's tag is its place in the listing
/// (`module/wire.rs`). `selfhost/src/emit/op.hd` lists the same.
macro_rules! ops {
    (
        $(
            $(#[$doc:meta])*
            $v:ident $(($($a:ident: $t:ty),+))? $({$($f:ident: $ft:ty),+})?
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

ops! {
    /// `atomic.fence`, and the `i32.atomic.*` instructions on the heap
    /// (`module.rt.memory.atomic`): valid on unshared memory too.
    AtomicFence,
    Block(bt: BlockType),
    Br(n: u32),
    BrIf(n: u32),
    BrTable(id: LabelListId, default: u32),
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
    /// A SIMD128 instruction (`0xfd` prefix): its opcode, and the
    /// lane of an `extract_lane` or `replace_lane`.
    Simd(code: u32, lane: u32),
    /// A SIMD128 load or store of a vector piece, lane 0 of a `*_lane`.
    SimdMem(code: u32, m: MemArg),
    /// `v128.const` of the low and high 8 bytes.
    V128Const(lo: u64, hi: u64),
    /// `i8x16.shuffle` of the byte indices, the low 8 and the high 8.
    I8x16Shuffle(lo: u64, hi: u64),
    I32Rotl,
    I32Rotr,
    I64Rotl,
    I64Rotr,
    /// The unsigned full product, low word followed by high word.
    I64MulWideU,
}
