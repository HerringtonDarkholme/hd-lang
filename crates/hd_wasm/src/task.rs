//! The task runtime of suspending code (`crates/hd_wasm/DESIGN.md`
//! §23.21, job 13): the frame's task prefix and flags, the runtime checks
//! of a poll and a cancel, the wake table, the host's leaf frames, and the
//! entry's driver of a suspending root. These implement the task
//! protocol of §14 over linear memory.

use crate::op::Op as Instruction;
use wasm_encoder::BlockType;

use crate::boundary::LTy;
use crate::layout::Leaf;
use crate::module::{Func, Global, HEAP, Ins, Val, mem};
use crate::rt::Elem;
use crate::rt::Helper;

/// A frame's task prefix: its poll function's table slot.
pub const F_POLL: u64 = 0;
/// Its cancel function's table slot.
pub const F_CANCEL: u64 = 4;
/// Its resume point: 0 before it started.
pub const F_STATE: u64 = 8;
/// Its flags: [`ACTIVE`] and the others.
pub const F_FLAGS: u64 = 12;
/// The child it waits on, with a count of its own, or 0.
pub const F_CHILD: u64 = 16;
/// The start of a frame's own fields, 8-aligned: a body's save area, a
/// host leaf's handle and arguments.
pub const F_SAVED: u32 = 24;

/// Being polled or cancelled.
pub const ACTIVE: i32 = 1;
/// Completed: its poll answered Ready.
pub const DONE: i32 = 4;
/// Cancelled.
pub const CANCELLED: i32 = 8;
/// Cancelled, with its cleanup not ended: a later cancel continues it.
pub const UNWINDING: i32 = 16;
/// Its cleanup was cut short by `abandon()`.
pub const ABANDONED: i32 = 32;
/// Its body left, by completing or by its cancellation: the save area
/// holds nothing of its own.
pub const EXITED: i32 = 64;
/// Frame slots may differ from the running body's locals. Kept separate
/// from ACTIVE so direct body calls and helper polls do not change the
/// suspension protocol's reentrancy checks. std.rt.cycle reads this bit.
pub const RUNNING: i32 = 128;

/// A host method's argument (`crates/hd_run_wasmtime/DESIGN.md` §17.4,
/// "Arguments").
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HostArg {
    /// A string, the method's only argument: its bytes cross in the
    /// exchange buffer and its length is the parameter.
    Str,
    /// A scalar, a Wasm parameter of the import.
    Scalar(Val),
    /// A Wasm64 `usize` whose row states an `i32`: the import takes it
    /// wrapped, as the host ABI's scalars stay 32 bits.
    Usize,
    /// A structured value, encoded in the exchange buffer after the ones
    /// before it (`boundary.rs`).
    Buf(LTy),
    /// A local reference to a sequence of numbers that crosses through
    /// `AsSpan` (`module.boundary.sequence`, `module.host.package.c-references`),
    /// for a C provider: its value
    /// is the place's address, which `span_base` and `span_len` (these
    /// instances) take for the elements' address and the length. The
    /// sequence has one owner, so a `&mut` one is written in place.
    Span([hd_base::Hash128; 2]),
}

impl HostArg {
    /// The argument's Wasm values, where an address is of class `ptr`
    /// ([`Val::pointer`]).
    #[must_use]
    pub fn vals(&self, ptr: Val) -> Vec<Val> {
        match self {
            HostArg::Str => vec![ptr, ptr],
            HostArg::Scalar(v) => vec![*v],
            HostArg::Usize => vec![Val::I64],
            HostArg::Buf(b) => b.vals(),
            HostArg::Span(_) => vec![ptr],
        }
    }
}

/// A host leaf's result as its import answers it, always in the buffer
/// (§17.4): nothing; an enum of tags, read as its variant index and its
/// payload's; or any other value, through its decoder.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HostRes {
    Void,
    Tags,
    Buf(LTy),
}

impl HostRes {
    #[must_use]
    pub fn vals(&self) -> Vec<Val> {
        match self {
            HostRes::Void => vec![],
            HostRes::Tags => vec![Val::I32, Val::I32],
            HostRes::Buf(b) => b.vals(),
        }
    }
}

/// Where a leaf frame keeps its arguments: after the handle at
/// [`F_SAVED`], 8-aligned, laid out as one record (`Helper::HostCold`'s
/// `area`).
pub const LEAF_ARGS: u32 = (F_SAVED + 4).next_multiple_of(8);
/// Reserved padding in a host leaf's prefix: a borrowed leaf's argument-drop callback.
/// Other frame kinds do not read it.
#[cfg(feature = "testing")]
pub const BORROWED_DROP: u64 = borrowed_drop(hd_base::WasmTarget::Wasm32);
/// [`BORROWED_DROP`] on target `t`.
#[must_use]
pub const fn borrowed_drop(t: hd_base::WasmTarget) -> u64 {
    match t {
        hd_base::WasmTarget::Wasm32 => 20,
        hd_base::WasmTarget::Wasm64 => F_SAVED as u64 + 4,
    }
}

/// Room for a host leaf, whose record of `values` has at most eight bytes per leaf.
pub fn host_frame_capacity(values: usize) -> u32 {
    LEAF_ARGS + u32::try_from(values).expect("host arguments") * 8
}

/// Sets bits `bits` in the flags of the task in local `t`.
pub fn flags_or(f: &mut Func, t: u32, bits: i32) {
    f.get(t);
    f.get(t);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.or(bits);
    f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
}

/// Defers collector tracing while local 0's frame is executing. A body
/// may materialize a frame from 0, and a nested helper may already have
/// set RUNNING: restore only the previous running bit on every exit.
/// Results already on the Wasm stack are left in place by the stores.
pub fn guard_frame(f: &mut Func) {
    let body = std::mem::take(&mut f.body);
    let origins = f.origins.as_mut().map(std::mem::take);
    let outer = f.origin_at;
    f.origin_at = f.origin_root;
    let [previous, flags] = f.locals([Val::I32, Val::I32]);
    f.get(0);
    f.addr_nonzero();
    f.op(Instruction::If(BlockType::Empty));
    // One load of the flags word: the previous bit, then the word with it.
    f.get(0);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.op(Instruction::LocalTee(flags));
    f.and(RUNNING);
    f.set(previous);
    f.get(flags);
    f.or(RUNNING);
    f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
    f.op(Instruction::End);
    let restore = |f: &mut Func| {
        f.get(0);
        f.addr_nonzero();
        f.op(Instruction::If(BlockType::Empty));
        f.get(0);
        f.get(0);
        f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
        f.and(!RUNNING);
        f.get(previous);
        f.op(Instruction::I32Or);
        f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
        f.op(Instruction::End);
    };
    for (position, ins) in body.into_iter().enumerate() {
        f.origin_at = origins.as_ref().and_then(|o| o[position]);
        if matches!(ins, Ins::Op(Instruction::Return)) {
            restore(f);
        }
        f.push(ins);
    }
    f.origin_at = f.origin_root;
    restore(f);
    f.origin_at = outer;
}

/// Adds `by` to the `abandon()` depth.
pub fn abandon_by(f: &mut Func, by: i32) {
    f.global_get(Global::Aband);
    f.add(by);
    f.global_set(Global::Aband);
}

/// Scalar storage after the stable addressable-cell region of a task.
#[cfg_attr(feature = "testing", derive(Debug))]
pub(crate) struct FrameSpill {
    pub start: u32,
    pub size: u32,
    pub row: Vec<u32>,
    pub reason: Option<hd_tir::own::Reason>,
    pub origin: Option<(String, u32, usize)>,
    pub names_counts: bool,
}

/// A waker node owns its waiter-edge storage, with weak parent targets:
/// the edge list's address, its registry slot, then its ready bits.
#[cfg(feature = "testing")]
pub const W_READY: u64 = w_ready(hd_base::WasmTarget::Wasm32);
/// [`W_READY`] on target `t`.
#[must_use]
pub const fn w_ready(t: hd_base::WasmTarget) -> u64 {
    w_slot(t) + 4
}
/// [`W_SLOT`] on target `t`.
#[must_use]
pub const fn w_slot(t: hd_base::WasmTarget) -> u64 {
    t.ptr_bytes() as u64
}

#[cfg(feature = "testing")]
pub const W_SLOT: u64 = w_slot(hd_base::WasmTarget::Wasm32);

/// `std.thread`'s wait for its thread's end (`module.rt.thread.running`):
/// a leaf of `hd:rt` `thread_watch(address, seen)`, whose host waits off
/// this thread until the word at `address` no longer holds `seen`, and
/// whose cancel ends that wait. The address is the target's address
/// class (`ptr`), as Emscripten's `MEMORY64` widens a pointer argument;
/// `seen` is a 32-bit word on every target. Cost: one frame and one host
/// operation.
pub fn thread_watch(ptr: Val) -> Helper {
    let word = |offset, val: Val, bytes| Leaf {
        offset,
        val,
        bytes,
        signed: false,
    };
    // An address is 8 bytes as an `i64`, 4 as an `i32`.
    let wide: u8 = if ptr == Val::I64 { 8 } else { 4 };
    let seen = u32::from(wide);
    Helper::HostCold {
        module: "hd:rt".to_owned(),
        method: "thread_watch".to_owned(),
        args: vec![HostArg::Scalar(ptr), HostArg::Scalar(Val::I32)],
        area: Elem {
            size: seen + 4,
            leaves: vec![word(0, ptr, wide), word(seen, Val::I32, 4)],
            counted: crate::rt::Counted::None,
            parts: Vec::new(),
            cyclic: false,
            leaf: false,
        },
        counts: Box::default(),
        res: HostRes::Void,
    }
}
