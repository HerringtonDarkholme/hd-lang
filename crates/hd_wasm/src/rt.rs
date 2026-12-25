//! Runtime pieces the compiler generates (`crates/hd_wasm/DESIGN.md`
//! §23.9): entry exports, panics, exchange-buffer copies, the bump-allocation
//! fallback, integer text and host provider stubs. Each is a [`Helper`],
//! built once on its first request.

use crate::op::Op as Instruction;
use hd_base::{Hash128, StageResult};
use hd_types::AdtId;
use hd_types::{Ty, TyList};
use wasm_encoder::BlockType;

use crate::Input;
use crate::layout::{Addr, Leaf, LeafOps as _};
use crate::module::{CYCLIC, DataAddr, Func, HEADER, Module, Sym, Val};
#[cfg(feature = "checked-report")]
use crate::module::{DescriptorKey, Ins};

pub(crate) mod asked;
pub(crate) mod row;
pub use row::{RowAdapter, RowEntry};
/// A 256-bit byte set: byte `b` is bit `b % 64` of word `b / 64`.
pub type ByteSet = [u64; 4];

/// A test program's unit graph in static memory ([`test_graph`]), read
/// by [`Helper::TestInitWalk`]. `at` holds `u32` words: the group offsets
/// (`groups + 1` words from word 0), each group's root units, the unit
/// offsets (`units + 1` words from word `unit_offsets`), and each unit's
/// direct dependencies; every offset is a word index into `at`.
/// `scratch` is zeroed and written: the stack, the reached units, then a
/// mark byte per unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TestGraph {
    pub at: DataAddr,
    pub unit_offsets: u32,
    pub units: u32,
    pub scratch: DataAddr,
}

/// The canonical descriptor behind a `TypeId` (`emit/dyn_value.rs`):
/// its identity key and printable name, both in static storage.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeIdParts {
    pub name: String,
    pub shown: String,
}

/// The layout of the value at a reference's address, which a vtable
/// slot reads to pass by value (`SlotRecv::ReadThrough`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RefRead {
    pub value: RefLayout,
}

/// How a vtable slot whose method has a row passes its providers on: its
/// last parameter is a context (`emit/ctx.rs`), in which it looks up the
/// key ids `ids`, the target's own row in key order, and which it passes
/// on when the target has row parameters (`forward`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SlotCtx {
    pub ids: Vec<i64>,
    pub forward: bool,
}

/// The leaves at a reference's address and their copy/release operations.
/// Direct loads and stores keep those leaves in locals; dynamic value
/// receivers and handed-in arguments use the same counts and Drop hooks.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RefLayout {
    pub size: u32,
    pub leaves: Vec<Leaf>,
    /// How the value counts: its type's shims, which run its `Drop` hooks
    /// first (`hd_layout::shims`).
    pub counted: Counted,
}

/// A root's host provider of one key of its row: the vtable of host
/// stubs (data 0), and the instance that puts it behind a reference
/// (`req.ref.host.reference-values`) when the key's trait needs one.
/// `owned` when that instance makes an object the entry then owns: a
/// bridged key's adapter (`hd_host_abi::PROVIDER_BRIDGES`), which wraps
/// the wire provider in a new adapter object. The entry releases it once
/// the root's call returns; a suspending root's frame retains its own
/// count (§23.21).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RootProvider {
    /// Its key's id, as a context holds it (`emit::ctx::key_id`).
    pub key: i64,
    /// In a program that runs steps, each key its trait supplies through
    /// its supertraits (`req.row.entail.super`) that no earlier provider
    /// of the root supplies: its id, and the path of vtable loads that
    /// widens this provider to it (`hd_mono::dyn_graph::DynPaths`).
    pub supers: Vec<(i64, Vec<u32>)>,
    pub vtable: usize,
    pub wrap: Option<Hash128>,
    pub owned: bool,
}

/// A generated function, by what it does.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Helper {
    MemoryCopy {
        source: u32,
        dest: u32,
    },
    MemoryFill(u32),
    /// A link-time fact: some reachable operation can cancel a task.
    CanCancel,
    /// Marks an explicit cancellation operation; erased before optimization.
    CancellationRoot,
    /// `hd.init`: the inits in order; a flagged one belongs to a module
    /// other than the entry's and runs as a forbidden context
    /// (`req.drive.block-on.forbidden-contexts.v2`).
    EntryInit {
        inits: Vec<(Hash128, bool)>,
    },
    /// `hd.poll(ctx)`: runs `main` with one host provider per vtable in
    /// `providers` (data 0), passes its results to `report` when there is
    /// one, then runs `then` as the script's later inits; returns the exit
    /// status (0 without a report).
    EntryPoll {
        main: Hash128,
        providers: Vec<RootProvider>,
        results: u32,
        report: Option<Hash128>,
        then: Vec<(Hash128, bool)>,
        /// A suspending root's result values: `hd.poll` builds its frame
        /// once and polls it (§23.21), answering -1 while it is Pending.
        bang: Option<Vec<Val>>,
        /// A root with a row parameter takes one context after its
        /// providers: a new one of these host providers, each under its
        /// key's id ([`root_context`]).
        context: Option<Vec<RootProvider>>,
    },
    /// `(ctx) -> status`: checked mode's entry poll (§23.24), `poll`'s
    /// answer. Once that is not Pending, it frees the wake table, releases
    /// every top-level binding ([`Helper::Teardown`]) and audits that no
    /// block is left. The audit identity travels with the helper, including
    /// through the emitted-unit cache, rather than depending on module mode.
    CheckedPoll {
        poll: Box<Helper>,
        audit: Hash128,
    },
    /// `(ctx) -> status`: `poll`'s answer, after a cycle collection
    /// (§23.28): the entry is idle when the answer is Pending, and done
    /// otherwise. Checked mode collects in [`Helper::CheckedPoll`] instead.
    CollectPoll {
        poll: Box<Helper>,
    },
    /// `hd.test(case, ctx) -> status`: a test program's one case entry.
    /// One `br_table` (Binaryen's and LLVM's switch lowering: a block per
    /// arm) picks `polls[case]`, an [`Helper::EntryPoll`] written in its
    /// arm, or called when it suspends; then [`Helper::CheckedPoll`]'s
    /// end, or [`Helper::CollectPoll`]'s. A checked case's instance may
    /// serve the next body (a property's), so that end then runs
    /// `reinit`, every module's init again, which gives it the bindings a
    /// fresh instance has. A case number past the arms traps. An instance's exports and functions, which
    /// V8 builds per instantiate, then grow by one function per case: its
    /// body (#1902). Over [`DISPATCH_ARMS`] cases the arms call
    /// [`Helper::TestPollPart`]s instead, a tree of bounded functions.
    TestPoll {
        polls: Vec<Helper>,
        reinit: Vec<Hash128>,
    },
    /// `(unit)`: a test program's unit dispatch, which runs the inits
    /// `inits[unit]` as [`Helper::EntryInit`] runs them, in arms as
    /// [`Helper::TestPoll`] has; [`Helper::TestInitWalk`] calls it.
    TestInit {
        inits: Vec<Vec<(Hash128, bool)>>,
    },
    /// `(case, ctx) -> status`: the cases `polls` of a [`Helper::TestPoll`]
    /// too many for one function ([`DISPATCH_ARMS`]), dispatched the same
    /// way by `case` relative to the first, with no end of their own.
    TestPollPart {
        polls: Vec<Helper>,
    },
    /// `hd.test.init(group)`: marks the units `graph` says the group
    /// reaches, by a descending sweep over a byte per unit in static
    /// memory, and runs each in number order through [`Helper::TestInit`]
    /// over `inits`, one list per unit. A call costs O(units + edges), and
    /// no call nests: a chain of modules is a loop, not a recursion.
    TestInitWalk {
        inits: Vec<Vec<(Hash128, bool)>>,
        graph: TestGraph,
    },
    /// `(unit)`: the units `inits` of a [`Helper::TestInit`] too many
    /// for one function, as [`Helper::TestPollPart`] holds cases.
    TestInitPart {
        inits: Vec<Vec<(Hash128, bool)>>,
    },
    /// `hd.reset()`: after a REPL input that trapped
    /// ([`crate::Entry::Inputs`]), clears what the trap left set: the
    /// forbidden-context and abandon counters, the root and its owner, the
    /// wake table (left to leak, as its frames may be gone) and a release
    /// in progress. The bindings and the heap stay.
    EntryReset,
    /// `()`: checked mode releases the counted references that each
    /// top-level binding holds, and zeroes them, before the audit at an
    /// entry's end.
    Teardown,
    /// `()`: a cycle collection (§23.28): std's `collect` with the three
    /// function values below, whose environments are empty.
    Collect,
    /// `(env, block, ctx)`: the collector's `trace`, the release glue that
    /// the descriptor of the object at `block` names, run on its payload
    /// while std's `release` hands each reference to the collector.
    CycleTrace,
    /// `(env, address, ctx)`: the collector's `release`, one count less on
    /// what `address` is in ([`Helper::ReleaseRef`]).
    CycleRelease,
    /// `(env, block, ctx)`: the collector's `free`, std's `free` of the
    /// block.
    CycleFree,
    /// `(address)`: tags the new frame at `address` for the collector
    /// (std's `opaque` entry). Idle frames use their release glue for
    /// tracing; a running frame's saved slots are stale and not entered.
    Opaque,
    /// `()`: the panic report `MESSAGE` (`CATEGORY: TEXT`), then a trap.
    Panic(String),
    /// `(text)`: the `explicit-panic` report of `panic(text)`.
    PanicStr,
    /// `(category, message)`: std's `panic_with`, whose report shows the
    /// message after the category when it is not empty
    /// (`flow.panic.report`).
    PanicWith,
    /// `(text) -> len`: copies a string into the exchange buffer at 0,
    /// growing the buffer to fit, and returns its length.
    ToBuf,
    /// `(size) -> address`: `size` bytes of the heap, 8-aligned, from the
    /// bump pointer; the heap grows to fit, and a refused growth is
    /// `heap-exhausted`.
    Alloc,
    /// `(size, descriptor) -> address`: a new counted object (§23.4) of
    /// `size` payload bytes, from std's allocator: its count 1 and its
    /// descriptor word, the table slot of its release glue plus
    /// one, or 0 when its payload holds no counted reference and has no
    /// `std.rt.Drop` hook. The address is its payload's.
    New,
    /// The same ABI as New, with a statically known payload size.
    NewFixed {
        size: u32,
    },
    /// `() -> address`: a block of the known small class `class`, of
    /// `bytes` bytes, with page-list maintenance on the std slow path.
    AllocClass {
        class: u32,
        bytes: u32,
    },
    /// Free an object using its descriptor class when available.
    FreeClass,
    /// Free an object using its already loaded descriptor and decoded class.
    FreeClassLoaded,
    /// `(frame)`: frees the frame at payload start `frame`, which its
    /// invocation made and still holds alone, at a Ready exit (#1707): one
    /// count, never shared, never a cycle candidate, and its release glue
    /// would release nothing, so it takes no count, no drain and no glue.
    FreeFrame,
    /// `(len) -> address`: a new string buffer (§23.7) of `len` bytes, a
    /// counted object with nothing to release in it.
    Str,
    /// `(address)`: one count less on the object that holds `address`. At
    /// its last count, the references in its payload are released through
    /// its descriptor and its block is freed.
    ReleaseRef,
    /// `(block)`: a block whose last count [`Helper::ReleaseRef`] took
    /// while no release runs: releases its payload's references through its
    /// descriptor, frees it, then does the same for each block the releases
    /// queued.
    ReleaseDrain,
    /// Count a statically known payload start without a block lookup.
    RetainKnown,
    ReleaseKnown,
    /// `(payload)`: one more count on each part of a new object's
    /// payload, laid out as `leaves`, that its construction copied in:
    /// each part's first leaf and how its type counts.
    RetainFields {
        leaves: Vec<Leaf>,
        parts: Vec<(u32, Counted)>,
    },
    /// `(values)`: a value in locals whose release runs a hook in place:
    /// stores it in a frame slot laid out as `leaves`, `size` bytes, in
    /// heap form, then calls its in-place release shim `shim` there.
    ReleaseSpilled {
        size: u32,
        leaves: Vec<Leaf>,
        shim: Hash128,
    },
    /// `(payload)`: the release glue of an object whose payload is laid
    /// out as `leaves`: one count less on each part, by its first leaf
    /// and how its type counts. A part whose type holds a `std.rt.Drop`
    /// hook runs it in its release shim. The cycle collector's drain
    /// reruns this same glue.
    DropParts {
        leaves: Vec<Leaf>,
        parts: Vec<(u32, Counted)>,
    },
    /// `(capacity) -> buffer`: a new, empty list buffer with room for
    /// `capacity` elements laid out as `elem`.
    ListBuf {
        elem: Elem,
    },
    /// `(payload)`: the release glue of a list buffer: one count less on
    /// each counted reference of each element.
    DropElems {
        elem: Elem,
    },
    /// `(ctx, key) -> entry`: the entry of key id `key` in context `ctx`
    /// ([`ctx_elem`]), `LIST_ELEMS` before it. Checking covers every key a
    /// body looks up, so a miss is internal and traps.
    CtxFind,
    /// `(n, base) -> ctx`: a new context of `n` entries, which the caller
    /// fills, then the entries of context `base` (0 for none), which take
    /// counts of their own.
    CtxNew,
    /// A checked function-row evidence wrapper, using the function-value ABI.
    RowAdapter(RowAdapter),
    /// `(at, n)`: the `n` elements at `at`, just copied from a buffer that
    /// keeps them too, take their own counts: a collection's is one more
    /// count on its buffer (`types.coll.clone`).
    CopyElems {
        elem: Elem,
    },
    /// `() -> u64`: the next deterministic per-map seed for this run.
    MapSeed,
    /// `(data, params..) -> results`: a vtable slot (`emit/dyn_value.rs`):
    /// calls `target` with the payload, loaded from the box at `data` as
    /// `leaves`, or `data` itself without them, then the parameters.
    /// The dynamic call hands in open values and synchronous inline Drop
    /// values, and lends the others. `receiver` holds its ownership walk;
    /// `own` holds each ordinary argument's width and ownership walk. The
    /// slot counts a copy of each lent value that `target` owns. `given`
    /// holds each handed-in argument, by its index in `own`, that `target`
    /// only borrows, and its layout: the slot releases
    /// it after the call, including its Drop hooks. With `body`, it calls
    /// `target`'s body on its fresh path instead of its cold constructor,
    /// for a target that completes at once (#2419): `results` are then the
    /// method's, and the body's frame, always 0, is dropped. With `table`,
    /// a host handle's default body slot (`boundary.rs`), the receiver is
    /// the trait value of `data` and that module vtable, whose unit is
    /// never stored ([`crate::module::Module::in_order`]).
    DynSlot {
        target: Hash128,
        body: bool,
        retained_result: Counted,
        leaves: Option<Vec<Leaf>>,
        table: Option<usize>,
        params: Vec<Val>,
        results: Vec<Val>,
        receiver: Counted,
        own: Vec<(u32, Counted)>,
        given: Vec<(u32, RefLayout)>,
        ctx: Option<SlotCtx>,
    },
    /// `(ref, params..) -> results`: a vtable slot whose payload is a
    /// reference and whose target takes the value: loads its leaves from
    /// that address, calls `target`, then releases the value read.
    DynRead {
        target: Hash128,
        retained_result: Counted,
        read: RefRead,
        params: Vec<Val>,
        results: Vec<Val>,
        receiver: Counted,
        own: Vec<(u32, Counted)>,
        given: Vec<(u32, RefLayout)>,
        ctx: Option<SlotCtx>,
    },
    /// `() -> TypeId`: a `TypeId` addressing its static descriptor.
    TypeIdOf(TypeIdParts),
    /// `() -> address`: the canonical static descriptor of a type.
    TypeInfo(TypeIdParts),
    /// `(data) -> TypeId`: a vtable's `runtime_type` slot, the `TypeId`
    /// of the type the vtable is built at.
    RuntimeType(TypeIdParts),
    /// A vtable slot no call reaches: it traps.
    DynTrap {
        params: Vec<Val>,
        results: Vec<Val>,
    },
    /// `(left, left_len, right, right_len) -> (address, length)`: takes the
    /// left string's count. An unshared buffer with tail room is extended in
    /// place; otherwise its bytes move to a buffer with doubled capacity.
    StrAppend,
    /// `(value: i64, destination: i32) -> (start, length)`: writes decimal
    /// bytes into the tail of twenty bytes of caller-owned room.
    FmtInt {
        signed: bool,
    },
    /// `(a, b) -> bool`: two strings' bytes are equal.
    StrEq,
    /// `(at, len, from) -> index` for a constant set, else `(at, len, from,
    /// w0, w1, w2, w3) -> index`: std's `bytes_index_set`, the first byte at
    /// or after `from` in the 256-bit set, or `len` (#428).
    BytesIndexSet(Option<ByteSet>),
    /// `(at, len, from, byte) -> index`: std's `bytes_index`, the first
    /// byte at or after `from` equal to `byte`, or `len` (#428).
    BytesIndex,
    /// `(at, len, from, first, last, gap) -> index`: std's
    /// `bytes_index_pair`, the first offset `i` at or after `from` with
    /// `i + gap < len`, byte `i` equal to `first` and byte `i + gap` equal
    /// to `last`, or `len` (#428).
    BytesIndexPair,
    /// `(left_at, left_len, right_at, right_len) -> index`: std's
    /// `bytes_mismatch`, the offset of the first differing byte, else the
    /// shorter length (#428). [`Helper::StrEq`] calls it.
    BytesMismatch,
    /// `(text) -> result`: the `hd:prim` import `name` (spec/std/README.md,
    /// "Standard library primitives"). The string argument goes in the
    /// exchange buffer, its length the import's parameter; a string result
    /// (`result` none) comes back there, in the host codec, and is copied
    /// into a new buffer, and a scalar result is the import's own.
    HostPrim {
        name: String,
        result: Option<Val>,
    },
    /// The forbidden-context check of `block_on`
    /// (`req.drive.block-on.forbidden-contexts.v2`).
    ForbidCheck,
    /// A host provider's vtable slot for a method that may wait
    /// (`crates/hd_run_wasmtime/DESIGN.md` §17.2): `(data, arguments) ->
    /// frame`, a cold leaf frame (`task.rs`) holding the arguments laid
    /// out as `area`, whose poll is [`Helper::HostPoll`].
    HostCold {
        module: String,
        method: String,
        args: Vec<crate::task::HostArg>,
        area: Elem,
        counts: Box<HostCounts>,
        res: crate::task::HostRes,
    },
    /// `(frame) -> (ready, results)`: the leaf's `.start`, then its
    /// `.finish` once the wake table holds its handle.
    HostPoll {
        blocking: bool,
        module: String,
        method: String,
        args: Vec<crate::task::HostArg>,
        area: Elem,
        res: crate::task::HostRes,
    },
    /// `(frame)`: a leaf's cancel, which aborts a waiting call.
    HostCancel,
    /// A host provider's drive slot for a method that may wait (§23.39):
    /// `(data, arguments) -> (frame, results)`. It calls `.start` at once;
    /// only a call the host left pending gets a leaf frame and zero results.
    /// A blocking slot takes a final caller-local buffer instead of allocating
    /// a frame; its terminal callback releases transferred argument counts.
    HostDrive {
        blocking: bool,
        module: String,
        method: String,
        args: Vec<crate::task::HostArg>,
        area: Elem,
        counts: Box<HostCounts>,
        res: crate::task::HostRes,
    },
    /// The drive slot beside cold slot `cold` (§23.39): `(params) ->
    /// (frame, results)`. It calls `cold` and polls its frame once; a
    /// Ready frame is released and 0 returned with the results, a Pending
    /// one returned with zero results. Blocking slots take and ignore an
    /// additional caller buffer: an hd-provider's frame stays owned.
    Drive {
        blocking: bool,
        cold: Box<Helper>,
        params: Vec<Val>,
        results: Vec<Val>,
    },
    /// A host provider's vtable slot for a method that never waits:
    /// `(data, arguments) -> results`, one import call, its structured
    /// arguments and result in the exchange buffer (`boundary.rs`).
    HostCall {
        module: String,
        method: String,
        args: Vec<crate::task::HostArg>,
        result: crate::boundary::CallRes,
        owned: Option<Elem>,
    },
    /// `(data, params, ctx?) -> results`: a host handle's vtable slot,
    /// which calls `inner`, a host call or a cold leaf, with the handle
    /// number from the box at `data` first (`boundary.rs`). With `ctx`, it
    /// takes the context its method's slot shape has last, and ignores it.
    HandleSlot {
        inner: Box<Helper>,
        params: Vec<Val>,
        ctx: bool,
        results: Vec<Val>,
    },
    /// `(payload)`: remove the package handle's host binding on last release.
    PackageHandleRelease {
        module: String,
    },
    /// `(end)`: grows the exchange buffer to `end` bytes.
    Fit,
    /// `(off, v: i64) -> off'`: unsigned LEB128 into the buffer.
    LebPut,
    /// `(off) -> (v: i64, off')`: unsigned LEB128 from the buffer.
    LebGet,
    /// `(off, values) -> off'`: a boundary value's encoder.
    Enc(crate::boundary::LTy),
    /// `(off) -> (values, off')`: a boundary value's decoder.
    Dec(crate::boundary::LTy),
    /// `() -> frame`: a new frame of the suspending instance (§23.21).
    Frame(Hash128),
    /// (frame, scalar-base, own, handoff) -> (frame, own).
    FrameEnsure(Hash128),
    /// `(frame) -> i32`: a poll's runtime checks; 1 answers Pending.
    PollCheck,
    /// `(frame) -> i32`: a cancel's runtime checks; 0 leaves the frame.
    CancelCheck,
    /// `() -> i32`: starts a cancel's `ABANDONED` carry.
    CancelEnter,
    /// `(frame, seen)`: ends it.
    CancelLeave,
    /// `(frame) -> i32`: a point's cancellation of the child its frame
    /// holds, bracketed as a cancel; 1 when the child is left unwinding.
    CancelChild,
    /// `(n)`: `hd.wake(n)`, the completed handles into the wake table.
    WakeMark,
    /// `(h) -> i32`: whether handle `h` completed, which it takes.
    WakeTake,
    /// `(handle) -> address`: grows the 16-byte wake registrations.
    WakeSlot,
    /// `(handle)`: registers the current waker, or removes it.
    WakeRegister,
    WakeRemove,
    /// `(node, bit)`: marks the child and each enclosing join!.
    WakeSignal,
    /// `(mask) -> node`; `(node)` updates its enclosing waker.
    WakerNew,
    WakerParent,
    /// Weak registry allocation, lookup and node release glue.
    WakerSlot,
    WakerLive,
    WakerDrop,
    /// `(head slot, parent, bit)`: adds a distinct waiter; `(head)` notifies it.
    WakeLink,
    WakeNotify,
    /// `hd.cancel` and `hd.abandon`: cancels the pending root, under
    /// `abandon()` for the second.
    EntryCancel {
        abandon: bool,
    },
    /// `hd.scenario.cleanup`: `() -> i32`, a call of the scenario's
    /// top-level `cleanup_ran`.
    EntryCall {
        func: Hash128,
    },
    /// `(address)`: one more count on what the address is in, when the
    /// program counts.
    RetainAny,
    /// `(payload)`: one count less on a frame's child.
    ChildDrop,
    /// `(task) -> frame`: `cancel!`'s cleanup frame (`task.rs`).
    CleanupCold,
    /// `(frame) -> (ready, abandoned)`.
    CleanupPoll,
    /// `(frame)`.
    CleanupCancel,
    /// `() -> frame`: a frame that never completes, of results `results`.
    PendingCold {
        results: Vec<Val>,
    },
    /// `(frame) -> (ready, results)`: always Pending.
    PendingPoll {
        results: Vec<Val>,
    },
    /// `(frame)`.
    PendingCancel,
    /// `() -> cell`: a wait cell, `{waiter edges, epoch}`, that hd code
    /// waits on and signals (`task.rs`, std's `Channel`).
    WaitCell,
    /// `(cell) -> frame`: a frame that completes once `cell` is signalled
    /// after the frame was made.
    WaitCold,
    /// `(frame) -> (ready)`.
    WaitPoll,
    /// `(cell)`: wakes every frame waiting on `cell`.
    WaitSignal,
    /// `(code, env)`: installs std's idle hook (`task.rs`, std's
    /// `ManualClock`).
    IdleHook,
    /// `()`: runs the idle hook, if one is installed; the drivers call it
    /// where they would wait for the host.
    IdleWake,
    /// `hd.thread(block, stopped)`, the export a thread's instance runs
    /// (`module.rt.thread.spawn`); see [`thread_start`].
    ThreadStart,
    /// `() -> completions`: `block_on`'s wait: [`Helper::IdleWake`] first,
    /// and no host completion when the hook readied something, else the
    /// host's `block`.
    IdleBlock,
    /// `race!`'s frame over a list of tasks of results `results`: part 0
    /// `(list) -> frame`, 1 its poll, 2 its cancel.
    Race {
        part: u8,
        results: Vec<Val>,
        counted: Counted,
    },
    /// `(payload)`: a race frame's glue.
    RaceDrop {
        results: Vec<Val>,
        counted: Counted,
    },
    /// A flat homogeneous all frame: constructor, poll, cancel, release
    /// glue, ready-tree traversal, and first-poll tree initialization.
    All {
        part: u8,
        elem: Elem,
    },
    /// The immutable host path dialect, cached on first use.
    PathIsWindows,
    /// `(ctx) -> string`: `std.remote.step_foreign`, the name of the
    /// first key whose provider in context `ctx` is not the running
    /// root's own ([`step_foreign`]); empty when there is none.
    StepForeign,
    /// New with one trailing candidate-slot word, only for cycle-capable
    /// allocations in a program that starts threads. Payload offsets stay
    /// unchanged; unused slots need no initialization before buffering.
    NewCycle,
    NewFixedCycle {
        size: u32,
    },
}

/// A list's element as the list glue sees it: its stride, its values in
/// memory, how they count, and whether the list's header and buffers take
/// part in cycle collection (`crate::cycle`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Elem {
    pub size: u32,
    pub leaves: Vec<Leaf>,
    /// How an element counts: its type's shims (`hd_layout::shims`).
    pub counted: Counted,
    /// A host argument area's arguments, each by its first leaf and how
    /// its type counts, hooks in its shims; none for a list's element.
    pub parts: Vec<(u32, Counted)>,
    pub cyclic: bool,
    /// Its one counted value is the address of a block with nothing to
    /// release in it ([`leaf_object`]): a release frees the block at its
    /// last count, with no drain ([`release_leaf`]).
    pub leaf: bool,
}

/// Count ownership of a host slot's argument record. Value indices refer
/// to the shared area layout, so the slot stores that layout only once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HostCounts {
    pub borrowed: Vec<(u32, Counted)>,
    pub owned: Vec<(u32, Counted)>,
}

/// How a value of a layout record's type counts (`hd_layout::shims`):
/// nothing, one address among its values, a collection's buffer, an
/// optional's one address, null when it holds nothing, or its retain and
/// release shims (their keys, the value's width, and whether the release
/// runs a `Drop` hook).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Counted {
    #[default]
    None,
    Address {
        index: u32,
        known: bool,
    },
    /// A sum whose one counted address says its variant: null for the
    /// empty one. It counts only when not null, as the variant's test
    /// would, so an empty optional makes no count call.
    Optional {
        index: u32,
        known: bool,
    },
    Shims(Box<ShimSyms>),
}

/// A type's retain and release shim keys (`Module::shim_key`), the width
/// of its values, and whether its release runs a `Drop` hook.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShimSyms {
    pub retain: Hash128,
    pub release: Hash128,
    /// The by-value forms of a struct or tuple kept by address, for a
    /// value in Wasm locals (the in-place forms' own keys otherwise).
    pub retain_value: Hash128,
    pub release_value: Hash128,
    pub width: u32,
    pub hooked: bool,
    /// Which shims take the value by address and count it where it lives
    /// (`hd_layout::shims::in_place`): the release, the retain; with the
    /// value's layout, its leaves and size, for the address of its first
    /// leaf and for the frame slot a hooked release in locals spills to.
    pub release_at: bool,
    pub retain_at: bool,
    pub in_place: Option<Box<(u32, Vec<Leaf>)>>,
    /// A struct or tuple of at most [`GLUE_ADDRESSES`] counted addresses,
    /// with no hook and no switch: each one's count, which runtime glue
    /// states inline ([`Counted::emit_glue`]).
    pub small: Option<Box<[Counted]>>,
    /// A sum's test, at the count site, of the variants its shim counts
    /// nothing for ([`Skip`]).
    pub skip: Option<Skip>,
}

/// The test, at a count site, that skips a shim's call for a sum's
/// variant whose payload counts nothing (`Null`, a number), as an
/// inlined drop glue's switch does nothing on such arms (rustc's
/// `drop_in_place` of an enum, inlined by LLVM): the discriminant cell's
/// value `cell` among the value's values and its leaf; the cell values
/// that call, bit `r - lo` of `mask`; and `then`, one variant whose one
/// counted field is such a sum (`V(Value)`): its cell value and the
/// field's test. A value no variant writes may answer either way, so the
/// test only ever drops calls that count nothing. Per count: a load or
/// a local, a shift and a branch per level.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Skip {
    pub cell: u32,
    pub leaf: Leaf,
    pub lo: u32,
    pub mask: u64,
    pub then: Option<Box<(u32, Skip)>>,
}

impl Skip {
    /// `call`, under `skip`'s test when there is one; `at` pushes the
    /// cell, the value's `k`th value at leaf `leaf`.
    fn guard(
        skip: Option<&Skip>,
        f: &mut Func,
        at: &dyn Fn(&mut Func, &Leaf, u32),
        call: &dyn Fn(&mut Func),
    ) {
        let Some(k) = skip else {
            return call(f);
        };
        k.emit(f, at);
        f.op(Instruction::If(BlockType::Empty));
        call(f);
        f.op(Instruction::End);
    }

    /// Pushes whether the value calls: one load of the cell and one
    /// compare (calling values in a row from `lo`) or mask test, then the
    /// delegated variant's own when the cell says it.
    fn emit(&self, f: &mut Func, at: &dyn Fn(&mut Func, &Leaf, u32)) {
        let c = f.local(Val::I32);
        at(f, &self.leaf, self.cell);
        f.set(c);
        let run = self.mask.wrapping_add(1) & self.mask == 0;
        if !run {
            f.op(Instruction::I64Const(self.mask.cast_signed()));
        }
        f.get(c);
        if self.lo != 0 {
            f.u32(self.lo);
            f.op(Instruction::I32Sub);
        }
        if run {
            f.u32(self.mask.count_ones());
            f.op(Instruction::I32LtU);
        } else {
            f.op(Instruction::I64ExtendI32U);
            f.op(Instruction::I64ShrU);
            f.op(Instruction::I32WrapI64);
            f.and(1);
        }
        let Some(then) = &self.then else { return };
        let go = f.local(Val::I32);
        f.set(go);
        f.get(c);
        f.u32(then.0);
        f.op(Instruction::I32Eq);
        f.op(Instruction::If(BlockType::Empty));
        then.1.emit(f, at);
        f.set(go);
        f.op(Instruction::End);
        f.get(go);
    }

    /// The part's test at byte `off` of a parent whose `index(k)`th
    /// value is the part's `k`th.
    fn within(mut self, off: u32, index: &dyn Fn(u32) -> u32) -> Self {
        self.cell = index(self.cell);
        self.leaf.offset += off;
        self.then = self.then.map(|t| Box::new((t.0, t.1.within(off, index))));
        self
    }
}

/// The [`Skip`] of a `t` value counting `portion`: a sum whose cell
/// values a variant writes, at most 64 from the first that calls, say
/// which variants' payloads count; an untagged variant's niche that is a
/// nested sum's cell answers by that sum's test, and one tagged variant
/// whose one counted field is a sum delegates to its test. A struct or
/// tuple of one counted part has that part's, where it lies. Nothing for
/// a type that holds a `Drop` hook. O(its variants' fields + 64) per type
/// and nested part.
fn skip_of(
    input: &Input<'_>,
    t: Ty,
    portion: hd_layout::shims::Portion,
) -> StageResult<Option<Skip>> {
    use hd_layout::shims::{Count, Shim};
    let (pool, env) = (input.pool, input.env);
    if crate::layout::holds_drop(pool, env, t) {
        return Ok(None);
    }
    let counts = |p: Ty| {
        Ok::<_, hd_base::NotImplemented>(
            (input.shim)(p, Shim::Release, portion, false)?.0 != Count::None,
        )
    };
    let Some(flat) = crate::layout::flat(pool, env, t)? else {
        let ms = crate::layout::members(pool, env, t)?;
        let mut counted = Vec::new();
        for (k, &p) in ms.tys.iter().enumerate() {
            if counts(p)? {
                counted.push(k);
            }
        }
        let &[k] = counted.as_slice() else {
            return Ok(None);
        };
        let first = ms.parts[k].first_leaf();
        return Ok(skip_of(input, ms.tys[k], portion)?
            .map(|s| s.within(ms.parts[k].offset, &|i| first + i)));
    };
    let (Some(d), Some(vs)) = (flat.cell(), crate::layout::variants(pool, env, t)) else {
        return Ok(None);
    };
    // The values a variant writes: the cell's valid range, a tag's or a
    // niche holder's with the niche values above it (`Niche::reserve`).
    let Some(valid) = flat.mem.niche.filter(|n| n.offset == d.leaf.offset) else {
        return Ok(None);
    };
    let untagged = match d.enc {
        hd_layout::Enc::Niche { untagged, .. } => Some(untagged as usize),
        hd_layout::Enc::Direct => None,
    };
    let (mut own, mut shared, mut then) = (vec![false; vs.len()], None, None);
    for (v, fields) in vs.iter().enumerate() {
        let mut counted = Vec::new();
        for (f, &p) in fields.iter().enumerate() {
            if counts(p)? {
                counted.push((f, p));
            }
        }
        let inner = match counted.as_slice() {
            [] => continue,
            &[(f, p)] => {
                let at = flat.positions[v][f].clone();
                let index = move |k: u32| at.get(k as usize).copied().unwrap_or(u32::MAX);
                skip_of(input, p, portion)?.map(|s| s.within(flat.offsets[v][f], &index))
            }
            _ => None,
        };
        let raw = d.enc.raw(u32::try_from(v).unwrap_or(u32::MAX));
        match (inner, raw) {
            // The untagged variant's niche is that sum's own cell.
            (Some(s), None) if untagged == Some(v) && s.leaf.offset == d.leaf.offset => {
                shared = Some((v, s));
            }
            (Some(s), Some(raw)) if then.is_none() => then = Some((raw, s)),
            _ => own[v] = true,
        }
    }
    // Each value a variant writes that calls: its variant counts, or the
    // nested sum it reads as says so, its delegated value included.
    // An 8-byte address's valid range is past any skip's 256 values.
    let (Ok(start), Ok(end), Ok(max)) = (
        u32::try_from(valid.start),
        u32::try_from(valid.end),
        u32::try_from(valid.max()),
    ) else {
        return Ok(None);
    };
    let size = end.wrapping_sub(start) & max;
    if size >= 256 {
        return Ok(None);
    }
    let mut calls = Vec::new();
    for k in 0..=size {
        let r = start.wrapping_add(k) & max;
        let v = d.enc.reads(r) as usize;
        let yes = match &shared {
            Some((u, s)) if *u == v => {
                let bit = r.wrapping_sub(s.lo);
                s.then.as_ref().is_some_and(|t| t.0 == r) || bit < 64 && (s.mask >> bit) & 1 == 1
            }
            _ => own.get(v).copied().unwrap_or(true),
        };
        if yes {
            calls.push(r);
        }
    }
    let lo = calls.iter().copied().min().unwrap_or(0);
    if calls.iter().any(|&r| r - lo >= 64) || calls.len() == size as usize + 1 {
        return Ok(None);
    }
    let mask = calls.iter().fold(0u64, |m, &r| m | 1 << (r - lo));
    let then = then.filter(|t| !calls.contains(&t.0)).map(Box::new);
    Ok(Some(Skip {
        cell: d.value,
        leaf: d.leaf,
        lo,
        mask,
        then,
    }))
}

impl Counted {
    /// Whether a value of the type counts anything.
    #[must_use]
    pub fn counts(&self) -> bool {
        *self != Counted::None
    }

    /// Whether the value holds a `Drop` value by value, so it is unique:
    /// its release runs the hook, and no retain makes a second owner.
    #[must_use]
    pub fn unique(&self) -> bool {
        matches!(self, Counted::Shims(s) if s.hooked)
    }

    /// One count more (`retain`) or less on the value whose `k`th value
    /// `get` pushes: the address's count call, or a call of the shim.
    pub(crate) fn emit(
        &self,
        f: &mut Func,
        m: &Module,
        get: &dyn Fn(&mut Func, u32),
        retain: bool,
    ) {
        match *self {
            Counted::None => {}
            Counted::Address { index, known } => {
                get(f, index);
                let addr = if known { Addr::Known } else { Addr::Ref };
                if retain {
                    retain_call(m)(f, addr);
                } else {
                    release_call(f, addr);
                }
            }
            Counted::Optional { index, known } => {
                get(f, index);
                f.addr_nonzero();
                f.op(Instruction::If(BlockType::Empty));
                Counted::Address { index, known }.emit(f, m, get, retain);
                f.op(Instruction::End);
            }
            Counted::Shims(ref s) => {
                let ShimSyms {
                    retain_value,
                    release,
                    release_value,
                    width,
                    hooked,
                    release_at,
                    ref in_place,
                    ..
                } = **s;
                Skip::guard(s.skip.as_ref(), f, &|f, _, cell| get(f, cell), &|f| {
                    for k in 0..width {
                        get(f, k);
                    }
                    match in_place {
                        // Only a release that runs a hook spills: the hook
                        // runs on the value where it lives.
                        Some(layout) if !retain && release_at && hooked => {
                            f.helper(Helper::ReleaseSpilled {
                                size: layout.0,
                                leaves: layout.1.clone(),
                                shim: release,
                            });
                        }
                        _ if retain => f.call(Sym::Shim(retain_value, true, width, false)),
                        _ => f.call(Sym::Shim(release_value, false, width, hooked)),
                    }
                });
            }
        }
    }

    /// [`Counted::emit`] of a value kept in memory: a release that runs
    /// in place gets the address `addr` pushes, the payload address of
    /// the value's first leaf at `first` bytes; any other count, its
    /// values, as `emit` does.
    pub(crate) fn emit_at(
        &self,
        f: &mut Func,
        m: &Module,
        addr: &dyn Fn(&mut Func),
        get: &dyn Fn(&mut Func, u32),
        retain: bool,
    ) {
        match self {
            Counted::Shims(s) if if retain { s.retain_at } else { s.release_at } => {
                // The cell loads where the value lies.
                let cell = |f: &mut Func, leaf: &Leaf, _| {
                    addr(f);
                    f.op(leaf.load(0));
                };
                Skip::guard(s.skip.as_ref(), f, &cell, &|f| {
                    addr(f);
                    if retain {
                        f.call(Sym::Shim(s.retain, true, 1, false));
                    } else {
                        f.call(Sym::Shim(s.release, false, 1, s.hooked));
                    }
                });
            }
            _ => self.emit(f, m, get, retain),
        }
    }

    /// The byte offset of the value's first leaf in its own layout, for
    /// an address found from where that leaf is stored.
    pub(crate) fn first_offset(&self) -> u32 {
        match self {
            Counted::Shims(s) => s
                .in_place
                .as_ref()
                .and_then(|l| l.1.first())
                .map_or(0, |l| l.offset),
            _ => 0,
        }
    }
}

/// How a value of `t` counts, its shims queued for the drain when it has
/// them (`Module::shim_key`): both kinds, since the glue that calls them
/// is built at link, after the drain; one no glue reaches is not linked.
pub(crate) fn counted_of(input: &Input<'_>, m: &mut Module, t: Ty) -> StageResult<Counted> {
    counted_of_portion(input, m, t, hd_layout::shims::Portion::All)
}

/// Whether a `t` value counts one address whose block holds nothing to
/// release ([`Elem::leaf`]): a string's bytes, a counted thin reference
/// to a value that counts nothing and has no `Drop` hook, or an optional
/// of one. O(the optional's fields), each count memoized.
pub(crate) fn leaf_object(input: &Input<'_>, t: Ty) -> StageResult<bool> {
    use hd_layout::shims::{Count, Portion, Shim};
    let (pool, env) = (input.pool, input.env);
    let count = |t| (input.shim)(t, Shim::Release, Portion::All, false).map(|c| c.0);
    let Count::Address { known, .. } = count(t)? else {
        return Ok(false);
    };
    if let Some(vs) = crate::layout::variants(pool, env, t) {
        let mut counting = Vec::new();
        for &p in vs.iter().flatten() {
            if count(p)? != Count::None {
                counting.push(p);
            }
        }
        return match counting[..] {
            [p] => leaf_object(input, p),
            _ => Ok(false),
        };
    }
    Ok(match pool.get(crate::layout::strip_newtype(pool, env, t)) {
        hd_types::TyData::Prim(hd_types::Prim::String) => true,
        hd_types::TyData::Ref { inner, .. } => {
            known && count(inner)? == Count::None && !crate::layout::holds_drop(pool, env, inner)
        }
        _ => false,
    })
}

/// [`counted_of`] of `portion` of the value's counted parts.
pub(crate) fn counted_of_portion(
    input: &Input<'_>,
    m: &mut Module,
    t: Ty,
    portion: hd_layout::shims::Portion,
) -> StageResult<Counted> {
    use hd_layout::shims::{Count, Shim};
    let (count, shape, _) = (input.shim)(t, Shim::Release, portion, false)?;
    Ok(match count {
        Count::None => Counted::None,
        // An optional whose empty variant is its address null
        // (`shims::null_niche`) counts under that test.
        Count::Address { index, known }
            if crate::layout::variants(input.pool, input.env, t).is_some() =>
        {
            Counted::Optional { index, known }
        }
        Count::Address { index, known } => Counted::Address { index, known },
        Count::Parts | Count::Call => {
            use hd_layout::shims::{Shim, in_place};
            let release_at = in_place(input.pool, input.env, t, Shim::Release, portion);
            let retain_at = in_place(input.pool, input.env, t, Shim::Retain, portion);
            let layout = if release_at || retain_at {
                let mem = crate::layout::mem(input.pool, input.env, t)?;
                Some(Box::new((mem.size, mem.leaves)))
            } else {
                None
            };
            let hooked = hd_layout::shims::hooked(input.pool, input.env, t, Shim::Release, portion);
            let retain = m.shim_key(t, shape, Shim::Retain, portion, false);
            let release = m.shim_key(t, shape, Shim::Release, portion, false);
            // A value in locals takes the by-value forms, linked only where
            // one is used; a release that runs a hook stays in place.
            let retain_value = if retain_at {
                m.shim_key(t, shape, Shim::Retain, portion, true)
            } else {
                retain
            };
            let release_value = if release_at && !hooked {
                m.shim_key(t, shape, Shim::Release, portion, true)
            } else {
                release
            };
            Counted::Shims(Box::new(ShimSyms {
                retain,
                release,
                retain_value,
                release_value,
                width: u32::try_from(crate::layout::vals(input.pool, input.env, t)?.len())
                    .unwrap_or(u32::MAX),
                hooked,
                release_at,
                retain_at,
                in_place: layout,
                small: {
                    let mut each = Vec::new();
                    addresses(input, t, portion, 0, &mut each)?.then(|| each.into())
                },
                skip: if hooked {
                    None
                } else {
                    skip_of(input, t, portion)?
                },
            }))
        }
    })
}

/// The symbol of `t`'s in-place retain (`retain`) or release shim, when a
/// count of a `t` where it lives calls it: queued alone. A shim counting
/// a part in place (`hd_layout::shims`, `IN_PLACE`) calls only this, so
/// asking [`counted_of_portion`] there would queue the part type's other
/// forms too, each O(its values) for a nest of by-address tuples (#2402),
/// as rustc's `drop_in_place::<(String, (String, ..))>` glue calls the
/// inner type's glue and nothing else.
pub(crate) fn in_place_shim(
    input: &Input<'_>,
    m: &mut Module,
    t: Ty,
    portion: hd_layout::shims::Portion,
    retain: bool,
) -> StageResult<Sym> {
    use hd_layout::shims::{Count, Shim, hooked, in_place};
    let kind = if retain { Shim::Retain } else { Shim::Release };
    let (count, shape, _) = (input.shim)(t, Shim::Release, portion, false)?;
    // ruled out: a shim states an in-place count only of a part whose
    // count is `Parts` or `Call` and that `in_place` holds of, for the
    // same kind and portion (`hd_layout::shims`, `IN_PLACE`); a cell
    // drop's release asks `Release`, which holds of more.
    if !in_place(input.pool, input.env, t, kind, portion)
        || !matches!(count, Count::Parts | Count::Call)
    {
        return Err(hd_base::NotImplemented::bug(
            hd_base::Stage::Emit,
            "an in-place count of a part with no in-place shim",
        ));
    }
    let hooked = !retain && hooked(input.pool, input.env, t, Shim::Release, portion);
    let key = m.shim_key(t, shape, kind, portion, false);
    Ok(Sym::Shim(key, retain, 1, hooked))
}

/// The most counted addresses of a struct or tuple whose counts runtime
/// glue states inline ([`ShimSyms::small`]), measured on the release
/// bench: past 5, no module changes.
pub const GLUE_ADDRESSES: usize = 5;

/// Whether a `t` value counts as at most [`GLUE_ADDRESSES`] addresses,
/// optionals' among them, with no hook and no switch: pushes each one's
/// count to `out`, its index `first` on. One question of each part's
/// count, each memoized; it stops past the bound.
fn addresses(
    input: &Input<'_>,
    t: Ty,
    portion: hd_layout::shims::Portion,
    first: u32,
    out: &mut Vec<Counted>,
) -> StageResult<bool> {
    use hd_layout::shims::{Count, Shim};
    let (pool, env) = (input.pool, input.env);
    let sum = crate::layout::variants(pool, env, t).is_some();
    match (input.shim)(t, Shim::Release, portion, false)?.0 {
        Count::None => return Ok(true),
        Count::Address { index, known } => {
            let index = first + index;
            out.push(if sum {
                Counted::Optional { index, known }
            } else {
                Counted::Address { index, known }
            });
            return Ok(out.len() <= GLUE_ADDRESSES);
        }
        Count::Parts | Count::Call if sum || crate::layout::holds_drop(pool, env, t) => {
            return Ok(false);
        }
        Count::Parts | Count::Call => {}
    }
    let s = crate::layout::strip_newtype(pool, env, t);
    let parts = match pool.get(s) {
        hd_types::TyData::Adt(AdtId::Product { .. }, _) => crate::layout::tuple_members(pool, s),
        _ => crate::layout::value_parts(pool, env, s),
    };
    let (_, at) = crate::layout::payload_mem(pool, env, &parts)?;
    for (k, &p) in parts.iter().enumerate() {
        let start = first + u32::try_from(at[k].first).unwrap_or(u32::MAX);
        if !addresses(input, p, portion, start, out)? {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Elem {
    /// Whether an element copied out of a shared buffer needs more than
    /// its bytes: counts.
    #[must_use]
    pub fn counts(&self) -> bool {
        self.counted.counts()
    }
}

/// A context entry's size: the key id, then its provider's data and
/// vtable, two address words.
#[must_use]
pub const fn ctx_entry(target: hd_base::WasmTarget) -> u32 {
    8 + 2 * target.ptr_bytes() as u32
}
/// The provider's data and vtable offsets from the address `LIST_ELEMS`
/// before the entry: past the key id.
pub const CTX_DATA: u64 = 24;
#[must_use]
pub const fn ctx_vtable(target: hd_base::WasmTarget) -> u64 {
    CTX_DATA + target.ptr_bytes() as u64
}

/// The address of the one static empty buffer, shared by every empty list
/// and map literal: its payload's 24 zero bytes are an empty list buffer
/// and an empty map table. Its count word is 0, a static object's: no
/// count changes it, and as no count is 1, a change always copies it
/// first. An empty list's value is this buffer itself.
pub fn empty_buffer(m: &mut Module) -> DataAddr {
    let bytes = [0u8; 32];
    let at = m.static_bytes(&bytes, 8) + HEADER;
    m.label_static(at, "empty-buffer");
    at
}

/// A thread's block (`std.rt.thread`, which writes the same offsets), in
/// address words of `w` bytes, the target's (`types.usize.targets`), as a
/// C struct of pointers is laid out under LLVM's `DataLayout`: the top and
/// the limit of its frame region, `run`'s closure object and `exit`'s, the
/// 32-bit state word, the work's closure object and a free word, the
/// 32-bit hand-off word, the collector's candidates, then, 16-aligned, the
/// work's value. On Wasm32 these are the offsets 0 to 48 of a 4-byte word.
pub(crate) struct ThreadBlock {
    pub run: u64,
    pub work: u64,
}

impl ThreadBlock {
    pub fn of(m: &Module) -> Self {
        let w = u64::from(m.ptr().bytes());
        ThreadBlock {
            run: 2 * w,
            work: 5 * w,
        }
    }
}

/// The host's provider of key `k` for an entry's root: its vtable, and
/// the adapter that wraps it, if any (`RootProvider`).
fn root_provider(input: &Input<'_>, m: &mut Module, k: Ty) -> StageResult<RootProvider> {
    let wrap = input.host_refs.iter().find(|(t, _)| *t == k).map(|r| r.1);
    let bridge = input.env.host_bridge(k);
    let wire = bridge.as_ref().map_or(k, |bridge| bridge.wire);
    // A step's row may name a key that a key of the entry's row
    // supplies through its supertraits, as the checker entails it.
    let supers = if m.step_keys.is_some() {
        let graph = hd_mono::dyn_graph::DynPaths::new(input.pool, input.env, input.collected, k);
        (graph.supers().into_iter())
            .map(|(sup, path)| (crate::emit::key_id(input, sup), path))
            .collect()
    } else {
        Vec::new()
    };
    Ok(RootProvider {
        key: crate::emit::key_id(input, k),
        supers,
        vtable: host_vtable(input, m, wire)?,
        wrap,
        owned: bridge.is_some() && wrap.is_some(),
    })
}

/// The most arms one dispatch function holds. A test program's
/// dispatchers ([`Helper::TestPoll`], [`Helper::TestInit`]) over more
/// split into a tree of functions of at most this many arms each, as
/// LLVM's switch lowering splits a large switch into a tree of tables: an
/// engine's optimizing compile of one function is superlinear in its
/// arms (V8's Turboshaft ran out of memory at 20,000 on Node 24, #2049).
/// A power of two, so a level's choice is a shift and the rest a mask.
pub const DISPATCH_ARMS: usize = 256;
const _: () = assert!(DISPATCH_ARMS.is_power_of_two() && DISPATCH_ARMS > 1);

/// Every requirement key a context of this program can hold, with its
/// trait's name in backquotes, by key id ([`Helper::StepForeign`]): the
/// keys of each instance's own row, and of each function or context type
/// its body holds, since a closure's code looks its row's keys up. A key
/// a context holds is one some code looks up, or one no step can use.
/// Cost: one pass over the instances' type columns, each distinct type
/// once, in a program that runs steps only.
fn program_keys(input: &Input<'_>) -> Vec<(i64, String)> {
    use hd_types::TyData;
    let (pool, env) = (input.pool, input.env);
    let table = &input.collected.table;
    let mut keys = std::collections::BTreeMap::new();
    let add = |k: Ty, keys: &mut std::collections::BTreeMap<i64, String>| {
        keys.entry(crate::emit::key_id(input, k))
            .or_insert_with(|| format!("`{}`", hd_mono::shown_type(pool, env, k)));
    };
    let mut seen = hd_base::HashSet::default();
    for &id in input.order {
        let i = id.idx();
        for k in env.row_keys(table.item[i], table.args[i]) {
            add(k, &mut keys);
        }
        let Some(b) = (input.body)(id) else {
            continue;
        };
        for &t in &b.ty {
            if !seen.insert(t) {
                continue;
            }
            let (TyData::Fn { row, .. } | TyData::Context(row)) =
                pool.get(crate::layout::strip_newtype(pool, env, pool.fn_view(t)))
            else {
                continue;
            };
            for k in pool.row_data(row).keys {
                if !matches!(pool.get(k), TyData::Canon(_)) {
                    add(k, &mut keys);
                }
            }
        }
    }
    keys.into_iter().collect()
}

/// The vtable of the host's provider of capability `key`, one slot per
/// method that keeps one (`hd_mono::Collected::slots`), in the trait's
/// method order: each a host call or a host leaf over the exchange
/// buffer's codecs (`boundary.rs`). A closed program keeps no slot for a
/// method that no reachable code calls; a REPL session's table, which
/// keeps every slot, gets a trap with no import for it.
fn host_vtable(input: &Input<'_>, m: &mut Module, key: Ty) -> StageResult<usize> {
    // ruled out: a requirement row lists traits (`req.row.syntax.signature`;
    // hd_resolve lowers each key with `Lower::trait_value`), an entry
    // point's row is closed, and a bridged key's wire trait
    // (`ProgramEnv::host_bridge`) is a trait value too.
    let (def, args) = input.pool.trait_value_parts(key);
    // ruled out: module.host.package.not-generic. The `@host` marker check
    // (hd_resolve lower/decorators.rs) and hd_check header::boundary, for
    // a runtime profile's host trait, reject a host trait with type
    // parameters, so a provider key names no instance.
    debug_assert!(
        args == TyList::EMPTY,
        "a generic host trait reached linking"
    );
    let p = (input.path)(def).replace('/', ".");
    let Some(host) = hd_host_abi::host_trait(&p) else {
        return profile_vtable(input, m, def, &p);
    };
    let mut slots = Vec::new();
    for method in input.collected.slots(input.env, def) {
        let mp = (input.path)(method);
        let name = mp.rsplit(['.', '/']).next().unwrap_or("");
        let hm = host.methods.iter().find(|x| x.name == name);
        // ruled out: hd_host_abi's table_mirrors_std_capability_traits test
        // checks that the ABI table has a row for each method a std host
        // trait declares.
        debug_assert!(hm.is_some(), "the std host method `{name}` has no ABI row");
        // A method no reachable code calls links no host method.
        let (true, Some(hm)) = (input.collected.calls_dyn(method), hm) else {
            slots.push(crate::boundary::uncalled_slot(input, method)?);
            continue;
        };
        let row = crate::boundary::Row::of(hm);
        slots.push(crate::boundary::host_slot(
            input, m, host.key, &row, method, false, None,
        )?);
    }
    crate::drive::vtable(input, m, def, slots, Vec::new())
}

/// The vtable of a host trait that a runtime profile declares itself
/// (`spec/conformance/README.md`, Runtime Profiles), which the ABI table
/// does not list: each method is imported from `hd:<Trait>` by its name
/// and waits when it suspends; every argument and result crosses in the
/// exchange buffer, so a result gets each check of its declared type
/// (`module.profile.host-result.*`), and a private-field type crosses as
/// its host codec's string (`module.boundary.serialize.exact`).
fn profile_vtable(
    input: &Input<'_>,
    m: &mut Module,
    def: hd_base::DefId,
    p: &str,
) -> StageResult<usize> {
    let package = (input.package_host)(def);
    let module = package
        .as_ref()
        .map(|identity| crate::boundary::package_module(identity, false));
    let key = module
        .as_deref()
        .and_then(|m| m.strip_prefix("hd:"))
        .unwrap_or_else(|| p.rsplit('.').next().unwrap_or(""));
    let at = crate::boundary::AtProfile {
        codecs: &input.collected.boundary,
        out: false,
        package: package.is_some(),
        arguments: None,
    };
    let mut methods = Vec::new();
    let c_table = package.as_ref().and_then(|_| (input.package_c)(def));
    let vtable = match &c_table {
        Some(table) => c_vtable(input, m, def, key, at, table, &mut methods)?,
        None => profile_tree(input, m, def, def, key, at, &mut methods)?,
    };
    if let Some(table) = c_table {
        m.edit(crate::module::Edit::CTable(table));
    }
    if let (Some(identity), Some(module)) = (package, module) {
        crate::boundary::record_package_interface(
            m,
            hd_host_abi::schema::Interface {
                identity,
                module,
                selectors: (input.package_selectors)(def),
                handle: false,
                methods,
            },
        );
    }
    Ok(vtable)
}

/// The vtable of a package host trait bound to a C provider: one slot per
/// method that keeps one, each a C call ([`crate::boundary::c_slot`]),
/// and its contract methods, the called ones in source order. Such a
/// trait has no supertrait (`hd_check::header::c_trait`), so it has no
/// parent vtable.
///
/// Cost: one pass over the trait's slots, with one table lookup each.
fn c_vtable(
    input: &Input<'_>,
    m: &mut Module,
    def: hd_base::DefId,
    key: &str,
    at: crate::boundary::AtProfile<'_>,
    table: &hd_host_abi::c::Table,
    methods: &mut Vec<hd_host_abi::schema::Method>,
) -> StageResult<usize> {
    let rows: hd_base::HashMap<&str, &hd_host_abi::c::Method> = table
        .methods
        .iter()
        .map(|cm| (cm.name.as_str(), cm))
        .collect();
    let mut slots = Vec::new();
    for method in input.collected.slots(input.env, def) {
        let mp = (input.path)(method);
        let member = mp.rsplit(['.', '/']).next().unwrap_or("");
        let row = rows.get(member).copied();
        // ruled out: the driver builds the table from every method of this
        // trait (`package_c_table`).
        debug_assert!(row.is_some(), "the C method `{member}` has no table row");
        let (true, Some(row)) = (input.collected.calls_dyn(method), row) else {
            slots.push(crate::boundary::uncalled_slot(input, method)?);
            continue;
        };
        let slot = crate::boundary::c_slot(input, m, key, row, method, at, false)?;
        slots.push(slot);
        crate::boundary::add_package_method(
            methods,
            crate::boundary::package_method(input, method, def, def, None)?,
        );
    }
    crate::drive::vtable(input, m, def, slots, Vec::new())
}

// ruled out: hd_resolve checks trait.super.acyclic before collection.
// Shared ancestors in a diamond need neither a cycle check nor a visited set.
fn profile_tree(
    input: &Input<'_>,
    m: &mut Module,
    def: hd_base::DefId,
    target: hd_base::DefId,
    key: &str,
    at: crate::boundary::AtProfile<'_>,
    methods: &mut Vec<hd_host_abi::schema::Method>,
) -> StageResult<usize> {
    use hd_host_abi::{Codec, Wait};
    let mut slots = Vec::new();
    for method in input.collected.slots(input.env, def) {
        if !input.collected.calls_dyn(method) {
            slots.push(crate::boundary::uncalled_slot_at(
                input,
                method,
                at.arguments,
            )?);
            continue;
        }
        let mp = (input.path)(method);
        let member = mp.rsplit(['.', '/']).next().unwrap_or("");
        let name = if at.package {
            crate::boundary::package_wire_name(input, target, def, member)
        } else {
            member.to_owned()
        };
        let (params, ret) = crate::boundary::signature(input.pool, input.env, method, at.arguments);
        let codecs = vec![Codec::Buffer(""); params.len()];
        let row = crate::boundary::Row {
            name: &name,
            params: &codecs,
            result: crate::boundary::result_codec(input, ret)?,
            wait: if input.env.suspends(method) {
                Wait::May
            } else {
                Wait::Never
            },
        };
        slots.push(crate::boundary::host_slot(
            input,
            m,
            key,
            &row,
            method,
            false,
            Some(at),
        )?);
    }
    if at.package {
        for method in input
            .env
            .trait_methods(def)
            .into_iter()
            .filter(|d| input.collected.calls_dyn(*d))
        {
            crate::boundary::add_package_method(
                methods,
                crate::boundary::package_method(input, method, target, def, at.arguments)?,
            );
        }
    }
    let mut parents = Vec::new();
    // Both package and embedding profiles retain their supertrait pointers.
    let supertraits = input.env.decls().supertraits(def);
    if !supertraits.is_empty() {
        for &sup in supertraits {
            let full = at
                .arguments
                .unwrap_or_else(|| input.pool.list(&[hd_mono::class_ref(input.pool)]));
            let sup = hd_mono::subst(input.pool, input.env, def, full, sup);
            // ruled out: hd_resolve's supertrait lowering (`Lower::supers`,
            // through `Lower::trait_value`) makes each supertrait a trait
            // value over `Self`, and `subst` keeps the constructor.
            let (parent, args) = input.pool.trait_value_parts(sup);
            let args = input.pool.list(
                &std::iter::once(hd_mono::class_ref(input.pool))
                    .chain(input.pool.list_items(args).iter().copied())
                    .collect::<Vec<_>>(),
            );
            parents.push(profile_tree(
                input,
                m,
                parent,
                target,
                key,
                crate::boundary::AtProfile {
                    arguments: Some(args),
                    ..at
                },
                methods,
            )?);
        }
    }
    crate::drive::vtable(input, m, def, slots, parents)
}

/// Dynamic slots preserve their owned-result ABI even when the concrete
/// function forwards a guaranteed argument. Take the count before ending
/// any argument or receiver owner.
pub(crate) fn retain_slot_result(f: &mut Func, m: &Module, results: &[Val], counted: &Counted) {
    if !counted.counts() {
        return;
    }
    let locals: Vec<_> = results.iter().map(|&v| f.local(v)).collect();
    for &local in locals.iter().rev() {
        f.set(local);
    }
    counted.emit(f, m, &|f, k| f.get(locals[k as usize]), true);
    for &local in &locals {
        f.get(local);
    }
}

/// What retains the address on the stack, given whether it is a known
/// payload start: std's `retain`, `retain_known` for a known start, or
/// using the required std runtime.
pub(crate) fn retain_call(m: &Module) -> impl Fn(&mut Func, Addr) {
    let retain = m.runtime.retain;
    move |f: &mut Func, addr: Addr| match addr {
        Addr::Known => f.helper(Helper::RetainKnown),
        Addr::Ref => f.retain(Sym::Inst(retain)),
    }
}

/// The release of one counted address on the stack, of leaf `addr`:
/// without finding its block when it is a known payload start.
pub(crate) fn release_call(f: &mut Func, addr: Addr) {
    f.helper(match addr {
        Addr::Ref => Helper::ReleaseRef,
        Addr::Known => Helper::ReleaseKnown,
    });
}

/// [`push_desc`], with a code-only marker for a release glue that can call
/// itself recursively even when the object is not cycle-capable.
pub(crate) fn push_desc_recursive(f: &mut Func, glue: Option<Sym>, cyclic: bool, recursive: bool) {
    match glue {
        Some(g) => {
            f.glue(g.clone());
            f.u32(if cyclic { CYCLIC + 1 } else { 1 });
            f.op(Instruction::I32Add);
            if cyclic || recursive {
                f.drain_glue(g);
            }
        }
        None => f.i32(0),
    }
}

/// Selects the candidate-slot allocation protocol from existing link facts.
pub(crate) fn new_helper(m: &Module, fixed: Option<u32>, cyclic: bool) -> Helper {
    // Wasm64 allocates every object through std's `alloc`: the inline
    // class path ([`alloc_class`]) reads std's class tables as 4-byte
    // address words, which are 8 bytes there (#3385).
    let fixed = fixed.filter(|_| m.target() == hd_base::WasmTarget::Wasm32);
    match (fixed, m.threads && cyclic) {
        (Some(size), true) => Helper::NewFixedCycle { size },
        (Some(size), false) => Helper::NewFixed { size },
        (None, true) => Helper::NewCycle,
        (None, false) => Helper::New,
    }
}

fn ref_count(f: &mut Func, m: &Module, ls: &[u32], value: &RefLayout, retain: bool) {
    value
        .counted
        .emit(f, m, &|f, k| f.get(ls[k as usize]), retain);
}

/// The value that the reference in local `at` names, in new locals with
/// counts of their own: the leaves at the address. Emitted inline, so a
/// value of any width stays in locals and never crosses a function's
/// parameters or results.
pub(crate) fn ref_load(f: &mut Func, m: &Module, at: u32, value: &RefLayout) -> Vec<u32> {
    let ls = ref_lend(f, at, &value.leaves);
    ref_count(f, m, &ls, value, true);
    ls
}

/// The leaves of the concrete value that the reference in local `at`
/// names, lent with no count of their own: the place's own. Never a copy,
/// so it reads a value that may not copy.
pub(crate) fn ref_lend(f: &mut Func, at: u32, leaves: &[Leaf]) -> Vec<u32> {
    f.load_locals(at, leaves)
}

/// Moves the value that the reference in local `at` names out of its
/// place into new locals, which take its counts, and leaves zeros there.
/// [`ref_store`] puts a value back, releasing the zeros.
pub(crate) fn ref_take(f: &mut Func, at: u32, value: &RefLayout) -> Vec<u32> {
    let ls: Vec<u32> = value.leaves.iter().map(|l| f.local(l.val)).collect();
    for (leaf, l) in value.leaves.iter().zip(&ls) {
        f.get(at);
        f.op(leaf.load(0));
        f.set(*l);
        f.get(at);
        f.op(Instruction::zero(leaf.val));
        f.op(leaf.store(0));
    }
    ls
}

/// Stores the value in locals `ls` through the reference in local `at`,
/// releasing the value it held. An `owned` value's counts move into the
/// place, so its locals keep none; any other keeps its own, and the place
/// takes a count of its own. Emitted inline, as [`ref_load`] is.
pub(crate) fn ref_store(
    f: &mut Func,
    m: &Module,
    at: u32,
    ls: &[u32],
    value: &RefLayout,
    owned: bool,
    release: bool,
) {
    if ls.is_empty() {
        return;
    }
    if !owned {
        ref_count(f, m, ls, value, true);
    }
    let old = f.load_locals(at, &value.leaves);
    f.store_locals(at, &value.leaves, ls.iter().copied());
    if release {
        let was = f.reason.replace(hd_tir::own::Reason::Overwritten);
        ref_count(f, m, &old, value, false);
        f.reason = was;
    }
}

/// Gives this allocation its checked descriptor kind. No instruction is
/// added in unchecked builds; the linker aliases the same release glue.
#[cfg(feature = "checked-report")]
pub fn checked_kind(f: &mut Func, m: &Module, kind: u8) {
    if m.runtime.report().is_none() || !m.allocation_kind_reporting {
        return;
    }
    // cost: one reverse scan, constant work per three-instruction window;
    // carry the classified descriptor so its consumer needs no recheck.
    let descriptor = f.body.windows(3).enumerate().rev().find_map(|(i, window)| {
        if !matches!(window, [_, Ins::Op(Instruction::I32Const(c)), Ins::Op(Instruction::I32Add)] if c.cast_unsigned() == 1 || c.cast_unsigned() == CYCLIC + 1) {
            return None;
        }
        let (symbol, key) = match window[0] {
            Ins::Glue(symbol) => (symbol, DescriptorKey::checked(kind)),
            Ins::Descriptor(symbol, mut key) => {
                key.kind = kind;
                (symbol, key)
            }
            _ => return None,
        };
        Some((i, symbol, key))
    });
    if let Some((i, symbol, key)) = descriptor {
        f.body[i] = Ins::Descriptor(symbol, key);
    }
}
