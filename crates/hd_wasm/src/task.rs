//! The task runtime of suspending code (`crates/hd_wasm/DESIGN.md`
//! §23.21, job 13): the frame's task prefix and flags, the runtime checks
//! of a poll and a cancel, the wake table, the host's leaf frames, and the
//! entry's driver of a suspending root. These implement the task
//! protocol of §14 over linear memory.

use crate::Reads as _;
use crate::op::Op as Instruction;
use hd_base::Hash128;
use wasm_encoder::BlockType;

use crate::boundary::LTy;
use crate::layout::{Leaf, LeafOps as _};
use crate::module::{BUF, Func, Global, HEADER, HEAP, Import, Ins, Module, Part, Sym, Val, mem};
use crate::rt::Helper;
use crate::rt::{Elem, HostCounts};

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

/// What `hd.poll` returns for a root that ended cancelled once its
/// cleanup ran to its end; one less when a part of it was cut short.
pub const CANCELLED_END: i32 = -2;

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
// Host leaves do not use a resume state or an owned child. A borrowed leaf
// uses those words for its live registration, which cannot outlive the drive.
// On Wasm64 the link, an address, takes the child's 8 bytes, the ready word
// the state's, and the drop callback the pad after the handle.
const fn blocking_next(t: hd_base::WasmTarget) -> u64 {
    match t {
        hd_base::WasmTarget::Wasm32 => F_STATE,
        hd_base::WasmTarget::Wasm64 => F_CHILD,
    }
}
const fn blocking_ready(t: hd_base::WasmTarget) -> u64 {
    match t {
        hd_base::WasmTarget::Wasm32 => F_CHILD,
        hd_base::WasmTarget::Wasm64 => F_STATE,
    }
}
/// [`BORROWED_DROP`] on target `t`.
#[must_use]
pub const fn borrowed_drop(t: hd_base::WasmTarget) -> u64 {
    match t {
        hd_base::WasmTarget::Wasm32 => 20,
        hd_base::WasmTarget::Wasm64 => F_SAVED as u64 + 4,
    }
}
const HOST_BORROWED: i32 = 256;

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

/// Pushes whether the task in local `t` has any of `bits`.
fn flags_any(f: &mut Func, t: u32, bits: i32) {
    f.get(t);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.and(bits);
}

/// A new counted object of `size` payload bytes, zeroed, with release
/// glue `drop` (none for `None`), in a fresh local of `f`. A frame that
/// takes part in cycle collection (`cyclic`, and glue) is tagged for the
/// collector ([`Helper::Opaque`]), which enters it only while its saved
/// slots are stable.
pub fn new_zeroed(f: &mut Func, m: &Module, size: u32, drop: Option<Sym>, cyclic: bool) -> u32 {
    let new = crate::rt::new_helper(m, None, cyclic && drop.is_some());
    new_zeroed_with(f, size, drop, cyclic, new)
}

/// [`new_zeroed`] through allocation helper `new`, [`Helper::New`] or
/// [`Helper::NewFixed`] of `size`.
fn new_zeroed_with(f: &mut Func, size: u32, drop: Option<Sym>, cyclic: bool, new: Helper) -> u32 {
    let at = f.local(f.ptr());
    f.addr_const(u64::from(size));
    let tagged = drop.is_some() && cyclic;
    crate::rt::push_desc(f, drop, cyclic);
    f.helper(new);
    f.set(at);
    if tagged {
        f.get(at);
        f.helper(Helper::Opaque);
    }
    f.get(at);
    f.i32(0);
    f.addr_const(u64::from(size));
    f.push(crate::bulk::fill(HEAP));
    at
}

/// Cancel entry points are not dependencies until a reachable operation or
/// exported entry can use them. The zeroed frame needs no slot otherwise.
fn cancel_slot(f: &mut Func, m: &Module, frame: u32, cancel: Sym) {
    if m.cancellable {
        f.get(frame);
        f.table_slot(cancel);
        f.op(Instruction::I32Store(mem(HEAP, F_CANCEL, 2)));
    }
}

/// Pushes parameter 1, a list's task count (`usize`), as the `i32` the
/// combinator frames count in. On Wasm64 a count past `u32::MAX` would
/// need 2^32 frames of at least 32 bytes each, 128 GiB, before the list's
/// own 32 GiB: it is `heap-exhausted`, not truncated.
fn task_count(f: &mut Func) {
    if f.target == hd_base::WasmTarget::Wasm64 {
        f.get(1);
        f.op(Instruction::I64Const(32));
        f.op(Instruction::I64ShrU);
        f.op(Instruction::I64Eqz);
        f.op(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        panic(
            f,
            "heap-exhausted: a combinator's task list does not fit the heap",
        );
        f.op(Instruction::End);
    }
    f.get(1);
    f.narrow_addr();
}

fn panic(f: &mut Func, msg: &str) {
    f.helper(Helper::Panic(msg.into()));
}

const REENTRANT: &str =
    "suspension-reentrant-poll: a suspension was polled or cancelled while active";
const INVALID: &str = "suspension-invalid-state: a completed suspension was polled";

/// The helpers of this module, which [`crate::rt::helper`] sends here.
pub fn helper(h: &Helper, m: &mut Module) -> Func {
    let mut f = match h {
        Helper::Frame(key) => frame(*key, m),
        Helper::FrameEnsure(key) => ensure_frame(*key, m),
        Helper::PollCheck => poll_check(m),
        Helper::CancelCheck => cancel_check(m),
        Helper::CancelEnter => {
            let mut f = m.func("rt:cancel_enter", vec![], vec![Val::I32]);
            f.global_get(Global::AbSeen);
            f.i32(0);
            f.global_set(Global::AbSeen);
            f
        }
        Helper::CancelLeave => cancel_leave(m),
        Helper::CancelChild => cancel_child(m),
        Helper::WakeMark => wake_mark(m),
        Helper::WakeTake => wake_take(m),
        Helper::WakeSlot => wake_slot(m),
        Helper::WakeRegister => wake_register(m),
        Helper::WakeRemove => wake_remove(m),
        Helper::WakeSignal => wake_signal(m),
        Helper::WakerNew => waker_new(m),
        Helper::WakerParent => waker_parent(m),
        Helper::WakerSlot => waker_slot(m),
        Helper::WakerLive => waker_live(m),
        Helper::WakerDrop => waker_drop(m),
        // No node can be registered without a reachable WakerNew. Keep
        // host-only suspensions from linking the weak registry machinery.
        Helper::WakeLink if !m.wakers => m.func("rt:wake_link", wake_link_params(m), vec![]),
        Helper::WakeNotify if !m.wakers => m.func("rt:wake_notify", vec![m.ptr()], vec![]),
        Helper::WakeLink => wake_link(m),
        Helper::WakeNotify => wake_notify(m),
        Helper::HostCold {
            module,
            method,
            args,
            area,
            counts,
            res,
        } => host_cold(
            m,
            &HostLeaf {
                module,
                method,
                args,
                area,
                counts,
                res,
            },
        ),
        Helper::HostPoll {
            blocking,
            module,
            method,
            args,
            area,
            res,
        } => host_poll(m, *blocking, module, method, args, area, res),
        Helper::HostCancel => host_cancel(m),
        Helper::HostDrive {
            blocking,
            module,
            method,
            args,
            area,
            counts,
            res,
        } => host_drive(
            m,
            *blocking,
            &HostLeaf {
                module,
                method,
                args,
                area,
                counts,
                res,
            },
        ),
        Helper::Drive {
            blocking,
            cold,
            params,
            results,
        } => drive(m, *blocking, cold, params, results),
        Helper::HostCall {
            module,
            method,
            args,
            result,
            owned,
        } => crate::boundary::host_call(m, module, method, args, result, owned.as_ref()),
        Helper::EntryCancel { abandon } => {
            let mut f = m.func("rt:entry_cancel", vec![], vec![]);
            let root = f.local(m.ptr());
            f.global_get(Global::Root);
            f.set(root);
            f.get(root);
            f.addr_nonzero();
            f.op(Instruction::If(BlockType::Empty));
            if *abandon {
                abandon_by(&mut f, 1);
            }
            f.get(root);
            f.get(root);
            f.op(Instruction::I32Load(mem(HEAP, F_CANCEL, 2)));
            f.call_indirect(vec![m.ptr()], vec![]);
            if *abandon {
                abandon_by(&mut f, -1);
            }
            f.op(Instruction::End);
            f
        }
        Helper::ChildDrop => child_drop(m),
        Helper::CleanupCold => cleanup_cold(m),
        Helper::CleanupPoll => cleanup_poll(m),
        Helper::CleanupCancel => cleanup_cancel(m),
        Helper::PendingCold { results } => pending_cold(m, results),
        Helper::PendingPoll { results } => pending_poll(m, results),
        Helper::PendingCancel => {
            let mut f = m.func("rt:pending_cancel", vec![m.ptr()], vec![]);
            f.get(0);
            f.helper(Helper::CancelCheck);
            f.op(Instruction::Drop);
            f
        }
        Helper::WaitCell => wait_cell(m),
        Helper::WaitCold => wait_cold(m),
        Helper::WaitPoll => wait_poll(m),
        Helper::WaitSignal => wait_signal(m),
        Helper::IdleHook => idle_hook(m),
        Helper::IdleWake => idle_wake(m),
        Helper::IdleBlock => idle_block(m),
        Helper::Race {
            part,
            results,
            counted,
        } => match part {
            0 => race_cold(m, results, counted),
            1 => race_poll(m, results),
            _ => race_cancel(m),
        },
        Helper::RaceDrop { results, counted } => race_drop(m, results, counted),
        Helper::All { part, elem } => match part {
            0 => all_cold(m, elem),
            1 => all_poll(m, elem),
            2 => all_cancel(m, elem),
            3 => all_drop(m, elem),
            4 => all_node_poll(m, elem),
            _ => all_init(m),
        },
        other => unreachable!("not a task helper: {other:?}"),
    };
    if matches!(
        h,
        Helper::HostPoll { .. }
            | Helper::HostCancel
            | Helper::CleanupPoll
            | Helper::CleanupCancel
            | Helper::PendingPoll { .. }
            | Helper::PendingCancel
            | Helper::WaitPoll
            | Helper::Race { part: 1 | 2, .. }
            | Helper::All { part: 1 | 2, .. }
    ) {
        guard_frame(&mut f);
    }
    #[cfg(feature = "checked-report")]
    match h {
        Helper::WakerNew | Helper::Race { part: 0, .. } => crate::rt::checked_kind(&mut f, m, 4),
        Helper::Frame(_)
        | Helper::HostCold { .. }
        | Helper::CleanupCold
        | Helper::All { part: 0, .. }
        | Helper::PendingCold { .. }
        | Helper::WaitCold => crate::rt::checked_kind(&mut f, m, 3),
        Helper::WaitCell => crate::rt::checked_kind(&mut f, m, 4),
        _ => {}
    }
    f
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

/// One allocation/migration/provider-acquisition helper per instance.
/// Addressable cells remain at their original heap addresses.
fn ensure_frame(key: Hash128, m: &Module) -> Func {
    let mut f = m.func(
        "rt:frame_ensure",
        vec![m.ptr(), m.ptr(), Val::I32, Val::I32],
        vec![m.ptr(), Val::I32],
    );
    if let Some(spill) = m.frame_spills.get(&key) {
        f.names_counts = spill.names_counts;
        f.reason = spill.reason;
        if let Some((item, root, len)) = &spill.origin {
            f.origins = Some(Vec::new());
            f.set_origin_source_len(*len);
            f.origin_item = Some(item.clone());
            f.origin_root = Some(*root);
            f.origin_at = f.origin_root;
        }
        f.get(0);
        f.addr(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        f.helper(Helper::Frame(key));
        f.set(0);
        flags_or(&mut f, 0, RUNNING);
        f.get(0);
        f.addr_add(spill.start);
        f.get(1);
        f.addr_const(u64::from(spill.size - spill.start));
        f.push(crate::bulk::copy(HEAP, HEAP));
        f.i32(1);
        f.set(2);
        f.op(Instruction::End);
        // Cold construction already acquired these counts. A frame made
        // for addressable slots acquires them only when handed out.
        f.get(3);
        f.get(2);
        f.op(Instruction::I32And);
        f.op(Instruction::If(BlockType::Empty));
        for &at in &spill.row {
            f.get(0);
            f.addr_load(u64::from(at));
            f.count_call(
                Sym::Inst(m.runtime.retain),
                crate::views::CountAction::Retain,
            );
        }
        f.i32(0);
        f.set(2);
        f.op(Instruction::End);
    }
    f.get(0);
    f.get(2);
    f
}

/// [`Helper::Frame`]: a new frame of suspending instance `key`, zeroed,
/// with its poll and cancel.
fn frame(key: Hash128, m: &Module) -> Func {
    let size = m.frames.get(&key).copied().unwrap_or(F_SAVED);
    let mut f = m.func("rt:frame", vec![], vec![m.ptr()]);
    // What a suspending body's frame saves is not known here, so it takes
    // part in cycle collection (§23.28).
    // Its size is known here, so it takes its size class's allocation
    // directly, as a value of known size does: every suspending call that
    // makes a frame, and every awaiter whose slots make one (#1707), pays
    // the class's free-list pop, not the generic allocator's size search.
    let new = if m.runtime.checked.is_none() && size + HEADER <= 2048 {
        crate::rt::new_helper(m, Some(size), true)
    } else {
        crate::rt::new_helper(m, None, true)
    };
    let at = new_zeroed_with(&mut f, size, Some(Sym::Part(key, Part::Drop)), true, new);
    f.get(at);
    f.table_slot(Sym::Part(key, Part::Poll));
    f.op(Instruction::I32Store(mem(HEAP, F_POLL, 2)));
    let cancel = if m.ready.contains(&key) {
        Sym::Helper(Helper::PendingCancel)
    } else {
        Sym::Part(key, Part::Cancel)
    };
    cancel_slot(&mut f, m, at, cancel);
    f.get(at);
    f
}

/// [`Helper::PollCheck`] (`crates/hd_wasm/DESIGN.md` §14.3, §14.6):
/// whether the poll answers Pending at once. An active frame is a
/// re-entrant poll and a completed one an invalid state, both panics; a
/// cancelled one answers Pending, and a poll of one that still unwinds
/// continues its cleanup.
fn poll_check(m: &Module) -> Func {
    let mut f = m.func("rt:poll_check", vec![m.ptr()], vec![Val::I32]);
    flags_any(&mut f, 0, ACTIVE);
    f.op(Instruction::If(BlockType::Empty));
    panic(&mut f, REENTRANT);
    f.op(Instruction::End);
    flags_any(&mut f, 0, DONE);
    f.op(Instruction::If(BlockType::Empty));
    panic(&mut f, INVALID);
    f.op(Instruction::End);
    if !m.cancellable {
        f.i32(0);
        return f;
    }
    flags_any(&mut f, 0, CANCELLED);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    flags_any(&mut f, 0, UNWINDING);
    f.op(Instruction::If(BlockType::Empty));
    f.get(0);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_CANCEL, 2)));
    f.call_indirect(vec![m.ptr()], vec![]);
    f.op(Instruction::End);
    f.i32(1);
    f
}

/// [`Helper::CancelCheck`] (`crates/hd_wasm/DESIGN.md` §14.6): whether
/// the cancel goes on. An active frame panics; a done one, or a cancelled
/// one that no longer unwinds, is left as it is; any other is marked
/// cancelled, and abandoned under `abandon()`.
fn cancel_check(m: &Module) -> Func {
    let mut f = m.func("rt:cancel_check", vec![m.ptr()], vec![Val::I32]);
    let flags = f.local(Val::I32);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.set(flags);
    f.get(flags);
    f.and(ACTIVE);
    f.op(Instruction::If(BlockType::Empty));
    panic(&mut f, REENTRANT);
    f.op(Instruction::End);
    f.get(flags);
    f.and(UNWINDING);
    f.op(Instruction::I32Eqz);
    f.get(flags);
    f.and(DONE | CANCELLED);
    f.i32(0);
    f.op(Instruction::I32Ne);
    f.op(Instruction::I32And);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.get(0);
    f.get(flags);
    f.or(CANCELLED);
    f.global_get(Global::Aband);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::I32Eqz);
    f.mul(ABANDONED);
    f.op(Instruction::I32Or);
    f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
    f.i32(1);
    f
}

/// [`Helper::CancelChild`]: one copy of what each point's cancellation
/// did inline: the cancel bracket around the child's cancel.
fn cancel_child(m: &mut Module) -> Func {
    let mut f = m.func("rt:cancel_child", vec![m.ptr()], vec![Val::I32]);
    let [seen, c, wait] = f.locals([Val::I32, m.ptr(), Val::I32]);
    f.helper(Helper::CancelEnter);
    f.set(seen);
    f.get(0);
    f.addr_load(F_CHILD);
    f.set(c);
    f.get(c);
    f.addr_nonzero();
    f.op(Instruction::If(BlockType::Empty));
    f.get(c);
    f.get(c);
    f.op(Instruction::I32Load(mem(HEAP, F_CANCEL, 2)));
    f.call_indirect(vec![m.ptr()], vec![]);
    f.get(c);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.and(UNWINDING);
    f.set(wait);
    f.op(Instruction::End);
    f.get(0);
    f.get(seen);
    f.helper(Helper::CancelLeave);
    f.get(wait);
    f
}

/// [`Helper::CancelLeave`]: the `ABANDONED` bits that the frame's cancels
/// saw mark it (`req.abandon.carry`); then `abseen` holds the bits seen
/// before with the frame's own.
fn cancel_leave(m: &Module) -> Func {
    let mut f = m.func("rt:cancel_leave", vec![m.ptr(), Val::I32], vec![]);
    f.get(0);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.global_get(Global::AbSeen);
    f.and(ABANDONED);
    f.op(Instruction::I32Or);
    f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
    f.get(1);
    flags_any(&mut f, 0, ABANDONED);
    f.op(Instruction::I32Or);
    f.global_set(Global::AbSeen);
    f
}

/// The wake table's slot of handle `h` (a local): its low 20 bits.
fn slot(f: &mut Func, h: u32) {
    f.get(h);
    f.and(0xF_FFFF);
}

/// A wake registration holds the completed handle, registered handle,
/// counted waiter list and one reserved word. Generations are compared in full.
/// On Wasm64 the list address takes the reserved word as well.
const WAKE_STRIDE: i32 = 16;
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
/// A waker node's size.
const fn node_size(t: hd_base::WasmTarget) -> u32 {
    t.ptr_bytes() as u32 + 8
}

/// Registry rows are weak: address, generation, next free slot. Slot zero
/// is null; a node's spare word records its one-based registry slot.
const fn node_stride(t: hd_base::WasmTarget) -> i32 {
    t.ptr_bytes() as i32 + 8
}
/// A registry row's generation, after its address.
const fn row_generation(t: hd_base::WasmTarget) -> u64 {
    t.ptr_bytes() as u64
}
/// A registry row's next free slot.
const fn row_next(t: hd_base::WasmTarget) -> u64 {
    row_generation(t) + 4
}
#[cfg(feature = "testing")]
pub const W_SLOT: u64 = w_slot(hd_base::WasmTarget::Wasm32);

/// A waiter edge: target slot and generation, the next edge's address,
/// then the child bits.
const EDGE_NEXT: u32 = 8;
const fn edge_bits(t: hd_base::WasmTarget) -> u64 {
    (EDGE_NEXT + t.ptr_bytes() as u32) as u64
}
const fn edge_size(t: hd_base::WasmTarget) -> u32 {
    (EDGE_NEXT + t.ptr_bytes() as u32 + 4).next_multiple_of(8)
}

fn node_address(f: &mut Func, id: u32) {
    let stride = node_stride(f.target);
    f.global_get(Global::NodeTab);
    f.get(id);
    f.sub(1);
    f.mul(stride);
    f.widen_addr();
    f.addr(Instruction::I32Add);
}

/// Grow only for a fresh slot; existing weak handles use `waker_live` and
/// never allocate or read freed node memory.
fn waker_slot(m: &Module) -> Func {
    let mut f = m.func("rt:waker_slot", vec![Val::I32], vec![m.ptr()]);
    let cap = f.local(Val::I32);
    f.get(0);
    f.global_get(Global::NodeCap);
    f.op(Instruction::I32GtU);
    f.op(Instruction::If(BlockType::Empty));
    f.get(0);
    f.mul(2);
    f.add(16);
    f.set(cap);
    crate::rt::grow_table(
        m,
        &mut f,
        [Global::NodeTab, Global::NodeCap],
        cap,
        node_stride(m.target()),
    );
    f.op(Instruction::End);
    node_address(&mut f, 0);
    f
}

/// Resolve a weak handle before touching the target, including in checked
/// quarantine. The registry itself outlives all its registered objects.
fn waker_live(m: &Module) -> Func {
    let t = m.target();
    let mut f = m.func("rt:waker_live", vec![Val::I32; 2], vec![m.ptr()]);
    let at = f.local(m.ptr());
    f.get(0);
    f.op(Instruction::I32Eqz);
    f.get(0);
    f.global_get(Global::NodeLen);
    f.op(Instruction::I32GtU);
    f.op(Instruction::I32Or);
    f.op(Instruction::If(BlockType::Empty));
    f.addr_const(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    node_address(&mut f, 0);
    f.set(at);
    f.get(at);
    f.op(Instruction::I32Load(mem(HEAP, row_generation(t), 2)));
    f.get(1);
    f.op(Instruction::I32Eq);
    f.op(Instruction::If(BlockType::Result(
        crate::module::WasmVal::wasm(m.ptr()),
    )));
    f.get(at);
    f.addr_load(0);
    f.op(Instruction::Else);
    f.addr_const(0);
    f.op(Instruction::End);
    f
}

/// Invalidate before dropping edge storage. A generation never wraps:
/// the exhausted slot is retired, so no stale handle can become live.
fn waker_drop(m: &Module) -> Func {
    let t = m.target();
    let mut f = m.func("rt:waker_drop", vec![m.ptr()], vec![]);
    let [id, at, generation] = f.locals([Val::I32, m.ptr(), Val::I32]);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, w_slot(t), 2)));
    f.set(id);
    node_address(&mut f, id);
    f.set(at);
    f.get(at);
    f.addr_const(0);
    f.addr_store(0);
    f.get(at);
    f.op(Instruction::I32Load(mem(HEAP, row_generation(t), 2)));
    f.set(generation);
    f.get(generation);
    f.i32(-1);
    f.op(Instruction::I32Ne);
    f.op(Instruction::If(BlockType::Empty));
    f.get(at);
    f.get(generation);
    f.add(1);
    f.op(Instruction::I32Store(mem(HEAP, row_generation(t), 2)));
    f.get(at);
    f.global_get(Global::NodeFree);
    f.op(Instruction::I32Store(mem(HEAP, row_next(t), 2)));
    f.get(id);
    f.global_set(Global::NodeFree);
    f.op(Instruction::End);
    f.get(0);
    f.addr_load(0);
    f.helper(Helper::ReleaseRef);
    f
}

/// [`Helper::WakeSlot`]: grows the general registration table before a
/// registration. Allocating once per capacity keeps lookup O(1).
fn wake_slot(m: &Module) -> Func {
    let mut f = m.func("rt:wake_slot", vec![Val::I32], vec![m.ptr()]);
    let cap = f.local(Val::I32);
    slot(&mut f, 0);
    f.global_get(Global::WakeCap);
    f.op(Instruction::I32GeU);
    f.op(Instruction::If(BlockType::Empty));
    slot(&mut f, 0);
    f.mul(2);
    f.add(16);
    f.set(cap);
    crate::rt::grow_table(
        m,
        &mut f,
        [Global::WakeTab, Global::WakeCap],
        cap,
        WAKE_STRIDE,
    );
    f.op(Instruction::End);
    wake_address(&mut f, 0);
    f
}

/// A registration's waiter list, after its two handles.
const WAKE_LIST: u32 = 8;

fn wake_address(f: &mut Func, h: u32) {
    f.global_get(Global::WakeTab);
    slot(f, h);
    f.mul(WAKE_STRIDE);
    f.widen_addr();
    f.addr(Instruction::I32Add);
}

/// Register only storage whose synchronous Wasm invocation remains active.
fn blocking_wake_register(f: &mut Func, frame: u32) {
    f.get(frame);
    f.global_get(Global::BlockingWakes);
    f.addr_store(blocking_next(f.target));
    f.get(frame);
    f.global_set(Global::BlockingWakes);
}

/// Remove by address, including a cancelled outer drive below a nested one.
fn blocking_wake_remove(f: &mut Func, frame: u32) {
    let t = f.target;
    let p = f.ptr();
    let [previous, at, next] = f.locals([p, p, p]);
    f.global_get(Global::BlockingWakes);
    f.set(at);
    f.op(Instruction::Block(BlockType::Empty));
    f.op(Instruction::Loop(BlockType::Empty));
    f.get(at);
    f.addr(Instruction::I32Eqz);
    f.op(Instruction::BrIf(1));
    f.get(at);
    f.addr_load(blocking_next(t));
    f.set(next);
    f.get(at);
    f.get(frame);
    f.addr(Instruction::I32Eq);
    f.op(Instruction::If(BlockType::Empty));
    f.get(previous);
    f.addr_nonzero();
    f.op(Instruction::If(BlockType::Empty));
    f.get(previous);
    f.get(next);
    f.addr_store(blocking_next(t));
    f.op(Instruction::Else);
    f.get(next);
    f.global_set(Global::BlockingWakes);
    f.op(Instruction::End);
    f.get(at);
    f.addr_const(0);
    f.addr_store(blocking_next(t));
    f.get(at);
    f.i32(0);
    f.op(Instruction::I32Store(mem(HEAP, blocking_ready(t), 2)));
    f.op(Instruction::Br(2));
    f.op(Instruction::End);
    f.get(at);
    f.set(previous);
    f.get(next);
    f.set(at);
    f.op(Instruction::Br(0));
    f.op(Instruction::End);
    f.op(Instruction::End);
}

fn blocking_wake_mark(f: &mut Func, handle: u32) {
    let t = f.target;
    let at = f.local(f.ptr());
    f.global_get(Global::BlockingWakes);
    f.set(at);
    f.while_nonzero(at, |f| {
        f.get(at);
        f.op(Instruction::I32Load(mem(HEAP, u64::from(F_SAVED), 2)));
        f.get(handle);
        f.op(Instruction::I32Eq);
        f.op(Instruction::If(BlockType::Empty));
        f.get(at);
        f.i32(1);
        f.op(Instruction::I32Store(mem(HEAP, blocking_ready(t), 2)));
        f.op(Instruction::End);
        f.get(at);
        f.addr_load(blocking_next(t));
        f.set(at);
    });
}

/// [`Helper::WakeSignal`]: a wake follows only its enclosing waiters,
/// marking their child bits, never polling a sibling.
fn wake_signal(m: &Module) -> Func {
    let ready = w_ready(m.target());
    let mut f = m.func("rt:wake_signal", vec![m.ptr(), Val::I32], vec![]);
    f.get(0);
    f.addr(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.get(0);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, ready, 2)));
    f.get(1);
    f.op(Instruction::I32Or);
    f.op(Instruction::I32Store(mem(HEAP, ready, 2)));
    f.get(0);
    f.addr_load(0);
    f.helper(Helper::WakeNotify);
    f
}

/// Shared cancellation cleanups can have several awaiters. Each edge
/// stores a weak (slot, generation) target, next owned edge, and bits.
fn wake_link(m: &Module) -> Func {
    #[cfg(not(feature = "checked-report"))]
    let _ = m;
    let t = m.target();
    let bits = edge_bits(t);
    let mut f = m.func("rt:wake_link", wake_link_params(m), vec![]);
    let p = m.ptr();
    let [edge, id, generation, at, stale] = f.locals([p, Val::I32, Val::I32, p, p]);
    f.get(1);
    f.addr(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.get(1);
    f.op(Instruction::I32Load(mem(HEAP, w_slot(t), 2)));
    f.set(id);
    node_address(&mut f, id);
    f.set(at);
    f.get(at);
    f.op(Instruction::I32Load(mem(HEAP, row_generation(t), 2)));
    f.set(generation);
    f.get(0);
    f.addr_load(0);
    f.set(edge);
    f.while_nonzero(edge, |f| {
        f.get(edge);
        f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
        f.get(id);
        f.op(Instruction::I32Eq);
        f.get(edge);
        f.op(Instruction::I32Load(mem(HEAP, 4, 2)));
        f.get(generation);
        f.op(Instruction::I32Eq);
        f.op(Instruction::I32And);
        f.op(Instruction::If(BlockType::Empty));
        f.get(edge);
        f.get(edge);
        f.op(Instruction::I32Load(mem(HEAP, bits, 2)));
        f.get(2);
        f.op(Instruction::I32Or);
        f.op(Instruction::I32Store(mem(HEAP, bits, 2)));
        f.op(Instruction::Return);
        f.op(Instruction::End);
        // Remember stale storage, but find an existing live target first.
        f.get(edge);
        f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
        f.get(edge);
        f.op(Instruction::I32Load(mem(HEAP, 4, 2)));
        f.helper(Helper::WakerLive);
        f.addr(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        f.get(stale);
        f.addr(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        f.get(edge);
        f.set(stale);
        f.op(Instruction::End);
        f.op(Instruction::End);
        f.get(edge);
        f.addr_load(u64::from(EDGE_NEXT));
        f.set(edge);
    });
    f.get(stale);
    f.addr_nonzero();
    f.op(Instruction::If(BlockType::Empty));
    store_waiter(&mut f, stale, id, generation);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.addr_const(u64::from(edge_size(t)));
    crate::rt::push_desc(
        &mut f,
        Some(Sym::Helper(Helper::DropParts {
            leaves: vec![Leaf {
                offset: EDGE_NEXT,
                val: p,
                bytes: t.ptr_bytes(),
                signed: false,
            }],
            parts: vec![(0, ADDRESS)],
        })),
        false,
    );
    f.helper(Helper::New);
    f.set(edge);
    #[cfg(feature = "checked-report")]
    crate::rt::checked_kind(&mut f, m, 4);
    store_waiter(&mut f, edge, id, generation);
    // The previous head's count moves into this edge.
    f.get(edge);
    f.get(0);
    f.addr_load(0);
    f.addr_store(u64::from(EDGE_NEXT));
    f.get(0);
    f.get(edge);
    f.addr_store(0);
    f
}

/// `rt:wake_link`'s parameters: the cell of an edge list, the node, the bits.
fn wake_link_params(m: &Module) -> Vec<Val> {
    vec![m.ptr(), m.ptr(), Val::I32]
}

fn store_waiter(f: &mut Func, edge: u32, id: u32, generation: u32) {
    for (off, value) in [(0, id), (4, generation), (edge_bits(f.target), 2)] {
        f.get(edge);
        f.get(value);
        f.op(Instruction::I32Store(mem(HEAP, off, 2)));
    }
}

fn wake_notify(m: &Module) -> Func {
    let bits = edge_bits(m.target());
    let mut f = m.func("rt:wake_notify", vec![m.ptr()], vec![]);
    let node = f.local(m.ptr());
    f.while_nonzero(0, |f| {
        f.get(0);
        f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
        f.get(0);
        f.op(Instruction::I32Load(mem(HEAP, 4, 2)));
        f.helper(Helper::WakerLive);
        f.set(node);
        f.get(node);
        f.addr_nonzero();
        f.op(Instruction::If(BlockType::Empty));
        f.get(node);
        f.get(0);
        f.op(Instruction::I32Load(mem(HEAP, bits, 2)));
        f.helper(Helper::WakeSignal);
        f.op(Instruction::End);
        f.get(0);
        f.addr_load(u64::from(EDGE_NEXT));
        f.set(0);
    });
    f
}

fn waker_parent(m: &Module) -> Func {
    let mut f = m.func("rt:waker_parent", vec![m.ptr()], vec![]);
    f.get(0);
    f.global_get(Global::Waker);
    f.global_get(Global::WakeBit);
    f.helper(Helper::WakeLink);
    f
}

fn waker_new(m: &Module) -> Func {
    let t = m.target();
    let mut f = m.func("rt:waker_new", vec![Val::I32], vec![m.ptr()]);
    let node = new_zeroed(
        &mut f,
        m,
        node_size(t),
        Some(Sym::Helper(Helper::WakerDrop)),
        false,
    );
    let [id, at] = f.locals([Val::I32, m.ptr()]);
    f.global_get(Global::NodeFree);
    f.set(id);
    f.get(id);
    f.op(Instruction::If(BlockType::Empty));
    f.get(id);
    f.helper(Helper::WakerSlot);
    f.set(at);
    f.get(at);
    f.op(Instruction::I32Load(mem(HEAP, row_next(t), 2)));
    f.global_set(Global::NodeFree);
    f.op(Instruction::Else);
    f.global_get(Global::NodeLen);
    f.add(1);
    f.set(id);
    f.get(id);
    f.global_set(Global::NodeLen);
    f.get(id);
    f.helper(Helper::WakerSlot);
    f.set(at);
    f.get(at);
    f.i32(1);
    f.op(Instruction::I32Store(mem(HEAP, row_generation(t), 2)));
    f.op(Instruction::End);
    f.get(at);
    f.get(node);
    f.addr_store(0);
    f.get(node);
    f.get(id);
    f.op(Instruction::I32Store(mem(HEAP, w_slot(t), 2)));
    f.get(node);
    f.helper(Helper::WakerParent);
    f.get(node);
    f.get(0);
    f.op(Instruction::I32Store(mem(HEAP, w_ready(t), 2)));
    f.get(node);
    f
}

fn wake_register(m: &Module) -> Func {
    let mut f = m.func("rt:wake_register", vec![Val::I32], vec![]);
    let at = f.local(m.ptr());
    f.get(0);
    f.helper(Helper::WakeSlot);
    f.set(at);
    f.get(at);
    f.op(Instruction::I32Load(mem(HEAP, 4, 2)));
    f.get(0);
    f.op(Instruction::I32Ne);
    f.op(Instruction::If(BlockType::Empty));
    f.get(at);
    f.addr_load(u64::from(WAKE_LIST));
    f.helper(Helper::ReleaseRef);
    f.get(at);
    f.addr_const(0);
    f.addr_store(u64::from(WAKE_LIST));
    f.get(at);
    f.get(0);
    f.op(Instruction::I32Store(mem(HEAP, 4, 2)));
    f.op(Instruction::End);
    f.get(at);
    f.addr_add(WAKE_LIST);
    f.global_get(Global::Waker);
    f.global_get(Global::WakeBit);
    f.helper(Helper::WakeLink);
    f
}

/// Remove only the registered generation. A late wake cannot touch a
/// released node or an unrelated new occupant of the same host slot.
fn wake_remove(m: &Module) -> Func {
    let mut f = m.func("rt:wake_remove", vec![Val::I32], vec![]);
    let at = f.local(m.ptr());
    slot(&mut f, 0);
    f.global_get(Global::WakeCap);
    f.op(Instruction::I32GeU);
    f.op(Instruction::If(BlockType::Empty));
    f.op(Instruction::Return);
    f.op(Instruction::End);
    wake_address(&mut f, 0);
    f.set(at);
    f.get(at);
    f.op(Instruction::I32Load(mem(HEAP, 4, 2)));
    f.get(0);
    f.op(Instruction::I32Eq);
    f.op(Instruction::If(BlockType::Empty));
    f.get(at);
    f.addr_load(u64::from(WAKE_LIST));
    f.helper(Helper::ReleaseRef);
    f.get(at);
    f.i32(0);
    f.op(Instruction::I32Store(mem(HEAP, 4, 2)));
    // The list and the reserved word: one address word on Wasm64.
    f.get(at);
    f.addr_const(0);
    f.addr_store(u64::from(WAKE_LIST));
    if m.target() == hd_base::WasmTarget::Wasm32 {
        f.get(at);
        f.i32(0);
        f.op(Instruction::I32Store(mem(HEAP, 12, 2)));
    }
    f.op(Instruction::End);
    f
}

/// [`Helper::WakeMark`] (`hd.wake(n)`): record completions, and mark the
/// child named by each live registration plus its enclosing parents.
fn wake_mark(m: &Module) -> Func {
    let mut f = m.func("rt:wake_mark", vec![Val::I32], vec![]);
    let [i, h, at] = f.locals([Val::I32, Val::I32, m.ptr()]);
    f.while_lt(i, 0, |f| {
        f.get(i);
        f.mul(4);
        f.op(Instruction::I32Load(mem(BUF, 0, 2)));
        f.set(h);
        blocking_wake_mark(f, h);
        // Delivery never creates a registration. A valid general registration
        // already reserved its slot before returning Pending to the host driver.
        slot(f, h);
        f.global_get(Global::WakeCap);
        f.op(Instruction::I32LtU);
        f.op(Instruction::If(BlockType::Empty));
        wake_address(f, h);
        f.set(at);
        f.get(at);
        f.op(Instruction::I32Load(mem(HEAP, 4, 2)));
        f.get(h);
        f.op(Instruction::I32Eq);
        f.op(Instruction::If(BlockType::Empty));
        // An old generation must not overwrite a newer completion's mark.
        f.get(at);
        f.get(h);
        f.op(Instruction::I32Store(mem(HEAP, 0, 2)));
        f.get(at);
        f.addr_load(u64::from(WAKE_LIST));
        f.helper(Helper::WakeNotify);
        f.op(Instruction::End);
        f.op(Instruction::End);
    });
    f
}

/// [`Helper::WakeTake`]: consume the matching completion and release its
/// registration's ownership. Stale generations leave the current one alone.
fn wake_take(m: &Module) -> Func {
    let mut f = m.func("rt:wake_take", vec![Val::I32], vec![Val::I32]);
    let at = f.local(m.ptr());
    slot(&mut f, 0);
    f.global_get(Global::WakeCap);
    f.op(Instruction::I32GeU);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    wake_address(&mut f, 0);
    f.set(at);
    f.get(at);
    f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
    f.get(0);
    f.op(Instruction::I32Ne);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.get(at);
    f.i32(0);
    f.op(Instruction::I32Store(mem(HEAP, 0, 2)));
    f.get(0);
    f.helper(Helper::WakeRemove);
    f.i32(1);
    f
}

/// The release glue of a leaf frame whose arguments are laid out as
/// `area`: one count less on each of its arguments.
#[must_use]
pub fn leaf_drop(area: &Elem) -> Option<Sym> {
    (!area.parts.is_empty()).then(|| parts_drop(area, &area.parts))
}

/// The glue that releases `parts` of a leaf frame's arguments laid out as
/// `area`: each part through its type's count, a hooked one in place.
fn parts_drop(area: &Elem, parts: &[(u32, crate::rt::Counted)]) -> Sym {
    let leaves = area
        .leaves
        .iter()
        .map(|l| Leaf {
            offset: l.offset + LEAF_ARGS,
            ..*l
        })
        .collect();
    Sym::Helper(Helper::DropParts {
        leaves,
        parts: parts.to_vec(),
    })
}

/// One address found through its block, as a counted reference is.
const ADDRESS: crate::rt::Counted = crate::rt::Counted::Address {
    index: 0,
    known: false,
};

/// [`Helper::HostCold`]: `(data, arguments) -> frame`, a host method
/// that may wait, called cold: a leaf frame holding the arguments, laid
/// out as `area`, taking transferred counts and copying borrowed
/// arguments as declared by the slot. No handle exists yet (-1).
pub fn host_cold(m: &Module, leaf: &HostLeaf<'_>) -> Func {
    let HostLeaf {
        module,
        method,
        args,
        area,
        ..
    } = *leaf;
    let mut params = vec![m.ptr()];
    params.extend(args.iter().flat_map(|a| a.vals(m.ptr())));
    let mut f = m.func(format!("rt:{module}/{method}"), params, vec![m.ptr()]);
    // A leaf frame takes part as its arguments' types say.
    let fr = new_zeroed(
        &mut f,
        m,
        LEAF_ARGS + area.size,
        leaf_drop(area),
        area.cyclic,
    );
    init_host_leaf(&mut f, m, fr, leaf, false);
    f.get(fr);
    f
}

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

pub struct HostLeaf<'a> {
    pub module: &'a str,
    pub method: &'a str,
    pub args: &'a [HostArg],
    pub area: &'a Elem,
    pub counts: &'a HostCounts,
    pub res: &'a HostRes,
}

fn init_host_leaf(f: &mut Func, m: &Module, fr: u32, leaf: &HostLeaf<'_>, blocking: bool) {
    let HostLeaf {
        module,
        method,
        args,
        area,
        counts,
        res,
        ..
    } = *leaf;
    let poll = Sym::Helper(Helper::HostPoll {
        blocking,
        module: module.to_owned(),
        method: method.to_owned(),
        args: args.to_vec(),
        area: area.clone(),
        res: res.clone(),
    });
    f.get(fr);
    f.table_slot(poll);
    f.op(Instruction::I32Store(mem(HEAP, F_POLL, 2)));
    cancel_slot(f, m, fr, Sym::Helper(Helper::HostCancel));
    f.get(fr);
    f.i32(-1);
    f.op(Instruction::I32Store(mem(HEAP, u64::from(F_SAVED), 2)));
    // Cost: the same leaf saves, retaining one-based parameter IDs.
    for (k, l) in (1..=u32::MAX).zip(&area.leaves) {
        f.get(fr);
        f.get(k);
        f.op(l.store(LEAF_ARGS));
    }
    // An owned leaf keeps borrowed references past its caller by retaining
    // them. Collection values transfer their existing counts. A blocking
    // leaf's borrowed fields remain live in the caller, and its transferred
    // fields are released by the shadow frame's terminal callback.
    if !blocking {
        for (first, counted) in &counts.borrowed {
            let first = *first;
            counted.emit(f, m, &|f, k| f.get(first + k + 1), true);
        }
    }
}

/// [`Helper::HostPoll`]: `(frame) -> (ready, results)`. The first poll
/// calls `.start` with the arguments; a call that finished at once is
/// Ready, else its handle waits in the frame. A later poll is Pending
/// until the wake table holds the handle, then calls `.finish`.
fn host_poll(
    m: &Module,
    blocking: bool,
    module: &str,
    method: &str,
    args: &[HostArg],
    area: &Elem,
    res: &HostRes,
) -> Func {
    let rvals = res.vals();
    let mut results = vec![Val::I32];
    results.extend(rvals.iter().copied());
    let mut f = m.func(
        format!(
            "rt:{module}/{method}.{}",
            if blocking { "block_poll" } else { "poll" }
        ),
        vec![m.ptr()],
        results,
    );
    let [st, n, h] = f.locals([Val::I32, Val::I32, Val::I32]);
    let pending = |f: &mut Func| {
        f.i32(0);
        for v in &rvals {
            f.push_zero(*v);
        }
        f.op(Instruction::Return);
    };
    f.get(0);
    f.helper(Helper::PollCheck);
    f.op(Instruction::If(BlockType::Empty));
    pending(&mut f);
    f.op(Instruction::End);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, u64::from(F_SAVED), 2)));
    f.set(h);
    if blocking {
        f.get(0);
        f.op(Instruction::I32Load(mem(
            HEAP,
            blocking_ready(m.target()),
            2,
        )));
        f.op(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        pending(&mut f);
        f.op(Instruction::End);
        blocking_wake_remove(&mut f, 0);
    } else {
        f.get(h);
        f.i32(0);
        f.op(Instruction::I32LtS);
        f.op(Instruction::If(BlockType::Empty));
        let leaves = area.leaves.clone();
        let imp = crate::boundary::push_args(&mut f, args, &|f, k| {
            f.get(0);
            f.op(leaves[k as usize].load(LEAF_ARGS));
        });
        f.call(Sym::Import(Import::new(
            module,
            &format!("{method}.start"),
            &imp,
            &[Val::I32, Val::I32],
        )));
        f.set(n);
        f.set(st);
        f.get(st);
        f.op(Instruction::If(BlockType::Empty));
        f.get(0);
        f.get(n);
        f.op(Instruction::I32Store(mem(HEAP, u64::from(F_SAVED), 2)));
        f.get(n);
        f.helper(Helper::WakeRegister);
        pending(&mut f);
        f.op(Instruction::End);
        f.op(Instruction::Else);
        f.get(h);
        f.helper(Helper::WakeRegister);
        f.get(h);
        f.helper(Helper::WakeTake);
        f.op(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        pending(&mut f);
        f.op(Instruction::End);
    }
    f.get(h);
    f.call(Sym::Import(Import::new(
        module,
        &format!("{method}.finish"),
        &[Val::I32],
        &[Val::I32],
    )));
    f.set(n);
    if !blocking {
        f.op(Instruction::End);
    }
    flags_or(&mut f, 0, DONE);
    f.i32(1);
    host_result(&mut f, res, n);
    f
}

/// Pushes a finished host call's results from the exchange buffer, whose
/// length is local `n`.
fn host_result(f: &mut Func, res: &HostRes, n: u32) {
    match res {
        HostRes::Void => {}
        HostRes::Tags => {
            // The variant index, then the payload's variant index when
            // the result has one.
            f.i32(0);
            f.op(Instruction::I32Load8U(mem(BUF, 0, 0)));
            f.get(n);
            f.i32(1);
            f.op(Instruction::I32GtS);
            f.op(Instruction::If(BlockType::Result(
                wasm_encoder::ValType::I32,
            )));
            f.i32(0);
            f.op(Instruction::I32Load8U(mem(BUF, 1, 0)));
            f.op(Instruction::Else);
            f.i32(0);
            f.op(Instruction::End);
        }
        HostRes::Buf(b) => {
            f.i32(0);
            f.helper(Helper::Dec(b.clone()));
            f.op(Instruction::Drop);
        }
    }
}

/// [`Helper::HostDrive`]: `(data, arguments) -> (frame, results)`, a
/// host method that may wait, awaited at once (§23.39). It calls `.start`
/// with the arguments as the leaf's first poll would. A call that
/// finished at once answers frame 0 and its results, with no frame made.
/// An async Pending call gets the owned leaf that [`Helper::HostCold`] makes.
/// A blocking slot receives caller-local storage as its final parameter;
/// Pending initializes the same prefix there, with a terminal callback
/// for transferred argument counts. Both register the handle with the
/// current waker. The blocking caller keeps borrowed arguments live
/// until its drive ends.
pub fn host_drive(m: &Module, blocking: bool, leaf: &HostLeaf<'_>) -> Func {
    let HostLeaf {
        module,
        method,
        args,
        area,
        counts,
        res,
    } = *leaf;
    let owned = (!counts.owned.is_empty()).then_some(&counts.owned);
    let rvals = res.vals();
    let mut params = vec![m.ptr()];
    params.extend(args.iter().flat_map(|a| a.vals(m.ptr())));
    let mut results = vec![m.ptr()];
    results.extend(rvals.iter().copied());
    let nparams = u32::try_from(params.len()).expect("params");
    if blocking {
        params.push(m.ptr());
    }
    let suffix = if blocking { "block_drive" } else { "drive" };
    let mut f = m.func(format!("rt:{module}/{method}.{suffix}"), params, results);
    let [st, n, fr] = f.locals([Val::I32, Val::I32, m.ptr()]);
    let imp = crate::boundary::push_args(&mut f, args, &|f, k| f.get(k + 1));
    f.call(Sym::Import(Import::new(
        module,
        &format!("{method}.start"),
        &imp,
        &[Val::I32, Val::I32],
    )));
    f.set(n);
    f.set(st);
    f.get(st);
    f.op(Instruction::If(BlockType::Empty));
    if blocking {
        // The caller's lexical shadow frame outlives the synchronous drive.
        // Its zero count header makes any ordinary reference drop a no-op.
        f.get(nparams);
        f.set(fr);
        f.get(fr);
        f.addr_const(u64::from(crate::module::HEADER));
        f.addr(Instruction::I32Sub);
        f.i32(0);
        f.addr_const(u64::from(crate::module::HEADER + LEAF_ARGS + area.size));
        f.push(crate::bulk::fill(HEAP));
        init_host_leaf(&mut f, m, fr, leaf, true);
        flags_or(&mut f, fr, HOST_BORROWED);
        f.get(fr);
        if let Some(owned) = owned {
            f.table_slot(parts_drop(area, owned));
        } else {
            f.i32(-1);
        }
        f.op(Instruction::I32Store(mem(
            HEAP,
            borrowed_drop(m.target()),
            2,
        )));
    } else {
        for k in 0..nparams {
            f.get(k);
        }
        f.helper(Helper::HostCold {
            module: module.to_owned(),
            method: method.to_owned(),
            args: args.to_vec(),
            area: area.clone(),
            counts: Box::new(counts.clone()),
            res: res.clone(),
        });
        f.set(fr);
    }
    f.get(fr);
    f.get(n);
    f.op(Instruction::I32Store(mem(HEAP, u64::from(F_SAVED), 2)));
    if blocking {
        blocking_wake_register(&mut f, fr);
    } else {
        f.get(n);
        f.helper(Helper::WakeRegister);
    }
    f.get(fr);
    for v in &rvals {
        f.push_zero(*v);
    }
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.addr_const(0);
    host_result(&mut f, res, n);
    if let Some(owned) = owned {
        crate::boundary::release_host_arguments(&mut f, m, owned);
    }
    f
}

/// [`Helper::Drive`]: `(params) -> (frame, results)`, the cold slot
/// `cold` and its frame's first poll (§23.39), so a provider written in
/// hd behaves and allocates as a cold call polled at once does. A Ready
/// frame is released here, its results handed on; a Pending one is
/// handed on with zero results.
fn drive(m: &Module, blocking: bool, cold: &Helper, params: &[Val], results: &[Val]) -> Func {
    let mut all = vec![m.ptr()];
    all.extend(results.iter().copied());
    let signature = if blocking {
        [params.to_vec(), vec![m.ptr()]].concat()
    } else {
        params.to_vec()
    };
    let mut f = m.func(
        if blocking {
            "rt:block_drive"
        } else {
            "rt:drive"
        },
        signature,
        all,
    );
    // A slot that calls a body completing at once (#2419) hands back the
    // results themselves: the call is done, with no frame.
    let ready = matches!(cold, Helper::DynSlot { body: true, .. });
    if ready {
        f.addr_const(0);
    }
    // Cost: the same forwarding sequence, retaining zero-based IDs.
    for k in (0..=u32::MAX).take(params.len()) {
        f.get(k);
    }
    f.helper(cold.clone());
    if ready {
        return f;
    }
    let fr = f.local(m.ptr());
    let tmp: Vec<u32> = results.iter().map(|v| f.local(*v)).collect();
    f.set(fr);
    f.get(fr);
    f.get(fr);
    f.op(Instruction::I32Load(mem(HEAP, F_POLL, 2)));
    let mut polled = vec![Val::I32];
    polled.extend(results.iter().copied());
    f.call_indirect(vec![m.ptr()], polled);
    for l in tmp.iter().rev() {
        f.set(*l);
    }
    f.op(Instruction::If(BlockType::Empty));
    {
        f.get(fr);
        f.helper(Helper::ReleaseRef);
    }
    f.addr_const(0);
    for l in &tmp {
        f.get(*l);
    }
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.get(fr);
    for v in results {
        f.push_zero(*v);
    }
    f
}

/// [`Helper::HostCancel`]: a leaf's cancel. A done or cancelled call is
/// left; any other is marked cancelled, and abandoned under `abandon()`.
/// A call waiting on the host is aborted. No completion will wake its
/// awaiter, so the entry polls its root again.
fn host_cancel(m: &Module) -> Func {
    let mut f = m.func("rt:host_cancel", vec![m.ptr()], vec![]);
    flags_any(&mut f, 0, DONE | CANCELLED);
    f.op(Instruction::If(BlockType::Empty));
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.get(0);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.or(CANCELLED);
    f.global_get(Global::Aband);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::I32Eqz);
    f.mul(ABANDONED);
    f.op(Instruction::I32Or);
    f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, u64::from(F_SAVED), 2)));
    f.i32(0);
    f.op(Instruction::I32GeS);
    f.op(Instruction::If(BlockType::Empty));
    flags_any(&mut f, 0, HOST_BORROWED);
    f.op(Instruction::If(BlockType::Empty));
    blocking_wake_remove(&mut f, 0);
    f.op(Instruction::End);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, u64::from(F_SAVED), 2)));
    f.call(Sym::Import(Import::new("hd:rt", "abort", &[Val::I32], &[])));
    let at = f.local(m.ptr());
    flags_any(&mut f, 0, HOST_BORROWED);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    let h = f.local(Val::I32);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, u64::from(F_SAVED), 2)));
    f.set(h);
    slot(&mut f, h);
    f.global_get(Global::WakeCap);
    f.op(Instruction::I32LtU);
    f.op(Instruction::If(BlockType::Empty));
    wake_address(&mut f, h);
    f.set(at);
    f.get(at);
    f.addr_load(u64::from(WAKE_LIST));
    f.helper(Helper::WakeNotify);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, u64::from(F_SAVED), 2)));
    f.helper(Helper::WakeRemove);
    f.op(Instruction::End);
    f.op(Instruction::End);
    f.i32(1);
    f.global_set(Global::Rewake);
    f.op(Instruction::End);
    f
}

/// `hd.poll(ctx)` of a suspending root (`crates/hd_wasm/DESIGN.md` §14.4):
/// the first poll builds the root's frame with the host providers (no
/// data beside each vtable of host stubs) and claims it for its driver;
/// each poll then polls it, again while an abandon, an aborted host call
/// or a `block_on` that took host completions asks for it. -1 is Pending; a Ready root's result goes to
/// `report`, whose status is the answer; a root that ended cancelled
/// answers -2, or -3 when its cleanup was cut short.
#[must_use]
pub fn root_poll(
    m: &mut Module,
    main: Hash128,
    (providers, context): crate::rt::RootArgs<'_>,
    rvals: &[Val],
    report: Option<Hash128>,
) -> Func {
    let mut f = m.func("rt:entry_poll", vec![Val::I32], vec![Val::I32]);
    let [root, ready] = f.locals([m.ptr(), Val::I32]);
    let got: Vec<u32> = rvals.iter().map(|v| f.local(*v)).collect();
    let release = |f: &mut Func| {
        f.global_get(Global::Root);
        f.helper(Helper::ReleaseRef);
        f.addr_const(0);
        f.global_set(Global::Root);
        f.i32(0);
        f.global_set(Global::Owner);
    };
    f.global_get(Global::Root);
    f.addr(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    let rows = crate::rt::root_rows(providers) + context.map_or(0, crate::rt::root_rows);
    let mut roots = crate::rt::Roots::begin(&mut f, m, rows);
    let owned = crate::rt::host_providers(&mut f, providers, roots.as_mut());
    let built = context.map(|c| crate::rt::root_context(&mut f, m, c, roots.as_mut()));
    f.call(Sym::Inst(main));
    f.global_set(Global::Root);
    crate::rt::release_providers(&mut f, &owned);
    crate::rt::release_context(&mut f, built.flatten());
    f.get(0);
    f.add(1);
    f.global_set(Global::Owner);
    f.op(Instruction::End);
    f.global_get(Global::Root);
    f.set(root);
    flags_any(&mut f, root, ACTIVE);
    f.op(Instruction::If(BlockType::Empty));
    panic(&mut f, REENTRANT);
    f.op(Instruction::End);
    flags_any(&mut f, root, DONE);
    f.op(Instruction::If(BlockType::Empty));
    panic(&mut f, INVALID);
    f.op(Instruction::End);
    f.global_get(Global::Owner);
    f.get(0);
    f.add(1);
    f.op(Instruction::I32Ne);
    f.op(Instruction::If(BlockType::Empty));
    panic(
        &mut f,
        "suspension-competing-driver: a suspension was polled by a driver that does not own it",
    );
    f.op(Instruction::End);
    // A cancelled root is no longer polled: its cancel continues its
    // cleanup.
    f.op(Instruction::Loop(BlockType::Empty));
    f.i32(0);
    f.global_set(Global::Rewake);
    flags_any(&mut f, root, CANCELLED);
    f.op(Instruction::If(BlockType::Empty));
    f.get(root);
    f.get(root);
    f.op(Instruction::I32Load(mem(HEAP, F_CANCEL, 2)));
    f.call_indirect(vec![m.ptr()], vec![]);
    f.i32(0);
    f.set(ready);
    f.op(Instruction::Else);
    f.get(root);
    f.get(root);
    f.op(Instruction::I32Load(mem(HEAP, F_POLL, 2)));
    let mut pres = vec![Val::I32];
    pres.extend(rvals.iter().copied());
    f.call_indirect(vec![m.ptr()], pres);
    for l in got.iter().rev() {
        f.set(*l);
    }
    f.set(ready);
    f.op(Instruction::End);
    if m.idle {
        // Every task waits: run the idle hook before the host waits
        // (§14.4, "Idle hook").
        f.get(ready);
        f.global_get(Global::Rewake);
        f.op(Instruction::I32Or);
        f.op(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        f.helper(Helper::IdleWake);
        f.op(Instruction::End);
    }
    f.get(ready);
    f.op(Instruction::I32Eqz);
    f.global_get(Global::Rewake);
    f.op(Instruction::I32And);
    f.op(Instruction::BrIf(0));
    f.op(Instruction::End);
    flags_any(&mut f, root, CANCELLED);
    f.op(Instruction::If(BlockType::Empty));
    flags_any(&mut f, root, UNWINDING);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(CANCELLED_END);
    flags_any(&mut f, root, ABANDONED);
    f.i32(0);
    f.op(Instruction::I32Ne);
    f.op(Instruction::I32Sub);
    release(&mut f);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.op(Instruction::End);
    f.get(ready);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(-1);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    release(&mut f);
    match report {
        Some(k) => {
            for l in &got {
                f.get(*l);
            }
            f.call(Sym::Inst(k));
        }
        None => f.i32(0),
    }
    f
}

/// The glue of a frame whose child is its only counted field: one count
/// less on the child.
fn child_drop(m: &Module) -> Func {
    let mut f = m.func("rt:drop_child", vec![m.ptr()], vec![]);
    f.get(0);
    f.addr_load(F_CHILD);
    f.addr_nonzero();
    f.op(Instruction::If(BlockType::Empty));
    f.get(0);
    f.addr_load(F_CHILD);
    f.helper(Helper::ReleaseRef);
    f.op(Instruction::End);
    f
}

/// Calls the cancel of the task in local `c`.
fn call_cancel(f: &mut Func, c: u32) {
    f.get(c);
    f.get(c);
    f.op(Instruction::I32Load(mem(HEAP, F_CANCEL, 2)));
    let p = f.ptr();
    f.call_indirect(vec![p], vec![]);
}

/// [`Helper::CleanupCold`]: `(task) -> frame`, `cancel!`'s cleanup frame
/// over `task`, which it holds as its child with a count of its own.
fn cleanup_cold(m: &Module) -> Func {
    let mut f = m.func("rt:cleanup_cold", vec![m.ptr()], vec![m.ptr()]);
    let fr = new_zeroed(
        &mut f,
        m,
        F_SAVED,
        Some(Sym::Helper(Helper::ChildDrop)),
        true,
    );
    f.get(fr);
    f.table_slot(Sym::Helper(Helper::CleanupPoll));
    f.op(Instruction::I32Store(mem(HEAP, F_POLL, 2)));
    cancel_slot(&mut f, m, fr, Sym::Helper(Helper::CleanupCancel));
    f.get(fr);
    f.get(0);
    f.addr_store(F_CHILD);
    f.get(0);
    f.helper(Helper::RetainAny);
    f.get(fr);
    f
}

/// Starts or continues the cleanup of the task a cleanup frame (local 0)
/// holds, and sets local `wait` while the task still unwinds.
fn continue_cleanup(f: &mut Func, wait: u32) {
    let c = f.local(f.ptr());
    f.get(0);
    f.addr_load(F_CHILD);
    f.set(c);
    call_cancel(f, c);
    flags_any(f, c, UNWINDING);
    f.i32(0);
    f.op(Instruction::I32Ne);
    f.set(wait);
}

/// [`Helper::CleanupPoll`]: `(frame) -> (ready, abandoned)`. The task's
/// own cancel starts its cleanup, or continues it while it unwinds, and
/// does nothing once it ended: Pending while the task unwinds, then Ready
/// with whether the cleanup was cut short.
fn cleanup_poll(m: &Module) -> Func {
    let mut f = m.func("rt:cleanup_poll", vec![m.ptr()], vec![Val::I32, Val::I32]);
    let wait = f.local(Val::I32);
    f.get(0);
    f.helper(Helper::PollCheck);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.i32(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    continue_cleanup(&mut f, wait);
    f.get(wait);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.i32(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    flags_or(&mut f, 0, DONE);
    f.i32(1);
    f.get(0);
    f.addr_load(F_CHILD);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.and(ABANDONED);
    f.i32(0);
    f.op(Instruction::I32Ne);
    f
}

/// Leaves a runtime frame's cancel unless it unwinds: a done or cancelled
/// frame that no longer unwinds is left as it is.
fn cancel_guard(f: &mut Func) {
    flags_any(f, 0, UNWINDING);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    flags_any(f, 0, DONE | CANCELLED);
    f.op(Instruction::If(BlockType::Empty));
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.op(Instruction::End);
}

/// Marks the frame in local 0 cancelled, and unwinding while local `wait`
/// is set.
fn mark_cancelled(f: &mut Func, wait: u32) {
    f.get(0);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_FLAGS, 2)));
    f.and(!UNWINDING);
    f.i32(CANCELLED);
    f.get(wait);
    f.mul(UNWINDING);
    f.op(Instruction::I32Or);
    f.op(Instruction::I32Or);
    f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
}

/// [`Helper::CleanupCancel`]: continues the cleanup too, and leaves the
/// frame unwinding while the task unwinds (`req.cancel.nested.using-split`).
fn cleanup_cancel(m: &Module) -> Func {
    let mut f = m.func("rt:cleanup_cancel", vec![m.ptr()], vec![]);
    let wait = f.local(Val::I32);
    cancel_guard(&mut f);
    continue_cleanup(&mut f, wait);
    mark_cancelled(&mut f, wait);
    f
}

/// [`Helper::PendingCold`]: `() -> frame`, a frame that never completes,
/// for std's `timeout!`.
pub fn pending_cold(m: &Module, results: &[Val]) -> Func {
    let mut f = m.func("rt:pending_cold", vec![], vec![m.ptr()]);
    let fr = new_zeroed(&mut f, m, F_SAVED, None, false);
    f.get(fr);
    f.table_slot(Sym::Helper(Helper::PendingPoll {
        results: results.to_vec(),
    }));
    f.op(Instruction::I32Store(mem(HEAP, F_POLL, 2)));
    cancel_slot(&mut f, m, fr, Sym::Helper(Helper::PendingCancel));
    f.get(fr);
    f
}

/// [`Helper::PendingPoll`]: Pending whether or not it was cancelled; it
/// registers no wake, since nothing will wake it.
fn pending_poll(m: &Module, results: &[Val]) -> Func {
    let mut res = vec![Val::I32];
    res.extend(results.iter().copied());
    let mut f = m.func("rt:pending_poll", vec![m.ptr()], res.clone());
    f.get(0);
    f.helper(Helper::PollCheck);
    f.op(Instruction::Drop);
    for v in &res {
        f.push_zero(*v);
    }
    f
}

/// A wait cell's bytes: the head of its waiter edges (counted, as
/// [`wake_link`] makes them), an address, then its epoch, which each
/// signal raises.
const fn cell_epoch(t: hd_base::WasmTarget) -> u64 {
    t.ptr_bytes() as u64
}

/// [`Helper::WaitCell`]: `() -> cell`, a cell with no waiters. Its glue
/// releases the waiter edges still linked.
fn wait_cell(m: &Module) -> Func {
    let t = m.target();
    let mut f = m.func("rt:wait_cell", vec![], vec![m.ptr()]);
    let edges = Helper::DropParts {
        leaves: vec![Leaf {
            offset: 0,
            val: m.ptr(),
            bytes: t.ptr_bytes(),
            signed: false,
        }],
        parts: vec![(0, ADDRESS)],
    };
    let size = (u32::from(t.ptr_bytes()) + 4).next_multiple_of(8);
    let cell = new_zeroed(&mut f, m, size, Some(Sym::Helper(edges)), false);
    f.get(cell);
    f
}

/// [`Helper::WaitCold`]: `(cell) -> frame`, a frame over `cell`, which
/// it holds as its child with a count of its own, and the cell's epoch
/// when it was made. No wait is lost between a check in hd code and the
/// frame's first poll: nothing runs in between
/// (`req.schedule.yield-points`), and a signal in between raises the
/// epoch the frame compares.
fn wait_cold(m: &Module) -> Func {
    let epoch = cell_epoch(m.target());
    let mut f = m.func("rt:wait_cold", vec![m.ptr()], vec![m.ptr()]);
    let fr = new_zeroed(
        &mut f,
        m,
        F_SAVED + 4,
        Some(Sym::Helper(Helper::ChildDrop)),
        false,
    );
    f.get(fr);
    f.table_slot(Sym::Helper(Helper::WaitPoll));
    f.op(Instruction::I32Store(mem(HEAP, F_POLL, 2)));
    cancel_slot(&mut f, m, fr, Sym::Helper(Helper::PendingCancel));
    f.get(fr);
    f.get(0);
    f.addr_store(F_CHILD);
    f.get(0);
    f.helper(Helper::RetainAny);
    f.get(fr);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, epoch, 2)));
    f.op(Instruction::I32Store(mem(HEAP, u64::from(F_SAVED), 2)));
    f.get(fr);
    f
}

/// [`Helper::WaitPoll`]: Ready once the cell's epoch moved on; else it
/// links the enclosing waker to the cell and stays Pending. A cancelled
/// frame stays Pending, as `PendingPoll` does.
fn wait_poll(m: &Module) -> Func {
    let epoch = cell_epoch(m.target());
    let mut f = m.func("rt:wait_poll", vec![m.ptr()], vec![Val::I32]);
    let cell = f.local(m.ptr());
    f.get(0);
    f.helper(Helper::PollCheck);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.get(0);
    f.addr_load(F_CHILD);
    f.set(cell);
    f.get(cell);
    f.op(Instruction::I32Load(mem(HEAP, epoch, 2)));
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, u64::from(F_SAVED), 2)));
    f.op(Instruction::I32Ne);
    f.op(Instruction::If(BlockType::Empty));
    flags_or(&mut f, 0, DONE);
    f.i32(1);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.get(cell);
    f.global_get(Global::Waker);
    f.global_get(Global::WakeBit);
    f.helper(Helper::WakeLink);
    f.i32(0);
    f
}

/// [`Helper::WaitSignal`]: `(cell)`, raises the epoch, wakes each waiter
/// linked to the cell and unlinks them (a waiter still pending links
/// again on its next poll), then asks the driver to poll again, as a
/// host cancel does: no host event will.
fn wait_signal(m: &Module) -> Func {
    let epoch = cell_epoch(m.target());
    let mut f = m.func("rt:wait_signal", vec![m.ptr()], vec![]);
    let head = f.local(m.ptr());
    f.get(0);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, epoch, 2)));
    f.add(1);
    f.op(Instruction::I32Store(mem(HEAP, epoch, 2)));
    f.get(0);
    f.addr_load(0);
    f.set(head);
    f.get(0);
    f.addr_const(0);
    f.addr_store(0);
    f.get(head);
    f.addr_nonzero();
    f.op(Instruction::If(BlockType::Empty));
    f.get(head);
    f.helper(Helper::WakeNotify);
    f.get(head);
    f.helper(Helper::ReleaseRef);
    f.op(Instruction::End);
    f.i32(1);
    f.global_set(Global::Rewake);
    f
}

/// [`Helper::IdleHook`]: `(hook)`, installs std's idle hook, a function
/// value of type `fn() -> void`, in [`Global::IdleHook`]. std passes a
/// top-level function, whose static object has no count, so the global
/// owns none. Installing it again replaces it.
fn idle_hook(m: &Module) -> Func {
    let mut f = m.func("rt:idle_hook", vec![m.ptr()], vec![]);
    f.get(0);
    f.global_set(Global::IdleHook);
    f
}

/// [`Helper::IdleWake`]: `()`, runs the idle hook once, if one is
/// installed: the drivers call it where every task waits and they would
/// wait for the host. The hook signals the wait cells of what it made
/// ready, which sets `Rewake`; a hook that readied nothing leaves it
/// clear, and the driver waits for the host. Cost: one global read when no
/// hook is installed.
fn idle_wake(m: &Module) -> Func {
    let mut f = m.func("rt:idle_wake", vec![], vec![]);
    f.global_get(Global::IdleHook);
    f.addr_nonzero();
    f.op(Instruction::If(BlockType::Empty));
    // A function value's call: its closure object, then the context of
    // its empty row, through the code at its offset 0 (`emit/closure.rs`).
    f.global_get(Global::IdleHook);
    f.addr_const(0);
    f.global_get(Global::IdleHook);
    f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
    f.call_indirect(vec![m.ptr(), m.ptr()], vec![]);
    f.op(Instruction::End);
    f
}

/// [`Helper::IdleBlock`]: `() -> completions`, `block_on`'s wait. With an
/// idle hook reachable, the hook runs first; when it readied something,
/// no host completion is taken and the driver's next poll follows at
/// once, so the hook's `Rewake` is cleared. Else the host's `block`.
fn idle_block(m: &Module) -> Func {
    let mut f = m.func("rt:idle_block", vec![], vec![Val::I32]);
    if m.idle {
        f.helper(Helper::IdleWake);
        f.global_get(Global::Rewake);
        f.op(Instruction::If(BlockType::Empty));
        f.i32(0);
        f.global_set(Global::Rewake);
        f.i32(0);
        f.op(Instruction::Return);
        f.op(Instruction::End);
    }
    f.call(Sym::Import(Import::new("hd:rt", "block", &[], &[Val::I32])));
    f
}

// A homogeneous all frame reads its tasks at their span's base, in a
// list its caller holds and lends it for the frame's life; it owns a
// result room (std's `room`: count 1, descriptor 0) that it hands over
// once complete, per-child initialized bits, and a compact 31-way waker
// tree. Internal nodes summarize ready branches; draining set bits visits
// no unwoken sibling. Wasm32 bounds depth to seven.
// The frame's fields: the tasks' and the results' addresses, three
// counts, the nodes' address, then one state word per task. A node: its
// waker's address, its first index, its mask, its parent.
const ALL_BASE: u32 = 24;
const ALL_TASKS: u64 = ALL_BASE as u64;
const ALL_LEAF: i32 = i32::MIN;

/// The join-all frame's and node's offsets on one target (rustc's
/// `TargetDataLayout` decides a field's offset from its scalar's size).
#[derive(Clone, Copy)]
struct AllLayout {
    ptr: u32,
}

impl AllLayout {
    const fn of(t: hd_base::WasmTarget) -> Self {
        Self {
            ptr: t.ptr_bytes() as u32,
        }
    }
    const fn left32(self) -> u32 {
        ALL_BASE + 2 * self.ptr
    }
    const fn nodes32(self) -> u32 {
        (self.left32() + 12).next_multiple_of(self.ptr)
    }
    const fn results(self) -> u64 {
        ALL_TASKS + self.ptr as u64
    }
    const fn left(self) -> u64 {
        self.left32() as u64
    }
    const fn len(self) -> u64 {
        self.left() + 4
    }
    const fn count(self) -> u64 {
        self.left() + 8
    }
    const fn nodes(self) -> u64 {
        self.nodes32() as u64
    }
    const fn cells(self) -> u32 {
        self.nodes32() + self.ptr
    }
    const fn node_first(self) -> u64 {
        self.ptr as u64
    }
    const fn node_mask(self) -> u64 {
        self.node_first() + 4
    }
    const fn node_parent(self) -> u64 {
        self.node_first() + 8
    }
    const fn node_size(self) -> u32 {
        (self.ptr + 12).next_multiple_of(self.ptr)
    }
}

pub fn all_field(f: &mut Func, frame: u32, offset: u64) {
    f.get(frame);
    f.op(Instruction::I32Load(mem(HEAP, offset, 2)));
}

/// An address field of the frame in local `frame`.
fn all_addr(f: &mut Func, frame: u32, offset: u64) {
    f.get(frame);
    f.addr_load(offset);
}

fn all_cell(f: &mut Func, frame: u32, index: u32) {
    let l = AllLayout::of(f.target);
    f.get(frame);
    f.addr_const(u64::from(l.cells()));
    f.addr(Instruction::I32Add);
    f.get(index);
    f.mul(4);
    f.widen_addr();
    f.addr(Instruction::I32Add);
}

fn all_node(f: &mut Func, frame: u32, index: u32) {
    let l = AllLayout::of(f.target);
    all_addr(f, frame, l.nodes());
    f.get(index);
    f.u32(l.node_size());
    f.op(Instruction::I32Mul);
    f.widen_addr();
    f.addr(Instruction::I32Add);
}

fn all_child(f: &mut Func, frame: u32, index: u32) {
    let bytes = i32::from(f.target.ptr_bytes());
    all_addr(f, frame, ALL_TASKS);
    f.get(index);
    f.mul(bytes);
    f.widen_addr();
    f.addr(Instruction::I32Add);
    f.addr_load(0);
}

pub fn all_for(f: &mut Func, end: u32, mut body: impl FnMut(&mut Func, u32)) {
    let index = f.local(Val::I32);
    f.i32(0);
    f.set(index);
    f.while_lt(index, end, |f| {
        body(f, index);
    });
}

fn all_done(f: &mut Func, index: u32, state: i32) {
    let left = AllLayout::of(f.target).left();
    all_cell(f, 0, index);
    f.i32(state);
    f.op(Instruction::I32Store(mem(HEAP, 0, 2)));
    f.get(0);
    all_field(f, 0, left);
    f.sub(1);
    f.op(Instruction::I32Store(mem(HEAP, left, 2)));
}

/// [`Helper::All`] part 0: `(base, len) -> frame`, the frame over the
/// `len` tasks at `base`.
fn all_cold(m: &Module, elem: &Elem) -> Func {
    let t = m.target();
    let l = AllLayout::of(t);
    let mut f = m.func("rt:all_cold", vec![m.ptr(), m.ptr()], vec![m.ptr()]);
    let [n, count, width, previous, offset, row, base, children, at] = f.locals([
        Val::I32,
        Val::I32,
        Val::I32,
        Val::I32,
        Val::I32,
        Val::I32,
        Val::I32,
        Val::I32,
        m.ptr(),
    ]);
    // The state words, rounded so that the nodes after them are aligned.
    let cell_bytes = |f: &mut Func| {
        f.get(n);
        f.op(Instruction::I64ExtendI32U);
        f.op(Instruction::I64Const(4));
        f.op(Instruction::I64Mul);
        if t == hd_base::WasmTarget::Wasm64 {
            f.op(Instruction::I64Const(7));
            f.op(Instruction::I64Add);
            f.op(Instruction::I64Const(-8));
            f.op(Instruction::I64And);
        }
    };
    task_count(&mut f);
    f.set(n);
    // No overflowing n+30: quotient plus a nonzero remainder.
    f.get(n);
    f.i32(31);
    f.op(Instruction::I32DivU);
    f.get(n);
    f.i32(31);
    f.op(Instruction::I32RemU);
    f.i32(0);
    f.op(Instruction::I32Ne);
    f.op(Instruction::I32Add);
    f.set(width);
    f.op(Instruction::Block(BlockType::Empty));
    f.op(Instruction::Loop(BlockType::Empty));
    f.get(width);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::BrIf(1));
    f.get(count);
    f.get(width);
    f.op(Instruction::I32Add);
    f.set(count);
    f.get(width);
    f.i32(1);
    f.op(Instruction::I32Eq);
    f.op(Instruction::BrIf(1));
    f.get(width);
    f.add(30);
    f.i32(31);
    f.op(Instruction::I32DivU);
    f.set(width);
    f.op(Instruction::Br(0));
    f.op(Instruction::End);
    f.op(Instruction::End);
    let bytes = f.local(Val::I64);
    cell_bytes(&mut f);
    f.get(count);
    f.op(Instruction::I64ExtendI32U);
    f.op(Instruction::I64Const(i64::from(l.node_size())));
    f.op(Instruction::I64Mul);
    f.op(Instruction::I64Add);
    f.op(Instruction::I64Const(i64::from(l.cells())));
    f.op(Instruction::I64Add);
    f.set(bytes);
    // On Wasm64 the size is below 2^37 and the allocator itself reports a
    // heap that cannot hold it.
    if t == hd_base::WasmTarget::Wasm32 {
        f.get(bytes);
        f.op(Instruction::I64Const(i64::from(
            u32::MAX - crate::module::HEADER,
        )));
        f.op(Instruction::I64GtU);
        f.op(Instruction::If(BlockType::Empty));
        panic(&mut f, "heap-exhausted: an all frame does not fit the heap");
        f.op(Instruction::End);
    }
    f.get(bytes);
    f.addr_from_i64();
    crate::rt::push_desc(
        &mut f,
        Some(Sym::Helper(Helper::All {
            part: 3,
            elem: elem.clone(),
        })),
        true,
    );
    f.helper(crate::rt::new_helper(m, None, true));
    f.set(at);
    f.get(at);
    f.helper(Helper::Opaque);
    f.get(at);
    f.i32(0);
    f.get(bytes);
    f.addr_from_i64();
    f.push(crate::bulk::fill(HEAP));
    f.get(at);
    f.table_slot(Sym::Helper(Helper::All {
        part: 1,
        elem: elem.clone(),
    }));
    f.op(Instruction::I32Store(mem(HEAP, F_POLL, 2)));
    cancel_slot(
        &mut f,
        m,
        at,
        Sym::Helper(Helper::All {
            part: 2,
            elem: elem.clone(),
        }),
    );
    for field in [l.len(), l.left()] {
        f.get(at);
        f.get(n);
        f.op(Instruction::I32Store(mem(HEAP, field, 2)));
    }
    f.get(at);
    f.get(count);
    f.op(Instruction::I32Store(mem(HEAP, l.count(), 2)));
    f.get(at);
    f.get(at);
    if t == hd_base::WasmTarget::Wasm32 {
        f.get(n);
        f.mul(4);
        f.u32(l.cells());
        f.op(Instruction::I32Add);
    } else {
        cell_bytes(&mut f);
        f.op(Instruction::I64Const(i64::from(l.cells())));
        f.op(Instruction::I64Add);
    }
    f.addr(Instruction::I32Add);
    f.addr_store(l.nodes());
    f.get(at);
    f.get(0);
    f.addr_store(ALL_TASKS);
    f.get(at);
    results_room(&mut f, n, elem.size);
    f.addr_store(l.results());
    // Build leaf metadata, then successive parent levels. Children at each
    // level are contiguous, so ctz traversal preserves input order.
    f.get(n);
    f.set(children);
    f.op(Instruction::Block(BlockType::Empty));
    f.op(Instruction::Loop(BlockType::Empty));
    f.get(children);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::BrIf(1));
    f.get(children);
    f.add(30);
    f.i32(31);
    f.op(Instruction::I32DivU);
    f.set(width);
    all_for(&mut f, width, |f, j| {
        f.get(j);
        f.mul(31);
        f.set(base);
        f.get(offset);
        f.get(j);
        f.op(Instruction::I32Add);
        f.set(row);
        all_node(f, at, row);
        let node = f.local(f.ptr());
        f.set(node);
        f.get(node);
        f.get(previous);
        f.get(base);
        f.op(Instruction::I32Add);
        f.op(Instruction::I32Store(mem(HEAP, l.node_first(), 2)));
        f.get(node);
        f.i32(1);
        f.get(children);
        f.get(base);
        f.op(Instruction::I32Sub);
        f.i32(31);
        f.op(Instruction::I32LtU);
        f.op(Instruction::If(BlockType::Result(
            wasm_encoder::ValType::I32,
        )));
        f.get(children);
        f.get(base);
        f.op(Instruction::I32Sub);
        f.op(Instruction::Else);
        f.i32(31);
        f.op(Instruction::End);
        f.op(Instruction::I32Shl);
        f.sub(1);
        f.op(Instruction::I32Store(mem(HEAP, l.node_mask(), 2)));
        f.get(offset);
        f.op(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        f.get(node);
        f.i32(ALL_LEAF);
        f.op(Instruction::I32Store(mem(HEAP, l.node_parent(), 2)));
        f.op(Instruction::Else);
        let end = f.local(Val::I32);
        f.get(node);
        f.op(Instruction::I32Load(mem(HEAP, l.node_mask(), 2)));
        f.op(Instruction::I32Popcnt);
        f.set(end);
        all_for(f, end, |f, k| {
            f.get(previous);
            f.get(base);
            f.op(Instruction::I32Add);
            f.get(k);
            f.op(Instruction::I32Add);
            let child = f.local(Val::I32);
            f.set(child);
            all_node(f, at, child);
            let child_at = f.local(f.ptr());
            f.set(child_at);
            f.get(child_at);
            f.get(child_at);
            f.op(Instruction::I32Load(mem(HEAP, l.node_parent(), 2)));
            f.and(ALL_LEAF);
            f.get(row);
            f.op(Instruction::I32Or);
            f.op(Instruction::I32Store(mem(HEAP, l.node_parent(), 2)));
        });
        f.op(Instruction::End);
    });
    f.get(width);
    f.i32(1);
    f.op(Instruction::I32Eq);
    f.op(Instruction::BrIf(1));
    f.get(offset);
    f.set(previous);
    f.get(offset);
    f.get(width);
    f.op(Instruction::I32Add);
    f.set(offset);
    f.get(width);
    f.set(children);
    f.op(Instruction::Br(0));
    f.op(Instruction::End);
    f.op(Instruction::End);
    f.get(at);
    f
}

/// Pushes a new room for local `n`'s results of `size` bytes each, laid
/// out as std's `room` makes one (a block whose header counts 1 and has
/// descriptor 0, the values at its payload), or 0 when it holds no bytes.
/// std takes it over as a run (`run_of_room`); a release frees it.
fn results_room(f: &mut Func, n: u32, size: u32) {
    let wasm32 = f.target == hd_base::WasmTarget::Wasm32;
    let bytes = f.local(Val::I64);
    f.get(n);
    f.op(Instruction::I64ExtendI32U);
    f.op(Instruction::I64Const(i64::from(size)));
    f.op(Instruction::I64Mul);
    f.set(bytes);
    // On Wasm64 the size is below 2^64 and the allocator reports a heap
    // that cannot hold it.
    if wasm32 {
        f.get(bytes);
        f.op(Instruction::I64Const(crate::ROOM_BYTES.cast_signed()));
        f.op(Instruction::I64GtU);
        f.op(Instruction::If(BlockType::Empty));
        panic(f, "heap-exhausted: a buffer does not fit the heap");
        f.op(Instruction::End);
    }
    f.get(bytes);
    f.op(Instruction::I64Eqz);
    let p = f.ptr();
    f.op(Instruction::If(BlockType::Result(
        crate::module::WasmVal::wasm(p),
    )));
    f.addr_const(0);
    f.op(Instruction::Else);
    f.get(bytes);
    f.addr_from_i64();
    crate::rt::push_desc(f, None, false);
    f.helper(Helper::New);
    f.op(Instruction::End);
}

fn all_init(m: &Module) -> Func {
    let l = AllLayout::of(m.target());
    let mut f = m.func("rt:all_init", vec![m.ptr()], vec![]);
    let p = m.ptr();
    let [count, parent, parent_bit, node, index] = f.locals([Val::I32, p, Val::I32, p, Val::I32]);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_STATE, 2)));
    f.op(Instruction::If(BlockType::Empty));
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.global_get(Global::Waker);
    f.set(parent);
    f.global_get(Global::WakeBit);
    f.set(parent_bit);
    all_field(&mut f, 0, l.count());
    f.set(count);
    all_for(&mut f, count, |f, j| {
        f.get(count);
        f.sub(1);
        f.get(j);
        f.op(Instruction::I32Sub);
        f.set(index);
        all_node(f, 0, index);
        f.set(node);
        f.get(j);
        f.op(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        f.get(parent);
        f.global_set(Global::Waker);
        f.get(parent_bit);
        f.global_set(Global::WakeBit);
        f.op(Instruction::Else);
        f.get(node);
        f.op(Instruction::I32Load(mem(HEAP, l.node_parent(), 2)));
        f.and(i32::MAX);
        let parent_index = f.local(Val::I32);
        f.set(parent_index);
        all_node(f, 0, parent_index);
        let parent_at = f.local(p);
        f.set(parent_at);
        f.get(parent_at);
        f.addr_load(0);
        f.global_set(Global::Waker);
        f.i32(1);
        f.get(index);
        f.get(parent_at);
        f.op(Instruction::I32Load(mem(HEAP, l.node_first(), 2)));
        f.op(Instruction::I32Sub);
        f.op(Instruction::I32Shl);
        f.global_set(Global::WakeBit);
        f.op(Instruction::End);
        f.get(node);
        f.get(node);
        f.op(Instruction::I32Load(mem(HEAP, l.node_mask(), 2)));
        f.helper(Helper::WakerNew);
        f.addr_store(0);
    });
    f.get(parent);
    f.global_set(Global::Waker);
    f.get(parent_bit);
    f.global_set(Global::WakeBit);
    f.get(0);
    f.i32(1);
    f.op(Instruction::I32Store(mem(HEAP, F_STATE, 2)));
    f
}

fn all_cancel_child(f: &mut Func, index: u32) {
    let child = f.local(f.ptr());
    all_child(f, 0, index);
    f.set(child);
    call_cancel(f, child);
    f.global_get(Global::AbSeen);
    flags_any(f, child, ABANDONED);
    f.op(Instruction::I32Or);
    f.global_set(Global::AbSeen);
    flags_any(f, child, UNWINDING);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    all_done(f, index, 2);
    f.op(Instruction::End);
}

fn all_node_poll(m: &Module, elem: &Elem) -> Func {
    let t = m.target();
    let l = AllLayout::of(t);
    let p = m.ptr();
    let mut f = m.func("rt:all_node", vec![p, Val::I32], vec![]);
    let [node, waker, bits, bit, index, child, ready, result] =
        f.locals([p, p, Val::I32, Val::I32, Val::I32, p, Val::I32, p]);
    let tmp: Vec<_> = elem.leaves.iter().map(|l| f.local(l.val)).collect();
    all_node(&mut f, 0, 1);
    f.set(node);
    f.get(node);
    f.addr_load(0);
    f.set(waker);
    f.get(waker);
    f.op(Instruction::I32Load(mem(HEAP, w_ready(t), 2)));
    f.set(bits);
    f.get(waker);
    f.i32(0);
    f.op(Instruction::I32Store(mem(HEAP, w_ready(t), 2)));
    f.while_nonzero(bits, |f| {
        f.get(bits);
        f.op(Instruction::I32Ctz);
        f.set(bit);
        f.get(bits);
        f.get(bits);
        f.sub(1);
        f.op(Instruction::I32And);
        f.set(bits);
        f.get(node);
        f.op(Instruction::I32Load(mem(HEAP, l.node_first(), 2)));
        f.get(bit);
        f.op(Instruction::I32Add);
        f.set(index);
        f.get(node);
        f.op(Instruction::I32Load(mem(HEAP, l.node_parent(), 2)));
        f.i32(0);
        f.op(Instruction::I32LtS);
        f.op(Instruction::If(BlockType::Empty));
        all_cell(f, 0, index);
        f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
        f.op(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        f.get(waker);
        f.global_set(Global::Waker);
        f.i32(1);
        f.get(bit);
        f.op(Instruction::I32Shl);
        f.global_set(Global::WakeBit);
        f.get(0);
        f.op(Instruction::I32Load(mem(HEAP, F_STATE, 2)));
        f.i32(2);
        f.op(Instruction::I32Eq);
        f.op(Instruction::If(BlockType::Empty));
        all_cancel_child(f, index);
        f.op(Instruction::Else);
        all_child(f, 0, index);
        f.set(child);
        if !m.release() {
            f.global_get(Global::AllPolls);
            f.add(1);
            f.global_set(Global::AllPolls);
        }
        f.get(child);
        f.get(child);
        f.op(Instruction::I32Load(mem(HEAP, F_POLL, 2)));
        f.call_indirect(
            vec![p],
            [vec![Val::I32], elem.leaves.iter().map(|l| l.val).collect()].concat(),
        );
        for local in tmp.iter().rev() {
            f.set(*local);
        }
        f.set(ready);
        f.get(ready);
        f.op(Instruction::If(BlockType::Empty));
        all_addr(f, 0, l.results());
        f.get(index);
        f.u32(elem.size);
        f.op(Instruction::I32Mul);
        f.widen_addr();
        f.addr(Instruction::I32Add);
        f.set(result);
        f.store_locals(result, &elem.leaves, tmp.iter().copied());
        all_done(f, index, 1);
        f.op(Instruction::Else);
        flags_any(f, child, CANCELLED);
        f.op(Instruction::If(BlockType::Empty));
        f.get(0);
        f.i32(3);
        f.op(Instruction::I32Store(mem(HEAP, F_STATE, 2)));
        f.op(Instruction::Return);
        f.op(Instruction::End);
        f.op(Instruction::End);
        f.op(Instruction::End);
        f.op(Instruction::End);
        f.op(Instruction::Else);
        f.get(0);
        f.get(index);
        f.helper(Helper::All {
            part: 4,
            elem: elem.clone(),
        });
        f.get(0);
        f.op(Instruction::I32Load(mem(HEAP, F_STATE, 2)));
        f.i32(3);
        f.op(Instruction::I32Eq);
        f.op(Instruction::If(BlockType::Empty));
        f.op(Instruction::Return);
        f.op(Instruction::End);
        f.op(Instruction::End);
    });
    f
}

fn all_root(f: &mut Func, elem: &Elem) {
    let count = f.local(Val::I32);
    all_field(f, 0, AllLayout::of(f.target).count());
    f.set(count);
    f.get(count);
    f.op(Instruction::If(BlockType::Empty));
    f.get(count);
    f.sub(1);
    let root = f.local(Val::I32);
    f.set(root);
    all_node(f, 0, root);
    f.addr_load(0);
    f.helper(Helper::WakerParent);
    f.get(0);
    f.get(root);
    f.helper(Helper::All {
        part: 4,
        elem: elem.clone(),
    });
    f.op(Instruction::End);
}

fn all_poll(m: &Module, elem: &Elem) -> Func {
    let l = AllLayout::of(m.target());
    let p = m.ptr();
    let mut f = m.func("rt:all_poll", vec![p], vec![Val::I32, p]);
    let [parent, parent_bit, buffer] = f.locals([p, Val::I32, p]);
    f.get(0);
    f.helper(Helper::PollCheck);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.addr_const(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.global_get(Global::Waker);
    f.set(parent);
    f.global_get(Global::WakeBit);
    f.set(parent_bit);
    flags_or(&mut f, 0, ACTIVE);
    f.get(0);
    f.helper(Helper::All {
        part: 5,
        elem: elem.clone(),
    });
    all_root(&mut f, elem);
    f.get(parent);
    f.global_set(Global::Waker);
    f.get(parent_bit);
    f.global_set(Global::WakeBit);
    f.get(0);
    all_field(&mut f, 0, F_FLAGS);
    f.and(!ACTIVE);
    f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_STATE, 2)));
    f.i32(3);
    f.op(Instruction::I32Eq);
    f.op(Instruction::If(BlockType::Empty));
    f.get(0);
    f.helper(Helper::All {
        part: 2,
        elem: elem.clone(),
    });
    f.i32(0);
    f.addr_const(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    all_field(&mut f, 0, l.left());
    f.op(Instruction::If(BlockType::Empty));
    f.i32(0);
    f.addr_const(0);
    f.op(Instruction::Return);
    f.op(Instruction::End);
    flags_or(&mut f, 0, DONE);
    all_addr(&mut f, 0, l.results());
    f.set(buffer);
    f.get(0);
    f.addr_const(0);
    f.addr_store(l.results());
    f.i32(1);
    f.get(buffer);
    f
}

fn all_cancel(m: &Module, elem: &Elem) -> Func {
    let l = AllLayout::of(m.target());
    let p = m.ptr();
    let mut f = m.func("rt:all_cancel", vec![p], vec![]);
    let [parent, parent_bit, n, initial, wait, seen] =
        f.locals([p, Val::I32, Val::I32, Val::I32, Val::I32, Val::I32]);
    f.get(0);
    f.helper(Helper::CancelCheck);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    f.op(Instruction::Return);
    f.op(Instruction::End);
    f.helper(Helper::CancelEnter);
    f.set(seen);
    f.global_get(Global::Waker);
    f.set(parent);
    f.global_get(Global::WakeBit);
    f.set(parent_bit);
    flags_or(&mut f, 0, ACTIVE);
    f.get(0);
    f.helper(Helper::All {
        part: 5,
        elem: elem.clone(),
    });
    all_field(&mut f, 0, l.count());
    let count = f.local(Val::I32);
    f.set(count);
    f.get(count);
    f.op(Instruction::If(BlockType::Empty));
    f.get(count);
    f.sub(1);
    let root = f.local(Val::I32);
    f.set(root);
    all_node(&mut f, 0, root);
    f.addr_load(0);
    f.helper(Helper::WakerParent);
    f.op(Instruction::End);
    all_field(&mut f, 0, F_STATE);
    f.i32(2);
    f.op(Instruction::I32Ne);
    f.global_get(Global::Aband);
    f.i32(0);
    f.op(Instruction::I32Ne);
    f.op(Instruction::I32Or);
    f.set(initial);
    f.get(0);
    f.i32(2);
    f.op(Instruction::I32Store(mem(HEAP, F_STATE, 2)));
    f.get(initial);
    f.op(Instruction::If(BlockType::Empty));
    all_field(&mut f, 0, l.len());
    f.set(n);
    all_for(&mut f, n, |f, index| {
        all_cell(f, 0, index);
        f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
        f.op(Instruction::I32Eqz);
        f.op(Instruction::If(BlockType::Empty));
        // Leaf groups are the first ceil(n/31) metadata records.
        f.get(index);
        f.i32(31);
        f.op(Instruction::I32DivU);
        let leaf = f.local(Val::I32);
        f.set(leaf);
        all_node(f, 0, leaf);
        f.addr_load(0);
        f.global_set(Global::Waker);
        f.i32(1);
        f.get(index);
        f.i32(31);
        f.op(Instruction::I32RemU);
        f.op(Instruction::I32Shl);
        f.global_set(Global::WakeBit);
        all_cancel_child(f, index);
        f.op(Instruction::End);
    });
    f.op(Instruction::Else);
    all_root(&mut f, elem);
    f.op(Instruction::End);
    f.get(parent);
    f.global_set(Global::Waker);
    f.get(parent_bit);
    f.global_set(Global::WakeBit);
    f.get(0);
    all_field(&mut f, 0, F_FLAGS);
    f.and(!ACTIVE);
    f.op(Instruction::I32Store(mem(HEAP, F_FLAGS, 2)));
    all_field(&mut f, 0, l.left());
    f.i32(0);
    f.op(Instruction::I32Ne);
    f.set(wait);
    mark_cancelled(&mut f, wait);
    f.get(0);
    f.get(seen);
    f.helper(Helper::CancelLeave);
    f
}

fn all_drop(m: &Module, elem: &Elem) -> Func {
    let l = AllLayout::of(m.target());
    let p = m.ptr();
    let mut f = m.func("rt:all_drop", vec![p], vec![]);
    let [n, count, buffer, address] = f.locals([Val::I32, Val::I32, p, p]);
    all_field(&mut f, 0, l.len());
    f.set(n);
    all_addr(&mut f, 0, l.results());
    f.set(buffer);
    if elem.counted.counts() {
        f.get(buffer);
        f.addr_nonzero();
        f.op(Instruction::If(BlockType::Empty));
        all_for(&mut f, n, |f, index| {
            all_cell(f, 0, index);
            f.op(Instruction::I32Load(mem(HEAP, 0, 2)));
            f.i32(1);
            f.op(Instruction::I32Eq);
            f.op(Instruction::If(BlockType::Empty));
            f.get(buffer);
            f.get(index);
            f.u32(elem.size);
            f.op(Instruction::I32Mul);
            f.widen_addr();
            f.addr(Instruction::I32Add);
            f.set(address);
            let values = f.load_locals(address, &elem.leaves);
            let off = elem.leaves.first().map_or(0, |l| l.offset) - elem.counted.first_offset();
            elem.counted.emit_at(
                f,
                m,
                &|f| {
                    f.get(address);
                    if off != 0 {
                        f.addr_add(off);
                    }
                },
                &|f, k| f.get(values[k as usize]),
                false,
            );
            f.op(Instruction::End);
        });
        f.op(Instruction::End);
    }
    f.get(buffer);
    f.helper(Helper::ReleaseRef);
    all_field(&mut f, 0, l.count());
    f.set(count);
    all_for(&mut f, count, |f, index| {
        all_node(f, 0, index);
        f.addr_load(0);
        f.helper(Helper::ReleaseRef);
    });
    f
}

/// The address of the race's first task, in a list its caller holds and
/// lends the frame for the frame's life.
const RACE_BASE: u32 = F_SAVED;
/// The number of tasks, after the base address.
const fn race_len_at(t: hd_base::WasmTarget) -> u32 {
    RACE_BASE + t.ptr_bytes() as u32
}
/// Where a race frame keeps its winner's value while losers settle.
const fn race_win(t: hd_base::WasmTarget) -> u32 {
    race_len_at(t) + 4
}

/// Each value of a race's result with its offset in the frame, and the
/// frame's payload size.
fn race_area(t: hd_base::WasmTarget, results: &[Val]) -> (Vec<(u32, Val)>, u32) {
    let mut at = race_win(t);
    let mut out = Vec::new();
    for v in results {
        let size = v.bytes();
        at = at.div_ceil(size) * size;
        out.push((at, *v));
        at += size;
    }
    (out, at.div_ceil(8) * 8)
}

/// [`Helper::Race`] part 0: `(base, len) -> frame`, `race!`'s frame over
/// the `len` tasks at `base`.
fn race_cold(m: &Module, results: &[Val], counted: &crate::rt::Counted) -> Func {
    let (_, size) = race_area(m.target(), results);
    let mut f = m.func("rt:race_cold", vec![m.ptr(), m.ptr()], vec![m.ptr()]);
    let drop = Sym::Helper(Helper::RaceDrop {
        results: results.to_vec(),
        counted: counted.clone(),
    });
    let fr = new_zeroed(&mut f, m, size, Some(drop), true);
    let h = |k| Helper::Race {
        part: k,
        results: results.to_vec(),
        counted: counted.clone(),
    };
    f.get(fr);
    f.table_slot(Sym::Helper(h(1)));
    f.op(Instruction::I32Store(mem(HEAP, F_POLL, 2)));
    cancel_slot(&mut f, m, fr, Sym::Helper(h(2)));
    f.get(fr);
    f.get(0);
    f.addr_store(u64::from(RACE_BASE));
    f.get(fr);
    task_count(&mut f);
    f.op(Instruction::I32Store(mem(
        HEAP,
        u64::from(race_len_at(m.target())),
        2,
    )));
    f.get(fr);
    f
}

/// Pushes the address of task `i` (a local) of the race frame in local 0,
/// and leaves the list's length in local `n`.
fn race_task(f: &mut Func, i: u32) {
    let bytes = i32::from(f.target.ptr_bytes());
    f.get(0);
    f.addr_load(u64::from(RACE_BASE));
    f.get(i);
    f.mul(bytes);
    f.widen_addr();
    f.addr(Instruction::I32Add);
    f.addr_load(0);
}

fn race_len(f: &mut Func) {
    let at = race_len_at(f.target);
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, u64::from(at), 2)));
}

/// Cancels every task of the race frame in local 0 in list order, but the
/// one at local `skip`, and sets local `wait` when one is left unwinding.
fn cancel_tasks(f: &mut Func, skip: Option<u32>, wait: u32) {
    let [i, c] = f.locals([Val::I32, f.ptr()]);
    f.i32(0);
    f.set(wait);
    f.i32(0);
    f.set(i);
    f.op(Instruction::Block(BlockType::Empty));
    f.op(Instruction::Loop(BlockType::Empty));
    f.get(i);
    race_len(f);
    f.op(Instruction::I32GeU);
    f.op(Instruction::BrIf(1));
    if let Some(s) = skip {
        f.get(i);
        f.get(s);
        f.op(Instruction::I32Ne);
        f.op(Instruction::If(BlockType::Empty));
    }
    race_task(f, i);
    f.set(c);
    call_cancel(f, c);
    flags_any(f, c, UNWINDING);
    f.op(Instruction::If(BlockType::Empty));
    f.i32(1);
    f.set(wait);
    f.op(Instruction::End);
    if skip.is_some() {
        f.op(Instruction::End);
    }
    f.bump(i, 1);
    f.op(Instruction::Br(0));
    f.op(Instruction::End);
    f.op(Instruction::End);
}

/// [`Helper::Race`] part 1, the poll (`crates/hd_wasm/DESIGN.md` §14.5):
/// polls the tasks in list order; the first Ready wins, and every other
/// task is cancelled in list order before it returns, the winner's value
/// waiting in the frame while a loser unwinds. A task that another task
/// cancelled cancels the race. An empty list panics.
fn race_poll(m: &Module, results: &[Val]) -> Func {
    let (area, _) = race_area(m.target(), results);
    let mut res = vec![Val::I32];
    res.extend(results.iter().copied());
    let mut f = m.func("rt:race_poll", vec![m.ptr()], res);
    let [i, c, ready, wait] = f.locals([Val::I32, m.ptr(), Val::I32, Val::I32]);
    let tmp: Vec<u32> = results.iter().map(|v| f.local(*v)).collect();
    let pending = |f: &mut Func| {
        f.i32(0);
        for v in results {
            f.push_zero(*v);
        }
        f.op(Instruction::Return);
    };
    f.get(0);
    f.helper(Helper::PollCheck);
    f.op(Instruction::If(BlockType::Empty));
    pending(&mut f);
    f.op(Instruction::End);
    let settle = |f: &mut Func| {
        f.get(wait);
        f.op(Instruction::If(BlockType::Empty));
        pending(f);
        f.op(Instruction::End);
        flags_or(f, 0, DONE);
        f.i32(1);
        for (at, v) in &area {
            f.get(0);
            f.op(Instruction::heap_load(*v, *at));
        }
        f.op(Instruction::Return);
    };
    // Settling: the winner waits while a loser unwinds.
    f.get(0);
    f.op(Instruction::I32Load(mem(HEAP, F_STATE, 2)));
    f.op(Instruction::If(BlockType::Empty));
    cancel_tasks(&mut f, None, wait);
    settle(&mut f);
    f.op(Instruction::End);
    race_len(&mut f);
    f.op(Instruction::I32Eqz);
    f.op(Instruction::If(BlockType::Empty));
    panic(&mut f, "explicit-panic: `race!` of an empty list");
    f.op(Instruction::End);
    f.op(Instruction::Block(BlockType::Empty));
    f.op(Instruction::Loop(BlockType::Empty));
    f.get(i);
    race_len(&mut f);
    f.op(Instruction::I32GeU);
    f.op(Instruction::BrIf(1));
    race_task(&mut f, i);
    f.set(c);
    f.get(c);
    f.get(c);
    f.op(Instruction::I32Load(mem(HEAP, F_POLL, 2)));
    let mut pres = vec![Val::I32];
    pres.extend(results.iter().copied());
    f.call_indirect(vec![m.ptr()], pres);
    for t in tmp.iter().rev() {
        f.set(*t);
    }
    f.set(ready);
    f.get(ready);
    f.op(Instruction::If(BlockType::Empty));
    for ((at, v), t) in area.iter().zip(&tmp) {
        f.get(0);
        f.get(*t);
        f.op(Instruction::heap_store(*v, *at));
    }
    f.get(0);
    f.i32(1);
    f.op(Instruction::I32Store(mem(HEAP, F_STATE, 2)));
    cancel_tasks(&mut f, Some(i), wait);
    settle(&mut f);
    f.op(Instruction::End);
    flags_any(&mut f, c, CANCELLED);
    f.op(Instruction::If(BlockType::Empty));
    cancel_tasks(&mut f, None, wait);
    mark_cancelled(&mut f, wait);
    pending(&mut f);
    f.op(Instruction::End);
    f.bump(i, 1);
    f.op(Instruction::Br(0));
    f.op(Instruction::End);
    f.op(Instruction::End);
    pending(&mut f);
    f
}

/// [`Helper::Race`] part 2, the cancel: every task, in list order; a
/// loser left unwinding keeps the race unwinding.
fn race_cancel(m: &Module) -> Func {
    let mut f = m.func("rt:race_cancel", vec![m.ptr()], vec![]);
    let wait = f.local(Val::I32);
    cancel_guard(&mut f);
    cancel_tasks(&mut f, None, wait);
    mark_cancelled(&mut f, wait);
    f
}

/// [`Helper::RaceDrop`]: one count less on a winner's value that no poll
/// handed out.
fn race_drop(m: &Module, results: &[Val], counted: &crate::rt::Counted) -> Func {
    let (area, _) = race_area(m.target(), results);
    let mut f = m.func("rt:race_drop", vec![m.ptr()], vec![]);
    if counted.counts() {
        f.get(0);
        f.op(Instruction::I32Load(mem(HEAP, F_STATE, 2)));
        flags_any(&mut f, 0, DONE);
        f.op(Instruction::I32Eqz);
        f.op(Instruction::I32And);
        f.op(Instruction::If(BlockType::Empty));
        let ls: Vec<u32> = area.iter().map(|(_, v)| f.local(*v)).collect();
        for ((at, v), l) in area.iter().zip(&ls) {
            f.get(0);
            f.op(Instruction::heap_load(*v, *at));
            f.set(*l);
        }
        counted.emit(&mut f, m, &|f, k| f.get(ls[k as usize]), false);
        f.op(Instruction::End);
    }
    f
}
