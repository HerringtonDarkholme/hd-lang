//! What one instruction does, in one table (#3302): what it pops and
//! pushes, the local or global it reads or writes, whether it reads or
//! writes memory or its size, traps, calls, orders memory between
//! threads, or moves control. Each question a rule asks of an
//! instruction is a query on these facts, as Binaryen's
//! `EffectAnalyzer` and Cranelift's opcode flags answer theirs from one
//! table; [`ACCESSES_IN_BOUNDS`] and [`VECTORS_OPAQUE`] are the
//! policies that are no fact of Wasm.
use super::{Arity, I, Ins};
use crate::module::{Count, GlobalId, Sym, Symbols};
use crate::op::simd;

/// Emitted code loads and stores only at a place it holds or an index it
/// checked, whose check is its own `if` and `call`: no access of memory
/// goes out of bounds, so none traps here (rule 15).
pub const ACCESSES_IN_BOUNDS: bool = true;

/// The straight-line rules read no stack effect of a SIMD128
/// instruction ([`stack`]), and so leave vector code and the scalar
/// code of its function as emission wrote them: their rewrites of it
/// made `kostya-base64` 10% slower on Wasmtime (#3302). The verifier
/// reads the whole table.
pub const VECTORS_OPAQUE: bool = true;

/// One instruction's facts ([`facts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    flags: u16,
    /// What it pops and pushes when it falls through; `None` for a call,
    /// whose callee says ([`stack`]), and for control.
    stack: Option<(u8, u8)>,
    control: Control,
    /// The local or global it reads or writes; `None` for a call's any
    /// global.
    place: Place,
}

/// Where an instruction sends control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// To the next instruction.
    Next,
    Block,
    Loop,
    If,
    Else,
    End,
    Br,
    BrIf,
    BrTable,
    Return,
    Unreachable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    None,
    Local(u32),
    Global(GlobalId),
}

const READS_LOCAL: u16 = 1;
const WRITES_LOCAL: u16 = 1 << 1;
const READS_GLOBAL: u16 = 1 << 2;
const WRITES_GLOBAL: u16 = 1 << 3;
const READS_MEMORY: u16 = 1 << 4;
const WRITES_MEMORY: u16 = 1 << 5;
const READS_SIZE: u16 = 1 << 6;
const GROWS: u16 = 1 << 7;
/// Accesses memory: traps out of bounds, unless [`ACCESSES_IN_BOUNDS`].
const ACCESS: u16 = 1 << 8;
/// May trap whatever its operands' place: a division by zero, a
/// misaligned atomic access, `unreachable`, a call.
const TRAPS: u16 = 1 << 9;
const CALLS: u16 = 1 << 10;
/// Orders memory between threads, or waits on or wakes one.
const SYNC: u16 = 1 << 11;
/// Pushes an `i32` that is 0 or 1.
const BOOL: u16 = 1 << 12;
/// A SIMD128 instruction ([`VECTORS_OPAQUE`]).
const VECTOR: u16 = 1 << 13;

/// Everything a call may do outside its frame.
const OUTSIDE: u16 = READS_GLOBAL
    | WRITES_GLOBAL
    | READS_MEMORY
    | WRITES_MEMORY
    | READS_SIZE
    | GROWS
    | TRAPS
    | CALLS
    | SYNC;
const ATOMIC: u16 = ACCESS | TRAPS | SYNC;

impl Facts {
    const fn new(flags: u16, pops: u8, pushes: u8) -> Self {
        Self {
            flags,
            stack: Some((pops, pushes)),
            control: Control::Next,
            place: Place::None,
        }
    }

    const fn control(control: Control, flags: u16) -> Self {
        Self {
            flags,
            stack: None,
            control,
            place: Place::None,
        }
    }

    const fn has(self, flags: u16) -> bool {
        self.flags & flags != 0
    }

    /// What it pops and pushes, when it falls through and the table knows
    /// without a callee.
    pub fn pops_pushes(self) -> Option<(usize, usize)> {
        let (pops, pushes) = self.stack?;
        Some((usize::from(pops), usize::from(pushes)))
    }

    /// Whether it ends a straight-line run: a branch, or a block's edge.
    pub fn ends_run(self) -> bool {
        self.control != Control::Next
    }

    /// Whether it may trap, under [`ACCESSES_IN_BOUNDS`].
    pub const fn traps(self) -> bool {
        self.has(TRAPS) || self.has(ACCESS) && !ACCESSES_IN_BOUNDS
    }

    /// Whether it has no effect but its stack values: it writes nothing,
    /// calls nothing, cannot trap and falls through. A `drop` of its value
    /// may take it back (rule 15).
    pub fn removable(self) -> bool {
        self.control == Control::Next
            && !self.traps()
            && !self.has(WRITES_LOCAL | WRITES_GLOBAL | WRITES_MEMORY | GROWS | CALLS | SYNC)
    }

    /// How many operands it takes when it pushes one value and is
    /// [`removable`](Self::removable).
    pub fn pure(self) -> Option<usize> {
        match self.pops_pushes()? {
            (pops, 1) if self.removable() => Some(pops),
            _ => None,
        }
    }

    /// Whether it pushes one value and does nothing else, from no operand
    /// and from no memory: only a write of its local or global, which
    /// [`clobbers`] names, changes what it pushes.
    pub fn pure_push(self) -> bool {
        self.pure() == Some(0) && !self.has(READS_MEMORY | READS_SIZE) && !self.opaque()
    }

    /// Whether it has no effect outside its frame: it writes no global
    /// and no memory, calls nothing, cannot trap and does not loop.
    pub fn frame_only(self) -> bool {
        self.control != Control::Loop
            && !self.traps()
            && !self.has(WRITES_GLOBAL | WRITES_MEMORY | GROWS | CALLS | SYNC)
    }

    /// Whether a retain and a release of one value pair across it (rule
    /// 25): it loads, stores, calls and traps not, and falls through.
    pub fn keeps_counts(self) -> bool {
        self.control == Control::Next
            && self.stack.is_some()
            && !self.traps()
            && !self.has(READS_MEMORY | WRITES_MEMORY | GROWS | CALLS | SYNC)
    }

    /// Whether it can write memory: a store, a bulk or atomic write, a
    /// wait or a wake, or a call.
    pub const fn writes_memory(self) -> bool {
        self.has(WRITES_MEMORY)
    }

    /// Whether it loads one value from one address and does nothing else.
    pub fn loads(self) -> bool {
        self.stack == Some((1, 1))
            && self.has(READS_MEMORY)
            && !self.has(WRITES_MEMORY | SYNC)
            && !self.opaque()
    }

    /// Whether the straight-line rules leave it as written
    /// ([`VECTORS_OPAQUE`]).
    const fn opaque(self) -> bool {
        self.has(VECTOR) && VECTORS_OPAQUE
    }

    /// Whether it pushes an `i32` that is 0 or 1: a comparison or a zero
    /// check.
    pub const fn pushes_bool(self) -> bool {
        self.has(BOOL)
    }

    /// Whether, in a panic guard's arm, it touches no local and moves no
    /// control but to trap: the code around the guard sees nothing of it.
    pub fn in_guard(self) -> bool {
        matches!(self.control, Control::Next | Control::Unreachable)
            && !self.has(READS_LOCAL | WRITES_LOCAL)
    }
}

/// Whether `i` may change what `p`, a [`Facts::pure_push`], pushes: a write
/// of its local or global, or a call when it reads a global.
#[must_use]
pub fn clobbers(p: Facts, i: Facts) -> bool {
    match p.place {
        Place::Local(a) => i.has(WRITES_LOCAL) && i.place == Place::Local(a),
        Place::Global(g) => {
            i.has(WRITES_GLOBAL) && matches!(i.place, Place::Global(h) if h == g) || i.has(CALLS)
        }
        Place::None => false,
    }
}

/// What `ins` does.
#[must_use]
pub fn facts(ins: &Ins) -> Facts {
    match *ins {
        Ins::Op(op) => op_facts(op),
        Ins::Static(_)
        | Ins::Static64(_)
        | Ins::TableSlot(_)
        | Ins::Glue(_)
        | Ins::VTable(_)
        | Ins::Descriptor(..) => Facts::new(0, 0, 1),
        Ins::DrainGlue(_) => Facts::new(0, 0, 0),
        Ins::GlobalGet(g) => Facts {
            place: Place::Global(g),
            ..Facts::new(READS_GLOBAL, 0, 1)
        },
        Ins::GlobalSet(g) => Facts {
            place: Place::Global(g),
            ..Facts::new(WRITES_GLOBAL, 1, 0)
        },
        Ins::Call(..) | Ins::Count(..) | Ins::CallIndirect(..) => Facts {
            stack: None,
            ..Facts::new(OUTSIDE, 0, 0)
        },
        // Markers emission expands before a body is defined.
        Ins::LoadAll | Ins::SpillBase => Facts {
            stack: None,
            ..Facts::new(OUTSIDE | READS_LOCAL | WRITES_LOCAL, 0, 0)
        },
    }
}

/// What straight-line instruction `ins` pops and pushes, a call's by its
/// callee; `None` for control, for a callee of no known arity, and for
/// a SIMD128 instruction ([`VECTORS_OPAQUE`]).
#[must_use]
pub fn stack(ins: &Ins, arity: &Arity, symbols: &Symbols) -> Option<(usize, usize)> {
    match ins {
        Ins::Call(id, _) | Ins::Count(Count { to: id, .. }, _) => match &*symbols.get(*id) {
            Sym::Import(im) => Some((im.params.len(), im.results.len())),
            _ => *arity.get(id.idx())?,
        },
        Ins::CallIndirect(id, _) => {
            let signature = symbols.signature(*id);
            Some((signature.0.len() + 1, signature.1.len()))
        }
        _ => {
            let f = facts(ins);
            if f.opaque() { None } else { f.pops_pushes() }
        }
    }
}

/// What plain instruction `op` does.
#[must_use]
pub const fn op_facts(op: I) -> Facts {
    let f = scalar_facts(op);
    if matches!(
        op,
        I::Simd(..) | I::SimdMem(..) | I::V128Const(..) | I::I8x16Shuffle(..)
    ) {
        Facts {
            flags: f.flags | VECTOR,
            ..f
        }
    } else {
        f
    }
}

/// [`op_facts`] but for [`VECTOR`].
const fn scalar_facts(op: I) -> Facts {
    use Control as C;
    match op {
        I::Block(_) => Facts::control(C::Block, 0),
        I::Loop(_) => Facts::control(C::Loop, 0),
        I::If(_) => Facts::control(C::If, 0),
        I::Else => Facts::control(C::Else, 0),
        I::End => Facts::control(C::End, 0),
        I::Br(_) => Facts::control(C::Br, 0),
        I::BrIf(_) => Facts::control(C::BrIf, 0),
        I::BrTable(..) => Facts::control(C::BrTable, 0),
        I::Return => Facts::control(C::Return, 0),
        I::Unreachable => Facts::control(C::Unreachable, TRAPS),
        I::LocalGet(n) => Facts {
            place: Place::Local(n),
            ..Facts::new(READS_LOCAL, 0, 1)
        },
        I::LocalSet(n) => Facts {
            place: Place::Local(n),
            ..Facts::new(WRITES_LOCAL, 1, 0)
        },
        I::LocalTee(n) => Facts {
            place: Place::Local(n),
            ..Facts::new(WRITES_LOCAL, 1, 1)
        },
        I::Drop => Facts::new(0, 1, 0),
        I::Select => Facts::new(0, 3, 1),
        I::I32Const(_) | I::I64Const(_) | I::F32Const(_) | I::F64Const(_) | I::V128Const(..) => {
            Facts::new(0, 0, 1)
        }
        I::I32Eqz | I::I64Eqz => Facts::new(BOOL, 1, 1),
        I::I32WrapI64
        | I::I64ExtendI32S
        | I::I64ExtendI32U
        | I::I32Clz
        | I::I64Clz
        | I::I32Ctz
        | I::I64Ctz
        | I::I32Popcnt
        | I::I64Popcnt
        | I::I32Extend8S
        | I::I32Extend16S
        | I::I32ReinterpretF32
        | I::I64ReinterpretF64
        | I::F32ReinterpretI32
        | I::F64ReinterpretI64
        | I::I32TruncSatF32S
        | I::I32TruncSatF32U
        | I::I32TruncSatF64S
        | I::I32TruncSatF64U
        | I::I64TruncSatF32S
        | I::I64TruncSatF32U
        | I::I64TruncSatF64S
        | I::I64TruncSatF64U
        | I::F32ConvertI32S
        | I::F32ConvertI32U
        | I::F32ConvertI64S
        | I::F32ConvertI64U
        | I::F64ConvertI32S
        | I::F64ConvertI32U
        | I::F64ConvertI64S
        | I::F64ConvertI64U
        | I::F32DemoteF64
        | I::F64PromoteF32
        | I::F32Neg
        | I::F64Neg
        | I::F32Abs
        | I::F64Abs
        | I::F32Trunc
        | I::F64Trunc
        | I::F32Floor
        | I::F64Floor
        | I::F32Ceil
        | I::F64Ceil
        | I::F32Nearest
        | I::F64Nearest
        | I::F32Sqrt
        | I::F64Sqrt => Facts::new(0, 1, 1),
        I::I32Add
        | I::I32Sub
        | I::I32Mul
        | I::I32And
        | I::I32Or
        | I::I32Xor
        | I::I32Shl
        | I::I32ShrU
        | I::I32ShrS
        | I::I32Rotl
        | I::I32Rotr
        | I::I64Add
        | I::I64Sub
        | I::I64Mul
        | I::I64And
        | I::I64Or
        | I::I64Xor
        | I::I64Shl
        | I::I64ShrU
        | I::I64ShrS
        | I::I64Rotl
        | I::I64Rotr
        | I::F32Add
        | I::F32Sub
        | I::F32Mul
        | I::F32Div
        | I::F32Copysign
        | I::F64Add
        | I::F64Sub
        | I::F64Mul
        | I::F64Div
        | I::F64Copysign => Facts::new(0, 2, 1),
        I::I32Eq
        | I::I32Ne
        | I::I32LtU
        | I::I32LtS
        | I::I32GtU
        | I::I32GtS
        | I::I32LeU
        | I::I32LeS
        | I::I32GeU
        | I::I32GeS
        | I::I64Eq
        | I::I64Ne
        | I::I64LtU
        | I::I64LtS
        | I::I64GtU
        | I::I64GtS
        | I::I64LeU
        | I::I64LeS
        | I::I64GeU
        | I::I64GeS
        | I::F32Eq
        | I::F32Ne
        | I::F32Lt
        | I::F32Gt
        | I::F32Le
        | I::F32Ge
        | I::F64Eq
        | I::F64Ne
        | I::F64Lt
        | I::F64Gt
        | I::F64Le
        | I::F64Ge => Facts::new(BOOL, 2, 1),
        I::I32DivS
        | I::I32DivU
        | I::I32RemS
        | I::I32RemU
        | I::I64DivS
        | I::I64DivU
        | I::I64RemS
        | I::I64RemU => Facts::new(TRAPS, 2, 1),
        I::I64MulWideU => Facts::new(0, 2, 2),
        I::I32Load(_)
        | I::I64Load(_)
        | I::F32Load(_)
        | I::F64Load(_)
        | I::I32Load8S(_)
        | I::I32Load8U(_)
        | I::I32Load16S(_)
        | I::I32Load16U(_) => Facts::new(READS_MEMORY | ACCESS, 1, 1),
        I::I32Store(_)
        | I::I64Store(_)
        | I::F32Store(_)
        | I::F64Store(_)
        | I::I32Store8(_)
        | I::I32Store16(_) => Facts::new(WRITES_MEMORY | ACCESS, 2, 0),
        I::MemorySize(_) => Facts::new(READS_SIZE, 0, 1),
        I::MemoryGrow(_) => Facts::new(READS_SIZE | GROWS, 1, 1),
        I::MemoryCopy { .. } => Facts::new(READS_MEMORY | WRITES_MEMORY | ACCESS, 3, 0),
        I::MemoryFill(_) => Facts::new(WRITES_MEMORY | ACCESS, 3, 0),
        I::AtomicFence => Facts::new(SYNC, 0, 0),
        I::I32AtomicLoad(_) | I::I64AtomicLoad(_) => Facts::new(READS_MEMORY | ATOMIC, 1, 1),
        I::I32AtomicStore(_) | I::I64AtomicStore(_) => Facts::new(WRITES_MEMORY | ATOMIC, 2, 0),
        I::I32AtomicRmwAdd(_)
        | I::I32AtomicRmwSub(_)
        | I::I32AtomicRmwAnd(_)
        | I::I32AtomicRmwOr(_)
        | I::I32AtomicRmwXor(_)
        | I::I32AtomicRmwXchg(_)
        | I::I64AtomicRmwAdd(_)
        | I::I64AtomicRmwSub(_)
        | I::I64AtomicRmwAnd(_)
        | I::I64AtomicRmwOr(_)
        | I::I64AtomicRmwXor(_)
        | I::I64AtomicRmwXchg(_)
        // A wake reads its waiters.
        | I::MemoryAtomicNotify(_) => Facts::new(READS_MEMORY | WRITES_MEMORY | ATOMIC, 2, 1),
        // While a wait blocks, other threads write memory.
        I::I32AtomicRmwCmpxchg(_) | I::I64AtomicRmwCmpxchg(_) | I::MemoryAtomicWait32(_) => {
            Facts::new(READS_MEMORY | WRITES_MEMORY | ATOMIC, 3, 1)
        }
        I::I8x16Shuffle(..) => Facts::new(0, 2, 1),
        I::SimdMem(code, _) => match code {
            simd::STORE | simd::STORE8_LANE..=simd::STORE64_LANE => {
                Facts::new(WRITES_MEMORY | ACCESS, 2, 0)
            }
            // `v128.load*_lane`: an address and the vector it replaces a
            // lane of.
            0x54..=0x57 => Facts::new(READS_MEMORY | ACCESS, 2, 1),
            _ => Facts::new(READS_MEMORY | ACCESS, 1, 1),
        },
        I::Simd(code, _) => simd_facts(code),
    }
}

/// What SIMD128 instruction `code` (after the `0xfd` prefix) pops and
/// pushes, by the opcode map of the Wasm SIMD proposal; none has an
/// effect. An opcode the map leaves out has none known.
const fn simd_facts(code: u32) -> Facts {
    const UNARY: &[(u32, u32)] = &[
        (0x0f, 0x16),
        (0x18, 0x19),
        (0x1b, 0x1b),
        (0x1d, 0x1d),
        (0x1f, 0x1f),
        (0x21, 0x21),
        (0x4d, 0x4d),
        (0x53, 0x53),
        (0x5e, 0x64),
        (0x67, 0x6a),
        (0x74, 0x75),
        (0x7a, 0x7a),
        (0x7c, 0x81),
        (0x83, 0x84),
        (0x87, 0x8a),
        (0x94, 0x94),
        (0xa0, 0xa1),
        (0xa3, 0xa4),
        (0xa7, 0xaa),
        (0xc0, 0xc1),
        (0xc3, 0xc4),
        (0xc7, 0xca),
        (0xe0, 0xe1),
        (0xe3, 0xe3),
        (0xec, 0xed),
        (0xef, 0xef),
        (0xf8, 0xff),
    ];
    if code == simd::BITSELECT {
        return Facts::new(0, 3, 1);
    }
    let mut k = 0;
    while k < UNARY.len() {
        if UNARY[k].0 <= code && code <= UNARY[k].1 {
            return Facts::new(0, 1, 1);
        }
        k += 1;
    }
    match code {
        0x0e
        | 0x17
        | 0x1a
        | 0x1c
        | 0x1e
        | 0x20
        | 0x22
        | 0x23..=0x4c
        | 0x4e..=0x51
        | 0x65..=0xf7 => Facts::new(0, 2, 1),
        _ => Facts {
            stack: None,
            ..Facts::new(OUTSIDE, 0, 0)
        },
    }
}
