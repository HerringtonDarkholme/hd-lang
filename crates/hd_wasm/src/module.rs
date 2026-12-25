//! The module under construction: functions with symbolic call targets,
//! the imports they name, globals, the function table, static vtables
//! and static data (`crates/hd_wasm/DESIGN.md` §23.2, §23.8, §23.9).
//! [`Module::finish`] builds every helper a body names, numbers imports
//! first, then instances in content order, then helpers in their order,
//! and encodes the module.

// Keep Facts' instance index private while its child audits every field.
#[path = "units.rs"]
pub(super) mod units;

use crate::op::{LabelListId, Op as Instruction};
use hd_base::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

use crate::Reads as _;
use hd_base::{Hash128, NotImplemented, Stage, StageResult, WasmTarget};
use hd_opt::steps::Gates;
use hd_types::Ty;
use wasm_encoder::ValType;

use crate::rt::Helper;

pub(crate) mod wire;

pub(crate) mod request;

/// The heap memory (`crates/hd_wasm/DESIGN.md` §23.2).
pub const HEAP: u32 = 0;

/// The first address of static data: addresses below it are never used,
/// so 0 stays null.
pub const STATIC_BASE: u32 = 16;

/// The address of the one empty string (§23.7): every string of no bytes
/// is this view, whose bytes are never read.
pub const EMPTY: u32 = STATIC_BASE;

/// The most pages a shared heap declares ([`shared_heap`]). The owner table
/// of std's allocator has an entry for each (`shared_pages` in
/// `std.rt.alloc`); a test in `hd_driver` compares the two.
#[must_use]
pub const fn shared_heap_pages(target: WasmTarget) -> u64 {
    match target {
        WasmTarget::Wasm32 => 1 << 16,
        WasmTarget::Wasm64 => 1 << 18,
    }
}

/// The size of a counted object's header, before its payload (§23.4).
pub const HEADER: u32 = 8;
/// The descriptor word's bit that marks an object of a cycle-capable type,
/// set at its allocation: only such objects take part in cycle collection
/// (§23.28).
pub const CYCLIC: u32 = 1 << 31;
/// The descriptor word's bit that marks an object in the collector's
/// candidate buffer, which `std.rt.cycle` sets and clears.
pub const BUFFERED: u32 = 1 << 30;
/// First bit of the constant allocator class in the descriptor word.
pub const CLASS_SHIFT: u32 = 25;
/// Five descriptor bits carry a constant allocator class (zero is unknown).
pub const CLASS_MASK: u32 = 31 << CLASS_SHIFT;
/// First of the three descriptor bits that `std.rt.cycle` owns: an
/// object's color (two bits) and its frame mark (§23.28). The backend
/// writes them 0, black and no frame, with the rest of the word.
pub const COLLECTOR_SHIFT: u32 = 22;
/// First of the six descriptor bits that hold an object's borrow state
/// (`docs/compiler/ownership.md#pointer-loans-model-a`, model A): bits 16 to 20 count its
/// shared loans and bit 21 marks an exclusive one. Every object starts
/// with no loan, a state of 0.
pub const LOAN_SHIFT: u32 = 16;
/// One shared loan, the unit of the shared count.
pub const LOAN_SHARED: u32 = 1 << LOAN_SHIFT;
/// The descriptor bit of an exclusive loan.
pub const LOAN_EXCL: u32 = 1 << 21;
/// The whole borrow state: the shared count and the exclusive bit. A write
/// through a `*T` needs all of it clear; a read only [`LOAN_EXCL`].
pub const LOAN_STATE: u32 = (1 << COLLECTOR_SHIFT) - LOAN_SHARED;
/// The descriptor's release glue: its table slot plus one, zero for none,
/// below the borrow state.
pub const GLUE: u32 = LOAN_SHARED - 1;

// The descriptor word's fields (§23.4) are disjoint and fill it: the glue
// slot, the borrow state, the collector's three bits, the class and the
// two collector flags.
const _: () = assert!(
    GLUE & LOAN_STATE == 0
        && LOAN_STATE & (7 << COLLECTOR_SHIFT) == 0
        && (7 << COLLECTOR_SHIFT) & CLASS_MASK == 0
        && CLASS_MASK & (BUFFERED | CYCLIC) == 0
        && GLUE | LOAN_STATE | (7 << COLLECTOR_SHIFT) | CLASS_MASK | BUFFERED | CYCLIC == u32::MAX
        && LOAN_STATE == LOAN_EXCL | (31 * LOAN_SHARED)
);

/// A duplicate function-table slot used as an object descriptor:
/// checked-report's allocation kind gives one release glue a slot per kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DescriptorKey {
    pub kind: u8,
}
impl DescriptorKey {
    #[cfg(feature = "checked-report")]
    #[must_use]
    pub fn checked(kind: u8) -> Self {
        Self { kind }
    }
}

/// A function: an instance by key, a runtime helper, or a host import.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sym {
    Inst(Hash128),
    /// A type's count shim (`hd_layout::shims`, [`Module::shim_key`]): a
    /// retain when `true`, else a release, of a value of `width` values;
    /// last, whether it runs a `Drop` hook, so that releasing nothing
    /// counted is not doing nothing.
    Shim(Hash128, bool, u32, bool),
    /// The release glue of a heap cell whose type holds a `Drop` hook:
    /// the open drop over the cell's drop slots, made by the emitter once
    /// per key (`Em::cell_glue`).
    CellDrop(Hash128),
    /// A part of a suspending instance, beside its cold constructor.
    Part(Hash128, Part),
    Helper(Helper),
    Import(Import),
}

/// A function's dense index in its module's symbol table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymId(pub u32);
impl SymId {
    #[must_use]
    pub const fn idx(self) -> usize {
        self.0 as usize
    }
}

/// An indirect call's signature, interned independently of Wasm numbering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SigId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalId(pub u32);

/// One shared name/signature arena for a module or a unit, and its function
/// builders. Interning takes its lock, and so does a read.
#[derive(Clone, Debug, Default)]
pub struct Symbols(Arc<Shared>);
#[derive(Debug, Default)]
struct Shared {
    live: RwLock<SymbolData>,
    /// A unit's own tables ([`Symbols::unit`]): every entry its emission
    /// names, with [`LOCAL`] set.
    unit: bool,
}

/// The bit of a unit's own ids ([`Symbols::unit`]): one instance's emission
/// numbers what it adds apart from the module, and the link renumbers it.
const LOCAL: u32 = 1 << 31;

/// The bit of a top-level binding literal's address until the link places
/// it ([`Module::binding_literal`]): the bits below number it. Static data
/// stays below this bit, as [`Module::static_end`] checks.
pub(crate) const PENDING: u32 = 1 << 30;

/// A static data symbol: one allocation of static data
/// ([`Module::static_bytes`], [`Module::static_record`],
/// [`Module::static_slot`]), numbered in the order the module made it.
/// Code names an address in it as the symbol and an offset ([`DataAddr`]),
/// which only the data's layout at encoding fixes
/// (`selfhost/src/link/data.hd`), as an object file's data symbol
/// stays one until wasm-ld resolves its `R_WASM_MEMORY_ADDR_*`
/// relocations. A unit's own symbols have [`LOCAL`] set until its merge;
/// a binding literal's has [`PENDING`] set and numbers the literal until
/// the link places it ([`Module::binding_literal`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DataId(pub u32);

impl DataId {
    /// The symbol of absolute addresses, at address 0, which no layout
    /// moves, as ELF's `SHN_ABS`: [`EMPTY`], whose bytes are never read.
    pub const ABS: Self = Self(PENDING - 1);
}

/// A static address: data symbol `data` plus `offset` bytes, which wraps
/// as an `i32` does: LLVM's `GlobalValue` plus an offset, a relocation and
/// its addend. Address arithmetic folds the offset and keeps the symbol
/// (`crate::opt::constant::evaluate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DataAddr {
    pub data: DataId,
    pub offset: u32,
}

impl DataAddr {
    /// The address at the start of `data`.
    #[must_use]
    pub const fn of(data: DataId) -> Self {
        Self { data, offset: 0 }
    }
    /// Absolute address `at` ([`DataId::ABS`]).
    #[must_use]
    pub const fn absolute(at: u32) -> Self {
        Self {
            data: DataId::ABS,
            offset: at,
        }
    }
    /// Whether the address is not 0 wherever the layout puts its symbol:
    /// static data starts at [`STATIC_BASE`] and stays below [`PENDING`],
    /// so an offset below [`PENDING`] into it cannot wrap to 0.
    #[must_use]
    pub const fn nonzero(self) -> bool {
        if self.data.0 == DataId::ABS.0 {
            self.offset != 0
        } else {
            self.offset < PENDING
        }
    }
}

/// An `i32` word of a constant: a number, or a static address that the
/// link fixes. Stored, a number is the absolute address it equals
/// ([`DataId::ABS`]), so an `i64` of two words ([`Ins::Static64`]) keeps
/// [`Ins`] as small as before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Word {
    Number(i32),
    Static(DataAddr),
}

impl From<DataAddr> for Word {
    fn from(at: DataAddr) -> Self {
        if at.data == DataId::ABS {
            Self::Number(at.offset.cast_signed())
        } else {
            Self::Static(at)
        }
    }
}

impl From<Word> for DataAddr {
    fn from(w: Word) -> Self {
        match w {
            Word::Number(n) => Self::absolute(n.cast_unsigned()),
            Word::Static(at) => at,
        }
    }
}

impl std::ops::Add<u32> for DataAddr {
    type Output = Self;
    fn add(self, by: u32) -> Self {
        Self {
            offset: self.offset.wrapping_add(by),
            ..self
        }
    }
}

/// Entry `len` of a table: its id bits, `LOCAL` added in a local view.
fn next_index(len: usize, local: u32) -> u32 {
    let index = u32::try_from(len)
        .ok()
        .filter(|&i| i < LOCAL)
        .expect("ruled out: a table holds under 2^31 entries, as Wasm index spaces do");
    index | local
}

#[derive(Clone, Debug, Default)]
struct SymbolData {
    globals: Vec<Global>,
    global_ids: hd_base::HashMap<Global, GlobalId>,
    names: Vec<Sym>,
    ids: hd_base::HashMap<Sym, SymId>,
    signatures: Vec<(Vec<Val>, Vec<Val>)>,
    signature_ids: hd_base::HashMap<(Vec<Val>, Vec<Val>), SigId>,
}

/// An entry of [`Symbols`], read under the lock.
pub struct Entry<'a, T> {
    data: std::sync::RwLockReadGuard<'a, SymbolData>,
    of: for<'d> fn(&'d SymbolData) -> &'d [T],
    at: usize,
}
impl<T> std::ops::Deref for Entry<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &(self.of)(&self.data)[self.at]
    }
}

impl Symbols {
    /// The live tables to read: reads nest, as a lookup inside another's
    /// match does.
    fn live(&self) -> std::sync::RwLockReadGuard<'_, SymbolData> {
        self.0
            .live
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn live_mut(&self) -> std::sync::RwLockWriteGuard<'_, SymbolData> {
        self.0
            .live
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    /// Entry `id` of the table `of` picks.
    fn entry<T>(&self, id: u32, of: for<'d> fn(&'d SymbolData) -> &'d [T]) -> Entry<'_, T> {
        // ruled out: a unit's tables number every id its emission names, so
        // each has LOCAL set, and a module's none.
        debug_assert!(id & LOCAL == self.local_bit(), "an id of other tables");
        Entry {
            data: self.live(),
            of,
            at: (id & !LOCAL) as usize,
        }
    }
    /// [`LOCAL`] in a unit's tables, else nothing.
    fn local_bit(&self) -> u32 {
        if self.is_local() { LOCAL } else { 0 }
    }
    /// A unit's own tables, apart from any module, as wasm-ld's object
    /// file has its own symbol table: every symbol, global and signature
    /// its emission names, with [`LOCAL`] set, in first-use order. Nothing
    /// in them depends on the module or the run, so the unit can be stored
    /// and merged into a later link. Cost: one empty table.
    #[must_use]
    pub(crate) fn unit() -> Self {
        Self(Arc::new(Shared {
            unit: true,
            ..Shared::default()
        }))
    }
    #[must_use]
    pub(crate) fn is_local(&self) -> bool {
        self.0.unit
    }
    #[must_use]
    pub fn intern_global(&self, global: Global) -> GlobalId {
        let mut data = self.live_mut();
        if let Some(&id) = data.global_ids.get(&global) {
            return id;
        }
        let id = GlobalId(next_index(data.globals.len(), self.local_bit()));
        data.globals.push(global);
        data.global_ids.insert(global, id);
        id
    }
    #[must_use]
    pub fn intern(&self, symbol: Sym) -> SymId {
        let mut data = self.live_mut();
        if let Some(&id) = data.ids.get(&symbol) {
            return id;
        }
        let id = SymId(next_index(data.names.len(), self.local_bit()));
        data.names.push(symbol.clone());
        data.ids.insert(symbol, id);
        id
    }
    #[must_use]
    pub fn get(&self, id: SymId) -> Entry<'_, Sym> {
        self.entry(id.0, |d| &d.names)
    }
    #[must_use]
    pub fn intern_signature(&self, params: Vec<Val>, results: Vec<Val>) -> SigId {
        let signature = (params, results);
        let mut data = self.live_mut();
        if let Some(&id) = data.signature_ids.get(&signature) {
            return id;
        }
        let id = SigId(next_index(data.signatures.len(), self.local_bit()));
        data.signatures.push(signature.clone());
        data.signature_ids.insert(signature, id);
        id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Function(SymId),
    VTable(usize),
}

/// A suspending instance's part (`crates/hd_wasm/DESIGN.md` §23.21),
/// defined beside its cold constructor, the instance's own function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    /// `(frame, arguments, providers) -> (results, frame)`: the body. A
    /// frame of 0 starts it fresh; any other resumes it. A result frame of
    /// 0 is Ready, any other Pending.
    Body,
    /// `(frame) -> (ready, results)`: the poll.
    Poll,
    /// `(frame)`: the cancel.
    Cancel,
    /// `(payload)`: the frame's release glue.
    Drop,
    /// `(arguments, providers) -> frame`: the cold constructor without the
    /// frame's counts of its reference parameters' objects (#1355), for a
    /// caller whose frame value only awaits in its body, so its locals
    /// outlive the frame (`ref_word::LENT`). Defined only for an instance
    /// whose frame counts such objects.
    Lent,
    /// `(arguments, providers) -> results` with each parameter of
    /// `crate::emit::indirect::params` as its address, and, for a result
    /// passed by address, `(arguments, providers, block) -> ()`: the
    /// worker that direct calls make (#2031). The instance's own symbol is
    /// then its leaf-ABI wrapper.
    Indirect,
}

/// A host import (`crates/hd_run_wasmtime/DESIGN.md` §17.2): its module,
/// name and signature.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Import {
    pub module: String,
    pub name: String,
    pub params: Vec<Val>,
    pub results: Vec<Val>,
}

impl Import {
    #[must_use]
    pub fn new(module: &str, name: &str, params: &[Val], results: &[Val]) -> Self {
        Import {
            module: module.to_owned(),
            name: name.to_owned(),
            params: params.to_vec(),
            results: results.to_vec(),
        }
    }
}

pub use hd_layout::Val;

/// A scalar class's Wasm value type.
pub trait WasmVal {
    fn wasm(self) -> ValType;
}

impl WasmVal for Val {
    fn wasm(self) -> ValType {
        match self {
            Val::I32 => ValType::I32,
            Val::I64 => ValType::I64,
            Val::F32 => ValType::F32,
            Val::F64 => ValType::F64,
            Val::V128 => ValType::V128,
        }
    }
}

/// A runtime global (`crates/hd_wasm/DESIGN.md` §23.9), or one Wasm
/// value of a module storage binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Global {
    /// The forbidden-context counter (`req.drive.block-on.forbidden-contexts.v2`).
    Forbid,
    /// The first free heap address of the bump allocation that serves
    /// until the std allocator (job 5) takes over.
    HeapTop,
    /// The end of the pages that bump allocation owns: at first the heap's
    /// initial size, then the end of the pages it last grew.
    HeapEnd,
    /// The host-provided run seed, initialized once even when it is zero.
    HashSeed,
    HashSeedReady,
    /// The next per-map seed's counter; shared by both map implementations.
    MapSeedCounter,
    /// The `abandon()` depth: cancels under it abandon (§23.21).
    Aband,
    /// The `ABANDONED` bits that a frame's cancels saw.
    AbSeen,
    /// Set when an abandon, an aborted host call, or a `block_on` that took
    /// host completions leaves a party that no wake will reach: the driver
    /// polls its root again.
    Rewake,
    /// std's idle hook (`task_idle_hook`): its closure object, 0 until it
    /// is installed. A driver about to wait for the host runs it first
    /// (§14.4, "Idle hook").
    IdleHook,
    /// The entry's pending root frame, 0 for none.
    Root,
    /// The `hd.poll` context that owns the root, plus one.
    Owner,
    /// The wake table: its address and its capacity in handles.
    WakeTab,
    WakeCap,
    /// Live caller-local host leaves owned by synchronous drives, innermost first.
    BlockingWakes,
    /// Weak waker registry: raw table, capacity, used slots, free head.
    NodeTab,
    NodeCap,
    NodeLen,
    NodeFree,
    /// The enclosing join! node and child bit while a child is polled.
    Waker,
    WakeBit,
    /// Child polls executed by join!, in dev builds only.
    AllPolls,
    /// Dead blocks awaiting their payload release, linked through their
    /// no-longer-counted header word (#625).
    ReleaseHead,
    /// Chain of guards passed from callee to caller.
    LoanResult,
    /// One outer release drains `ReleaseHead`; nested releases only enqueue.
    Releasing,
    /// Set while the cycle collector traces an object, so that a release
    /// goes to the collector's `visit` instead of counting (§23.28).
    Tracing,
    /// The shadow stack pointer: the lowest address of the newest frame
    /// (§23.29).
    Stack,
    /// Lower boundary of the shared frame region in heap memory.
    StackLimit,
    /// This extension's allocated static segment (an immutable host import).
    SessionData,
    /// Stable storage address for a REPL top-level binding.
    Binding(Hash128),
    /// One value of a top-level binding: its item's path hash and the
    /// value's index in its layout.
    Storage(Hash128, u32, Val),
    /// The immutable path dialect: 0 unread, 1 POSIX, 2 Windows.
    PathDialect,
    /// How many locks this instance holds (`module.rt.thread.held`),
    /// exported as `hd.held_locks` for the host to read at a stop.
    HeldLocks,
    /// The running root's table of its own providers (`rt::Roots`), 0
    /// before a root runs: only a program that runs steps writes it.
    StepRoots,
    /// Immutable lower bound of allocations, shared by all instances.
    HeapFloor,
}

/// An explicit storage address. A binding keeps its original cell when a
/// later input first takes a reference to it.
#[derive(Clone, Copy, Debug)]
pub enum Address {
    Static(DataAddr),
    Binding(Hash128),
}

/// One instruction of a body: a plain one, or one whose immediate
/// [`Module::finish`] resolves.
#[derive(Clone, Copy, Debug)]
pub enum Ins {
    Op(Instruction),
    /// `i32.const` of a static address, which stays a data symbol and
    /// an offset until encoding ([`DataAddr`]). Session linking relocates
    /// this operand without interpreting unrelated integer constants.
    Static(DataAddr),
    /// `i64.const` of two words, low then high, either a static address:
    /// a copy of static data that holds one (`bulk::lower`), or a value
    /// packed from one (`crate::opt::constant::evaluate_static`).
    Static64([DataAddr; 2]),
    /// Target and site; optimization ignores the site.
    Call(SymId, Site),
    /// A reference count on the one operand, a call of its runtime
    /// function until one late step lowers it (#3301, [`Count`]).
    Count(Count, Site),
    GlobalGet(GlobalId),
    GlobalSet(GlobalId),
    /// `i32.const` of the function's slot in the function table.
    TableSlot(SymId),
    /// `i32.const` of a release glue's slot, a new object's descriptor
    /// word's glue field minus one. Glues take the table's first slots, so
    /// only their count bounds the field ([`Module::finish`]).
    Glue(SymId),
    /// A descriptor's release glue can recursively reach itself. This is a
    /// code-only marker: [`Module::finish`] emits no Wasm instruction for it.
    DrainGlue(SymId),
    /// A descriptor alias: a distinct slot with the same release glue, keyed
    /// by checked-report allocation kind.
    Descriptor(SymId, DescriptorKey),
    /// `call_indirect` through the function table, with its site.
    CallIndirect(SigId, Site),
    /// `i32.const` of a static vtable's address ([`Module::vtable`]).
    VTable(usize),
    /// The frame loads for the current suspension state (or initial
    /// constructor slots at state zero), expanded once locals are known.
    /// Emission expands it before [`Module::define`], which a verifying
    /// build checks (`crate::verify`): no defined body holds one.
    LoadAll,
    /// Add the final scalar spill-region offset to a frame address; a
    /// marker emission expands before [`Module::define`], as `LoadAll`.
    SpillBase,
}

impl Ins {
    /// Panic-frame source metadata travels with its call, like LLVM `DebugLoc`.
    /// No marker separates adjacent executable instructions during optimization.
    #[must_use]
    pub fn call_anchor(self) -> Option<u32> {
        match self {
            Self::Call(_, site) | Self::Count(_, site) | Self::CallIndirect(_, site) => site.at,
            _ => None,
        }
    }

    /// The function a direct call or a count calls.
    #[must_use]
    pub fn callee(self) -> Option<SymId> {
        match self {
            Self::Call(id, _) | Self::Count(Count { to: id, .. }, _) => Some(id),
            _ => None,
        }
    }

    /// The call of its runtime function a count makes; any other
    /// instruction, itself.
    #[must_use]
    pub const fn lowered(self) -> Self {
        match self {
            Self::Count(c, site) => Self::Call(c.to, site),
            ins => ins,
        }
    }

    /// Whether this calls a function, directly, as a count or through
    /// the table.
    #[must_use]
    pub const fn is_call(self) -> bool {
        matches!(
            self,
            Self::Call(..) | Self::Count(..) | Self::CallIndirect(..)
        )
    }
}

/// Where a call stands: its panic-frame source location, and whether the
/// IR marked it a tail call (`hd_tir::ir::Body::tail_calls`). Every pass
/// before the link's last step treats a marked call as any other; that
/// step makes one a `return_call` where nothing follows it and clears
/// every other mark ([`crate::tail`]), as LLVM's instruction selection
/// does with a `tail` call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Site {
    pub at: Option<u32>,
    pub tail: bool,
}

/// A retain or a release (#3301), of what [`Of`] says its operands are,
/// by its runtime function or count shim `to`, which the body's edges
/// list. It stays one instruction through the count passes, as Swift SIL
/// keeps `strong_retain` and `strong_release` through its ARC optimizer,
/// until a late step makes it a call ([`Func::lower_counts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Count {
    pub to: SymId,
    /// Its operands: 1 but for a shim's value.
    pub width: u16,
    pub retain: bool,
    pub of: Of,
}

/// What a count's operands are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Of {
    /// Any address, which std's `retain` and [`Helper::ReleaseRef`] look
    /// up in the page table.
    Address,
    /// A payload start ([`Helper::RetainKnown`], [`Helper::ReleaseKnown`]).
    Known,
    /// A payload start of an object this body made, whose last count the
    /// release usually takes ([`Helper::ReleaseKnown`]).
    Fresh,
    /// A value, or the address it lies at, by a count shim that runs no
    /// `Drop` hook; as many operands as the shim has parameters.
    Value,
}

impl Site {
    /// An unmarked call at `at`.
    #[must_use]
    pub const fn at(at: Option<u32>) -> Self {
        Self { at, tail: false }
    }
}

// The instruction vector is copied by the local passes; names and variable
// length operands must stay in their arenas instead of growing each element.
// An `Ins` is an `Op`'s 24 bytes: a 32-byte one made a release link's
// optimizer 9% slower (#2826).
const _: () = assert!(std::mem::size_of::<Ins>() <= 24);

/// One function body before numbering.
#[derive(Clone, Debug, Default)]
pub struct Func {
    pub symbols: Symbols,
    /// The module's Wasm target, which [`Func::ptr`] and the address
    /// instructions ([`Func::addr`]) read.
    pub target: hd_base::WasmTarget,
    pub labels: Vec<Vec<u32>>,
    callees: Vec<Edge>,
    pub name: String,
    pub params: Vec<Val>,
    pub results: Vec<Val>,
    /// The locals after the parameters.
    pub locals: Vec<Val>,
    pub body: Vec<Ins>,
    /// Parallel to `body`, enabled only for development source mapping.
    pub origins: Option<Vec<Option<u32>>>,
    pub origin_at: Option<u32>,
    pub origin_item: Option<String>,
    pub origin_root: Option<u32>,
    pub origins_before_opt: Vec<Option<u32>>,
    /// With origins: each local's development name, by index, as
    /// [`crate::FunctionOrigins::locals`] reports it.
    pub local_names: Option<BTreeMap<u32, String>>,
    /// With origins: an instance's type arguments, as
    /// [`crate::FunctionOrigins::type_args`] reports them.
    pub origin_args: Vec<String>,
    /// With origins: the static data addresses the body pushes.
    pub statics: Option<BTreeSet<DataAddr>>,
    /// Static allocation dependencies survive local folding. Only functions
    /// still reached at final link keep them; init constants are roots too.
    pub data_refs: Vec<DataAddr>,
    count_origin_base: Option<u32>,
    count_origins: Vec<crate::views::CountOrigin>,
    count_sites: u32,
    /// With [`Self::names_counts`]: why the count code written now stands
    /// ([`hd_tir::own::Reason`]).
    pub reason: Option<hd_tir::own::Reason>,
    /// A checked or tracked build of a compiled body: each count op here has
    /// a reason, a TIR statement's or a named site's.
    pub names_counts: bool,
    /// A complete relocation-free body, including locals and the final end.
    pub raw: Option<Vec<u8>>,
    /// The TIR instruction whose code is being written, when it has a
    /// source position: it anchors the calls written now.
    pub at: Option<u32>,
    /// The inlined frames an anchor `INLINED | k` names: entry `k` is the
    /// callee's stable path, its instruction and the call's anchor
    /// (`hd_tir::ir::Body::inlined`).
    pub inlined: Vec<(String, u32, u32)>,
    /// Its locals are shared already ([`crate::opt::coalesce`]): a dev
    /// unit shares its functions' locals as it emits them, so a stored
    /// unit brings them shared and the link does not share them again.
    pub coalesced: bool,
}

/// `Func` methods that apply an `i32` binary operator to the stack's top
/// and a constant.
macro_rules! const_operand {
    ($($name:ident => $op:ident),* $(,)?) => {
        $(
            #[doc = concat!("`", stringify!($op), "` of the stack's top and `k`.")]
            pub fn $name(&mut self, k: i32) {
                self.i32(k);
                self.op(Instruction::$op);
            }
        )*
    };
}

/// Looks up an opaque count token without borrowing the rest of a function.
/// cost: O(1), indexing the existing note table by token offset.
fn count_origin_in(
    notes: &[crate::views::CountOrigin],
    base: Option<u32>,
    origin: u32,
) -> Option<&crate::views::CountOrigin> {
    notes.get(origin.checked_sub(base?)? as usize)
}

/// Resolves a count token, or preserves an ordinary source instruction.
fn source_origin_in(
    notes: &[crate::views::CountOrigin],
    base: Option<u32>,
    origin: Option<u32>,
) -> Option<u32> {
    origin.and_then(|o| count_origin_in(notes, base, o).map_or(Some(o), |n| n.origin))
}

impl Func {
    #[must_use]
    fn new(symbols: Symbols, name: impl Into<String>, params: Vec<Val>, results: Vec<Val>) -> Self {
        Func {
            symbols,
            name: name.into(),
            params,
            results,
            ..Func::default()
        }
    }

    #[must_use]
    pub fn intern(&self, s: Sym) -> SymId {
        self.symbols.intern(s)
    }
    #[must_use]
    pub fn intern_global(&self, global: Global) -> GlobalId {
        self.symbols.intern_global(global)
    }
    #[must_use]
    pub fn symbol(&self, id: SymId) -> Entry<'_, Sym> {
        self.symbols.get(id)
    }
    pub fn table_slot(&mut self, s: Sym) {
        let id = self.intern(s);
        self.push(Ins::TableSlot(id));
    }
    pub fn glue(&mut self, s: Sym) {
        let id = self.intern(s);
        self.push(Ins::Glue(id));
    }
    pub fn drain_glue(&mut self, s: Sym) {
        let id = self.intern(s);
        self.push(Ins::DrainGlue(id));
    }
    pub fn intern_labels(&mut self, labels: Vec<u32>) -> LabelListId {
        let id = LabelListId(u32::try_from(self.labels.len()).expect("branch tables"));
        self.labels.push(labels);
        id
    }
    #[must_use]
    pub fn label_list(&self, id: LabelListId) -> &[u32] {
        &self.labels[id.0 as usize]
    }
    pub fn br_table(&mut self, labels: Vec<u32>, default: u32) {
        let id = self.intern_labels(labels);
        self.op(Instruction::BrTable(id, default));
    }
    fn edge(ins: Ins) -> Option<Edge> {
        match ins {
            Ins::Call(s, _) | Ins::TableSlot(s) | Ins::Glue(s) | Ins::DrainGlue(s) => {
                Some(Edge::Function(s))
            }
            Ins::Count(c, _) => Some(Edge::Function(c.to)),
            Ins::Descriptor(s, _) => Some(Edge::Function(s)),
            Ins::VTable(k) => Some(Edge::VTable(k)),
            _ => None,
        }
    }
    pub fn rebuild_callees(&mut self) {
        self.callees.clear();
        self.callees
            .extend(self.body.iter().copied().filter_map(Self::edge));
    }

    /// Rebuilds the body as `head`, which takes the root origin, then what
    /// `each` writes to `out` for each instruction `at`, which takes `at`'s.
    pub(crate) fn rewrite(
        &mut self,
        head: Vec<Ins>,
        mut each: impl FnMut(&mut Self, usize, Ins, &mut Vec<Ins>),
    ) {
        let mut origins = crate::origins::Remap::new(self.origins.as_deref());
        origins.repeat(self.origin_root, head.len());
        let body = std::mem::take(&mut self.body);
        let mut out = head;
        out.reserve(body.len());
        for (at, ins) in body.into_iter().enumerate() {
            let before = out.len();
            each(self, at, ins, &mut out);
            origins.merged(at..at + 1, out.len() - before);
        }
        self.body = out;
        origins.finish(self);
    }

    /// Appends `tail` with the root origin.
    pub(crate) fn append_root(&mut self, tail: Vec<Ins>) {
        if let Some(origins) = &mut self.origins {
            origins.resize(self.body.len() + tail.len(), self.origin_root);
        }
        self.body.extend(tail);
    }

    /// Emits the body again through `each`, which pushes what instruction
    /// `at` becomes under `at`'s origin; `origin_at` is restored after.
    pub(crate) fn replay(&mut self, mut each: impl FnMut(&mut Self, usize, Ins)) {
        let body = std::mem::take(&mut self.body);
        let origins = self.origins.as_mut().map(std::mem::take);
        let outer = self.origin_at;
        for (at, ins) in body.into_iter().enumerate() {
            self.origin_at = origins.as_ref().and_then(|o| o[at]);
            each(self, at, ins);
        }
        self.origin_at = outer;
    }

    pub fn set_origin_source_len(&mut self, len: usize) {
        self.count_origin_base = Some(u32::try_from(len).expect("TIR instructions"));
    }

    #[must_use]
    pub fn count_origin(&self, origin: u32) -> Option<&crate::views::CountOrigin> {
        count_origin_in(&self.count_origins, self.count_origin_base, origin)
    }

    /// Annotates just emitted count code using opaque source-map tokens. A
    /// merged/expanded instruction keeps its label through the origin remapper.
    pub fn note_count(
        &mut self,
        start: usize,
        source_len: u32,
        action: crate::views::CountAction,
        subject: &str,
        reason: Option<hd_tir::own::Reason>,
    ) {
        self.note_count_site(start, Some(source_len), action, subject, reason);
    }

    fn note_count_site(
        &mut self,
        start: usize,
        source_len: Option<u32>,
        action: crate::views::CountAction,
        subject: &str,
        reason: Option<hd_tir::own::Reason>,
    ) {
        if source_len.is_some() && self.origins.is_none() || start == self.body.len() {
            return;
        }
        let len = self.body.len();
        let origins = self.origins.get_or_insert_with(|| vec![None; len]);
        let base = *self
            .count_origin_base
            .get_or_insert(source_len.unwrap_or(0));
        if let Some(source_len) = source_len {
            assert_eq!(base, source_len);
        }
        let site = self.count_sites;
        self.count_sites += 1;
        let mut tokens = BTreeMap::new();
        for k in start..self.body.len() {
            let original = if source_len.is_some() {
                let Some(original) = source_origin_in(&self.count_origins, Some(base), origins[k])
                else {
                    continue;
                };
                assert!(
                    original < base,
                    "real source instruction precedes metadata tokens"
                );
                Some(original)
            } else {
                None
            };
            let token = *tokens.entry(original).or_insert_with(|| {
                let token = base
                    .checked_add(u32::try_from(self.count_origins.len()).expect("origin notes"))
                    .expect("origin token");
                self.count_origins.push(crate::views::CountOrigin {
                    origin: original,
                    site,
                    action,
                    subject: subject.to_owned(),
                    reason: reason.expect("a count op with no TIR statement or named site"),
                    inlined: false,
                });
                token
            });
            origins[k] = Some(token);
        }
    }

    /// Pushes the zero of `v`.
    pub fn push_zero(&mut self, v: Val) {
        self.op(crate::op::Op::zero(v));
    }

    /// Sets local `l`, a parameter or a local, to its type's zero.
    pub fn zero(&mut self, l: u32) {
        let at = l as usize;
        let v = match self.params.get(at) {
            Some(v) => *v,
            None => self.locals[at - self.params.len()],
        };
        self.op(Instruction::zero(v));
        self.set(l);
    }

    /// Names local `l` for development tools, when they are tracked.
    pub fn name_local(&mut self, l: u32, name: impl Into<String>) {
        if let Some(names) = &mut self.local_names {
            names.insert(l, name.into());
        }
    }

    /// Records a static allocation dependency and its optional source label.
    pub fn mark_static(&mut self, at: DataAddr) {
        self.data_refs.push(at);
        if let Some(statics) = &mut self.statics {
            statics.insert(at);
        }
    }

    /// Pushes static data address `at`: an absolute one is a number.
    pub fn static_addr(&mut self, at: DataAddr) {
        self.mark_static(at);
        if at.data == DataId::ABS {
            self.addr_const(u64::from(at.offset));
        } else {
            self.push(Ins::Static(at));
        }
    }

    /// Pushes binding literal address `at` ([`Module::binding_literal`]),
    /// which the link places only if a function still pushes it.
    pub fn binding_static(&mut self, at: DataAddr) {
        if let Some(statics) = &mut self.statics {
            statics.insert(at);
        }
        self.push(Ins::Static(at));
    }

    pub fn address(&mut self, address: Address) {
        match address {
            Address::Static(at) => self.static_addr(at),
            Address::Binding(key) => self.global_get(Global::Binding(key)),
        }
    }

    /// Declares one local per `vals`, in order: the same locals as that many
    /// [`Self::local`] calls.
    pub fn locals<const N: usize>(&mut self, vals: [Val; N]) -> [u32; N] {
        vals.map(|v| self.local(v))
    }

    /// A fresh local of type `v`: its index.
    pub fn local(&mut self, v: Val) -> u32 {
        self.locals.push(v);
        u32::try_from(self.params.len() + self.locals.len() - 1).expect("locals")
    }

    pub fn push(&mut self, ins: Ins) {
        if let Some(origins) = &mut self.origins {
            assert_eq!(origins.len(), self.body.len());
            origins.push(self.origin_at);
        }
        let action = |f: &Self| match &ins {
            Ins::Call(s, _) => crate::views::helper_count_action(&f.symbols.get(*s)),
            Ins::Count(c, _) => crate::views::helper_count_action(&f.symbols.get(c.to)),
            _ => None,
        };
        if cfg!(not(target_arch = "wasm32")) && self.names_counts && action(self).is_some() {
            self.assert_named();
        }
        let action = if self.origins.is_some() {
            action(self)
        } else {
            None
        };
        let start = self.body.len();
        if let Some(edge) = Self::edge(ins) {
            self.callees.push(edge);
        }
        self.body.push(ins);
        // Label raw emitter helper calls too. Typed counting overwrites this
        // fallback with its source type; inlining preserves the same site.
        if let (Some(action), Some(base), Some(origin)) =
            (action, self.count_origin_base, self.origin_at)
            && self.count_origin(origin).is_none()
        {
            self.note_count(start, base, action, "counted reference", self.reason);
        }
    }

    pub fn remove(&mut self, index: usize) {
        if let Some(origins) = &mut self.origins {
            origins.remove(index);
        }
        self.body.remove(index);
    }

    pub fn op(&mut self, i: Instruction) {
        self.push(Ins::Op(i));
    }

    /// A call of `s`; of a count shim that runs no `Drop` hook, a count
    /// of its operands.
    pub fn call(&mut self, s: Sym) {
        if let Sym::Shim(_, retain, width, false) = s
            && let Ok(width) = u16::try_from(width)
        {
            return self.count(retain, (Of::Value, width), s);
        }
        let id = self.intern(s);
        self.push(Ins::Call(id, Site::at(self.at)));
    }

    /// `call_indirect` through the function table, at this signature.
    pub fn call_indirect(&mut self, params: Vec<Val>, results: Vec<Val>) {
        let id = self.symbols.intern_signature(params, results);
        self.push(Ins::CallIndirect(id, Site::at(self.at)));
    }

    /// A count by `to` of `width` operands of form `of` ([`Count`]).
    pub fn count(&mut self, retain: bool, (of, width): (Of, u16), to: Sym) {
        let to = self.intern(to);
        let count = Count {
            to,
            width,
            retain,
            of,
        };
        self.push(Ins::Count(count, Site::at(self.at)));
    }

    /// A retain of the address on the stack by std's `retain`.
    pub fn retain(&mut self, retain: Sym) {
        self.count(true, (Of::Address, 1), retain);
    }

    /// A call of runtime count function `s`, labeled as [`Func::push`]
    /// labels a count helper's.
    pub fn count_call(&mut self, s: Sym, action: crate::views::CountAction) {
        if cfg!(not(target_arch = "wasm32")) && self.names_counts {
            self.assert_named();
        }
        let start = self.body.len();
        match (action, s) {
            (crate::views::CountAction::Retain, s @ Sym::Inst(_)) => self.retain(s),
            (_, s) => self.call(s),
        }
        if let (Some(base), Some(origin)) = (self.count_origin_base, self.origin_at)
            && self.count_origin(origin).is_none()
        {
            self.note_count(start, base, action, "counted reference", self.reason);
        }
    }

    fn assert_named(&self) {
        assert!(
            self.reason.is_some(),
            "{}: a count op with no TIR statement or named site",
            self.name
        );
    }

    pub fn helper(&mut self, h: Helper) {
        // A panic helper never returns: say so at the call site, so the
        // engine need not treat the call as returning and keep state live
        // across it (#165).
        let diverges = matches!(h, Helper::Panic(_) | Helper::PanicStr | Helper::PanicWith);
        // A panic that formats a string writes it through `rt:to_buf`:
        // a cold call ([`Func::cold_helper`]), so an engine copies none of
        // it into a hot caller.
        match h {
            Helper::PanicStr => self.cold_helper(h, vec![self.ptr(); 2], vec![]),
            Helper::PanicWith => self.cold_helper(h, vec![self.ptr(); 4], vec![]),
            Helper::RetainKnown => self.count(true, (Of::Known, 1), Sym::Helper(h)),
            Helper::ReleaseRef => self.count(false, (Of::Address, 1), Sym::Helper(h)),
            Helper::ReleaseKnown => self.count(false, (Of::Known, 1), Sym::Helper(h)),
            h => self.call(Sym::Helper(h)),
        }
        if diverges {
            self.op(Instruction::Unreachable);
        }
    }

    /// A call of helper `h`, of signature `params -> results`, through the
    /// function table, for a path a caller rarely takes (a buffer's
    /// growth, a panic's formatting). V8 inlines no
    /// `call_indirect` (`--wasm-inlining-call-indirect` is off by default),
    /// while without call feedback (`--no-liftoff`) it inlines small direct
    /// callees by size, so the path, and the allocator and panic code it
    /// reaches, stay out of a hot caller's inlining budget, which then goes
    /// to its small callees (#165). The table slot costs a few bytes per
    /// call site.
    pub fn cold_helper(&mut self, h: Helper, params: Vec<Val>, results: Vec<Val>) {
        self.table_slot(Sym::Helper(h));
        self.call_indirect(params, results);
    }

    pub fn i32(&mut self, v: i32) {
        self.op(Instruction::I32Const(v));
    }

    /// The class of an address on this function's target
    /// ([`Val::pointer`]): the type of an address local or parameter.
    #[must_use]
    pub fn ptr(&self) -> Val {
        Val::pointer(self.target)
    }

    /// An address instruction: `ins`, written as its `i32` form, on the
    /// target's address class ([`addr_op`]). On Wasm32 it is `ins`.
    pub fn addr(&mut self, ins: Instruction) {
        self.op(addr_op(self.target, ins));
    }

    /// An address or a size in bytes: `v` as an immediate of the
    /// address class, at the target's width. On Wasm32 it is the low 32
    /// bits: an address or a size there fits them, as memory32 indexes
    /// with an `i32`.
    pub fn addr_const(&mut self, v: u64) {
        match self.target {
            hd_base::WasmTarget::Wasm32 => {
                self.op(Instruction::I32Const(crate::emit::low_u32(v).cast_signed()));
            }
            hd_base::WasmTarget::Wasm64 => self.op(Instruction::I64Const(v.cast_signed())),
        }
    }

    /// The length of a static literal, `len` bytes, as an address-class
    /// immediate ([`Func::addr_const`]).
    pub fn addr_len(&mut self, len: usize) {
        self.addr_const(len as u64);
    }

    /// The address class's all-ones value: `memory.grow`'s failure.
    pub fn addr_all_ones(&mut self) {
        self.addr_signed(-1);
    }

    /// `v` sign-extended to the address class: a mask such as `-8`
    /// clears the low bits of a 64-bit address as of a 32-bit one.
    pub fn addr_signed(&mut self, v: i32) {
        match self.target {
            hd_base::WasmTarget::Wasm32 => self.op(Instruction::I32Const(v)),
            hd_base::WasmTarget::Wasm64 => self.op(Instruction::I64Const(i64::from(v))),
        }
    }

    /// The value class of local `l`, a parameter or a local.
    #[must_use]
    pub fn local_val(&self, l: u32) -> Val {
        let l = l as usize;
        self.params
            .get(l)
            .copied()
            .unwrap_or_else(|| self.locals[l - self.params.len()])
    }

    /// `bits` as a constant of class `v`, an integer class: an `i32`'s
    /// low 32 bits.
    pub fn int_const(&mut self, v: Val, bits: u64) {
        if v == Val::I64 {
            self.op(Instruction::I64Const(bits.cast_signed()));
        } else {
            self.op(Instruction::I32Const(
                crate::emit::low_u32(bits).cast_signed(),
            ));
        }
    }

    /// The address on the stack as an `i64`, zero-extended on Wasm32.
    pub fn addr_to_i64(&mut self) {
        if self.target == hd_base::WasmTarget::Wasm32 {
            self.op(Instruction::I64ExtendI32U);
        }
    }

    /// The address or size on the stack as an `i32` condition, nonzero
    /// when it is: nothing on Wasm32, where it is one already.
    pub fn addr_nonzero(&mut self) {
        if self.target == hd_base::WasmTarget::Wasm64 {
            self.op(Instruction::I64Const(0));
            self.op(Instruction::I64Ne);
        }
    }

    /// `addr += k` on the stack's address.
    pub fn addr_add(&mut self, k: u32) {
        self.addr_const(u64::from(k));
        self.addr(Instruction::I32Add);
    }

    /// Widens the `i32` on the stack, a byte count or an index, to the
    /// address class, zero-extended: nothing on Wasm32.
    pub fn widen_addr(&mut self) {
        if self.target == hd_base::WasmTarget::Wasm64 {
            self.op(Instruction::I64ExtendI32U);
        }
    }

    /// Loads the address-class word at `offset` from the address on the
    /// stack.
    pub fn addr_load(&mut self, offset: u64) {
        self.op(match self.target {
            hd_base::WasmTarget::Wasm32 => Instruction::I32Load(mem(HEAP, offset, 2)),
            hd_base::WasmTarget::Wasm64 => Instruction::I64Load(mem(HEAP, offset, 3)),
        });
    }

    /// Stores the address-class value on the stack at `offset` from the
    /// address under it.
    pub fn addr_store(&mut self, offset: u64) {
        self.op(match self.target {
            hd_base::WasmTarget::Wasm32 => Instruction::I32Store(mem(HEAP, offset, 2)),
            hd_base::WasmTarget::Wasm64 => Instruction::I64Store(mem(HEAP, offset, 3)),
        });
    }

    /// One step of a vtable widening: the parent table's address, a
    /// 4-byte static word at `offset` of the table on the stack.
    pub fn vtable_step(&mut self, offset: u32) {
        self.op(Instruction::I32Load(mem(HEAP, u64::from(offset), 2)));
        self.widen_addr();
    }

    /// Narrows the address-class value on the stack, a count the caller
    /// bounded below 4 GiB, to an `i32`: nothing on Wasm32.
    pub fn narrow_addr(&mut self) {
        if self.target == hd_base::WasmTarget::Wasm64 {
            self.op(Instruction::I32WrapI64);
        }
    }

    /// An `i64` byte count on the stack as the address class: wrapped on
    /// Wasm32, where the caller checked it fits, kept on Wasm64.
    pub fn addr_from_i64(&mut self) {
        if self.target == hd_base::WasmTarget::Wasm32 {
            self.op(Instruction::I32WrapI64);
        }
    }

    /// An address or a length: the bits of `v` as an `i32` immediate.
    pub fn u32(&mut self, v: u32) {
        self.op(Instruction::I32Const(v.cast_signed()));
    }

    const_operand! {
        add => I32Add, and => I32And, or => I32Or,
    }

    pub fn get(&mut self, l: u32) {
        self.op(Instruction::LocalGet(l));
    }

    pub fn set(&mut self, l: u32) {
        self.op(Instruction::LocalSet(l));
    }

    pub fn global_get(&mut self, g: Global) {
        let id = self.intern_global(g);
        self.push(Ins::GlobalGet(id));
    }

    pub fn global_set(&mut self, g: Global) {
        let id = self.intern_global(g);
        self.push(Ins::GlobalSet(id));
    }
}

/// Instruction `ins`, written in its `i32` form, on `target`'s address
/// class: on Wasm64 the `i64` instruction of the same operation, as
/// Cranelift's legalizer gives an `iadd` the ISA's pointer type. A load or
/// a store keeps its width and takes an `i64` address from the memory64
/// heap's index type; only one whose value is an address widens to `i64`.
/// Cost: one match.
#[must_use]
pub fn addr_op(target: hd_base::WasmTarget, ins: Instruction) -> Instruction {
    use Instruction as I;
    if target == hd_base::WasmTarget::Wasm32 {
        return ins;
    }
    match ins {
        I::I32Const(v) => I::I64Const(i64::from(v.cast_unsigned())),
        I::I32Add => I::I64Add,
        I::I32Sub => I::I64Sub,
        I::I32Mul => I::I64Mul,
        I::I32And => I::I64And,
        I::I32Or => I::I64Or,
        I::I32Xor => I::I64Xor,
        I::I32Shl => I::I64Shl,
        I::I32ShrU => I::I64ShrU,
        I::I32DivU => I::I64DivU,
        I::I32RemU => I::I64RemU,
        I::I32Eqz => I::I64Eqz,
        I::I32Eq => I::I64Eq,
        I::I32Ne => I::I64Ne,
        I::I32LtU => I::I64LtU,
        I::I32LeU => I::I64LeU,
        I::I32GtU => I::I64GtU,
        I::I32GeU => I::I64GeU,
        I::I32Load(m) => I::I64Load(m),
        I::I32Store(m) => I::I64Store(m),
        // ruled out: every other instruction is no address operation; a
        // caller that names one keeps it, and validation of a Wasm64
        // module rejects a mixed operand.
        other => other,
    }
}

/// A memory argument of `memory` with no offset, aligned to `align`
/// bytes' log.
#[must_use]
pub const fn mem(memory: u32, offset: u64, align: u32) -> wasm_encoder::MemArg {
    wasm_encoder::MemArg {
        offset,
        align,
        memory_index: memory,
    }
}

/// The private symbols a later REPL module may import. Names belong to the
/// module that defined them; they never depend on display names or dense IDs
/// in the later compiler invocation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    functions: BTreeMap<Sym, SessionFunction>,
    globals: BTreeMap<Global, SessionGlobal>,
    table_slots: BTreeMap<Sym, u32>,
    descriptor_slots: BTreeMap<(Sym, DescriptorKey), u32>,
    modules: u32,
    table_len: u32,
    inputs: BTreeSet<u32>,
    initialized: BTreeSet<Hash128>,
    #[cfg(feature = "checked-report")]
    descriptors: Vec<(u32, u8)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SessionGlobal {
    module: u32,
    name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SessionFunction {
    module: u32,
    name: String,
    params: Vec<Val>,
    results: Vec<Val>,
}

impl Session {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.modules == 0
    }

    pub(crate) fn prepare(&self, entry: &mut crate::Entry) {
        if let crate::Entry::Inputs(inputs) = entry {
            inputs.retain(|i| !self.inputs.contains(&i.number));
            for input in inputs {
                input
                    .before
                    .retain(|(key, _)| !self.initialized.contains(key));
                input
                    .after
                    .retain(|(key, _)| !self.initialized.contains(key));
            }
        }
    }

    pub(crate) fn complete(&mut self, entry: &crate::Entry) {
        if let crate::Entry::Inputs(inputs) = entry {
            for input in inputs {
                self.inputs.insert(input.number);
                self.initialized.insert(input.key);
                self.initialized
                    .extend(input.before.iter().chain(&input.after).map(|(key, _)| *key));
            }
        }
    }

    pub(crate) fn has_binding(&self, key: Hash128) -> bool {
        self.globals.contains_key(&Global::Binding(key))
    }

    /// The bindings an earlier input gave Wasm globals, which keep the
    /// values it stored. One pass over the globals.
    pub(crate) fn stored_bindings(&self) -> hd_base::HashSet<Hash128> {
        (self.globals.keys())
            .filter_map(|g| match g {
                Global::Storage(h, ..) => Some(*h),
                _ => None,
            })
            .collect()
    }
}

/// A vtable index held by [`Module::vtable_reserve`] until
/// [`ReservedVtable::fill`] consumes it.
#[must_use]
pub struct ReservedVtable(usize);

impl ReservedVtable {
    /// The reserved index, for slots that refer to it.
    #[must_use]
    pub fn index(&self) -> usize {
        self.0
    }

    /// Makes this reserved vtable the table `built`, which
    /// [`Module::vtable_full`] has just returned, and returns its index.
    /// Only [`Module::vtable_reserve`] makes a [`ReservedVtable`], and this
    /// consumes it, so each reservation is filled exactly once.
    pub fn fill(self, m: &mut Module, built: usize) -> usize {
        let k = self.0;
        m.reserved_vtables.remove(&k);
        // A table that is new is the last one: it moves into `k`, dropping
        // the placeholder. One that deduplicated into an older table is
        // copied, since that one stays.
        if built + 1 == m.vtables.len() && built > k {
            m.vtables.swap_remove(k);
        } else if built != k {
            m.vtables[k] = m.vtables[built].clone();
        }
        // `k` is now an unreserved table of that content: the index names
        // the first one, as a scan from the start would find it. A table
        // that moved into `k` from `built > k` is no longer there.
        let hash = vtable_hash(&m.vtables[k]);
        let at = m.vtable_at.entry(hash).or_insert(k);
        *at = (*at).min(k);
        k
    }
}

/// A static vtable's slots, its direct supertraits' vtables and its drive
/// slots ([`Module::vtable_full`]).
type VTable = (Vec<SymId>, Vec<usize>, Vec<SymId>);

/// The content hash [`Module::vtable_at`] indexes a vtable by.
fn vtable_hash((slots, parents, drives): &VTable) -> Hash128 {
    let mut h = hd_base::StableHasher::new("vtable");
    for part in [slots, drives] {
        h.u64(part.len() as u64);
        for s in part {
            h.u32(s.0);
        }
    }
    h.u64(parents.len() as u64);
    for p in parents {
        h.u64(*p as u64);
    }
    h.finish()
}

/// A count shim emission request: its type, kind, portion, whether it
/// takes its value by value, and its function key ([`Module::shim_key`]).
pub type ShimRequest = (
    hd_types::Ty,
    hd_layout::shims::Shim,
    hd_layout::shims::Portion,
    bool,
    Hash128,
);

/// What one instance's emission adds to the module's shared tables, kept
/// apart from them, as rustc's codegen unit, until the link merges it in
/// emission order ([`Module::merge`]).
#[derive(Default)]
struct Unit {
    /// The functions it defined, by local symbol id.
    defines: Vec<(SymId, Func)>,
    /// The count shims it asked for that the module had not, as
    /// [`Module::shims`] holds them, and in the order it asked, by shape.
    shims: hd_base::HashMap<(Hash128, hd_layout::shims::Shim, bool), Hash128>,
    shim_queue: Vec<(Hash128, ShimRequest)>,
    /// Its edits of the tables emission only writes, in order.
    edits: Vec<Edit>,
    /// Its static data requests, each its local data symbol's
    /// definition, by the symbol's number ([`LOCAL`] set in its id).
    statics: Vec<Static>,
    /// With origins: the names it gave static addresses
    /// ([`Module::label_static`]), in order.
    labels: Vec<(DataAddr, String)>,
    /// Whether the merge emits it again in order ([`Module::in_order`]).
    serial: bool,
    /// The static objects it named, by local number, which its
    /// `Ins::VTable` holds with [`LOCAL`] set: the merge makes each the
    /// module's.
    objects: Vec<Object>,
    /// Each static closure object's local number in `objects`, by its code.
    fn_object_at: hd_base::HashMap<SymId, usize>,
    /// The instances its emission looked up by key ([`Module::inst`]),
    /// whose content a stored unit's reuse checks again.
    reads: std::cell::RefCell<Vec<Hash128>>,
}

/// A static object a unit names and the module numbers. A unit holds no
/// copy of a vtable, as rustc's codegen units and wasm-ld's comdats do,
/// each of which emits one and lets the linker keep the first: it says
/// which it needs, and the merge builds each once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Object {
    /// The closure object of a capture-free code ([`Module::fn_object`]).
    Code(SymId),
    /// The vtable of a coercion to a trait value ([`Module::trait_table`]).
    Table(TraitTable),
}

/// The vtable instruction `at` of the unit's instance gives a value of type
/// `from`. Collection's number for it is this link's, so the unit names the
/// coercion, whose target the merge reads. `names` and `shims` are how many
/// of its symbols and count shims the unit had named by then: the merge
/// builds the table between those and the later ones, so every symbol and
/// shim takes the place it would have had in one module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TraitTable {
    pub at: u32,
    pub from: Ty,
    pub names: u32,
    pub shims: u32,
}

/// One instance's emission on a module of its own ([`Module::emit_unit`]):
/// its local symbol view, its unit and its function.
pub(crate) struct Emitted<E> {
    symbols: Symbols,
    unit: Unit,
    f: Result<Func, E>,
    /// A serial unit's body facts cell, which its siblings share, for its
    /// emission again in the merge: the body's facts are computed once,
    /// not once per sub-body.
    cell: Option<(hd_base::InstId, crate::emit::BodyFactCell)>,
}

impl<E> Emitted<E> {
    /// The count shims it asks for, in order.
    pub(crate) fn shims(&self) -> impl Iterator<Item = ShimRequest> {
        self.unit.shim_queue.iter().map(|&(_, ask)| ask)
    }
    /// Shares the locals of each function direct calls reach
    /// ([`Module::emit_unit`]).
    pub(crate) fn share_locals(&mut self) {
        let mut worker = false;
        for (id, g) in &mut self.unit.defines {
            if let Sym::Part(_, part) = &*self.symbols.get(*id) {
                worker |= *part == Part::Indirect;
                crate::opt::coalesce(g);
                g.coalesced = true;
            }
        }
        if let Some(g) = self.f.as_mut().ok().filter(|_| !worker) {
            crate::opt::coalesce(g);
            g.coalesced = true;
        }
    }

    /// The instances its emission looked up by key, in order.
    pub(crate) fn take_reads(&self) -> Vec<Hash128> {
        self.unit.reads.take()
    }
}

/// A static data request of a unit, which the merge makes of the module
/// in order ([`Module::place_statics`]).
#[cfg_attr(feature = "testing", derive(Debug))]
enum Static {
    /// [`Module::static_bytes`].
    Bytes(Vec<u8>, u32),
    /// [`Module::static_record`], its address words still unit addresses.
    Record(Vec<u8>, u32, Vec<(u32, DataAddr)>),
    /// [`Module::static_slot`].
    Slot(u32, u32),
    /// [`Module::binding_literal`]: the bytes and the pointer's offset.
    Literal(Vec<u8>, u32),
    /// [`Module::static_room`].
    Room(Vec<u8>, u32),
}

/// An edit of a table that emission writes and never reads, applied in
/// emission order ([`Module::edit`]).
#[cfg_attr(feature = "testing", derive(Debug))]
pub(crate) enum Edit {
    /// [`Module::stored`] gets this entry.
    Stored(Hash128, Stored),
    /// [`Module::storage_names`] gets this name, replacing one it holds
    /// when `true`.
    StorageName(Hash128, String, bool),
    /// [`Module::frames`] gets this payload size.
    Frame(Hash128, u32),
    /// [`Module::frame_spills`] gets this layout.
    FrameSpill(Hash128, crate::task::FrameSpill),
    /// [`Module::package_contract`] records this host interface once
    /// (`boundary::record_package_interface`).
    PackageInterface(hd_host_abi::schema::Interface),
    /// [`Module::c_tables`] records the C table of this C-bound root
    /// interface once (`rt::c_vtable`).
    CTable(hd_host_abi::c::Table),
}

/// A constant-initialized binding of a type made of several values
/// (`module.init.constant`), which its module cycle's first init stores
/// ([`Facts::init_values`]).
#[derive(Clone, Debug)]
pub struct InitValue {
    /// The binding's path hash.
    pub binding: Hash128,
    /// Its type.
    pub ty: hd_types::Ty,
    /// Its value ([`hd_tir::ir::const_value`]).
    pub words: Vec<u32>,
    /// Whether some code writes the binding or a place in it: a list's
    /// values then get static data of their own, which no other constant
    /// shares.
    pub written: bool,
    /// Whether the binding's init runs again, as a test program's does
    /// before each test: a written list's values are then copied back
    /// from a pristine copy each time it runs.
    pub reruns: bool,
}

/// What the link prepares before it emits the instances, which their
/// emission reads and never writes: one copy, shared by the units that
/// emit at once (#2383). [`Module`] reads it through `Deref`.
#[derive(Clone)]
pub struct Facts {
    /// The build's Wasm target (`types.usize.targets`): the class of an
    /// address ([`Val::pointer`]) and whether the heap is a memory64.
    pub target: hd_base::WasmTarget,
    pub track_origins: bool,
    #[cfg(feature = "checked-report")]
    pub count_audit: bool,
    /// Allocation-kind diagnostics are not part of the fixture ABI. Real
    /// programs and session links retain them, including across epochs.
    #[cfg(feature = "checked-report")]
    pub allocation_kind_reporting: bool,
    /// Collected initializer identities, including fixture roots without an
    /// entry helper. Only closed-world links use them for constant storage.
    pub init_insts: Vec<Hash128>,
    /// The constant-initialized bindings in static slots
    /// (`module.init.constant`), by the init instance whose start stores
    /// them: each binding's path hash, type and value bits. A module
    /// cycle's are its first run's, so each has its value before any
    /// statement of the cycle runs ([`crate::const_globals`]).
    pub slot_consts: BTreeMap<Hash128, Vec<(Hash128, hd_types::Ty, u64)>>,
    /// The constant-initialized bindings of a type made of several
    /// values (`module.init.constant`), by the init instance whose start
    /// stores them, as [`Facts::slot_consts`] are: each binding's value
    /// words ([`hd_tir::ir::const_value`]).
    pub init_values: BTreeMap<Hash128, Vec<InitValue>>,
    /// Initialized session interfaces can receive callers from later modules.
    pub open_world: bool,
    /// The bang methods that some call awaits at once through a trait
    /// value, whose vtables carry a drive slot (§23.39).
    pub driven: hd_base::HashSet<hd_base::DefId>,
    /// Methods synchronously consumed by `block_on`, with caller-local host storage.
    pub blocking_driven: hd_base::HashSet<hd_base::DefId>,
    /// Closed-program methods whose dynamic calls all use drive slots.
    /// Their vtables need no normal cold-constructor slot.
    pub drive_only: hd_base::HashSet<hd_base::DefId>,
    /// Ready bodies have no resume ABI; their cold frames only cancel before polling.
    pub ready: hd_base::HashSet<Hash128>,
    /// The std runtime every linked program provides to its helpers.
    pub runtime: crate::Runtime,
    /// Each instance by its key, for a caller to read how its callee takes
    /// its parameters (`crates/hd_wasm/DESIGN.md` §23.25). Emission reads
    /// it through [`Module::inst`], which records the read.
    inst_of: hd_base::HashMap<Hash128, hd_base::InstId>,
    /// Per instance, what its worker takes or gives by address, once
    /// (`emit/indirect.rs`).
    pub(crate) indirect_params: Vec<Option<crate::emit::IndirectParams>>,
    /// The top-level bindings some reference refers to, by path hash:
    /// each lives in a static slot at this address, not in Wasm globals
    /// (`crates/hd_wasm/DESIGN.md` §23.20).
    pub addressed: hd_base::HashMap<Hash128, Address>,
    /// Those of them that are objects (`ref.excl.alias.global`): a binding
    /// a reference reaches and a place writes. Its slot starts after a
    /// header whose descriptor word holds the loans of references into
    /// it, so an access from any function checks them.
    pub objects: hd_base::HashSet<Hash128>,
    /// New REPL bindings own these slots in this module's static segment.
    pub binding_slots: hd_base::HashMap<Hash128, DataAddr>,
    /// The build's gates ([`crate::Input::gates`]).
    pub gates: Gates,
    /// The instances of `std.rt.cycle`, whose module init an acyclic
    /// program does not run.
    pub cycle_insts: BTreeSet<Hash128>,
    /// The instances of the runtime modules, whose inits a thread's
    /// instance runs too (`module.rt.thread.spawn`).
    pub rt_insts: BTreeSet<Hash128>,
    /// The instances of `@cold` functions: [`Module::finish`] lowers each
    /// direct call of one as [`Func::cold_helper`] lowers a helper's
    /// (`annot.inline.cold`).
    pub cold_insts: BTreeSet<Hash128>,
    /// The instances of `@inline(.Never)` and `@cold` functions, whose
    /// calls [`Module::inline_leaves`] keeps (`annot.inline.never`).
    pub never_insts: BTreeSet<Hash128>,
    /// A reachable `thread_spawn`, which exports `hd.thread`: the heap is
    /// then a shared memory the host gives (`module.rt.thread.heap`).
    pub threads: bool,
    /// The types whose objects a pointer loan may hold (model A,
    /// `emit/borrow.rs`), true where the loan may be exclusive; empty, no
    /// access through a `*T` checks a borrow state.
    pub lent: hd_base::HashMap<hd_types::Ty, bool>,
    /// The pointer loans elision keeps (`hd_tir::own::pointer`): by instance,
    /// the instruction that takes the loan, and the dereference it lies at.
    pub kept: hd_base::HashSet<crate::emit::LoanSite>,
    /// At least one retained loan can cross a return boundary.
    pub returned_loans: bool,
    /// The sites of [`Module::kept`], by instance: a `LoanBegin` whose
    /// site keeps no loan lowers to nothing.
    pub kept_sites: hd_base::HashSet<(hd_base::InstId, u32)>,
    /// The objects each access crosses, by instance and instruction
    /// (`hd_tir::own::pointer::Decisions::crossed`): the accesses the
    /// emitter checks.
    pub crossed: hd_base::HashMap<(hd_base::InstId, u32), hd_tir::own::pointer::Crossed>,
    /// The types of the objects a trait value of each trait may hold:
    /// those the program converts to it or to a trait below it
    /// (`hd_tir::own::pointer`), so a loan on a `*mut dyn` receiver's object
    /// holds one of them.
    pub dyn_types: hd_base::HashMap<hd_base::DefId, Vec<hd_types::Ty>>,
}

/// The module under construction.
pub struct Module {
    /// What the link prepares before emission and emission only reads,
    /// shared by every unit's emission ([`Facts`]).
    facts: Arc<Facts>,
    /// Reachable package capabilities and their generated adapter schemas.
    pub package_contract: hd_host_abi::schema::Contract,
    /// The C table of each C-bound root interface, by its import module,
    /// written as the [`hd_host_abi::c::SECTION`].
    pub c_tables: std::collections::BTreeMap<String, hd_host_abi::c::Table>,
    /// Interface lookup during construction; finish sorts the contract only
    /// after all recording is complete.
    pub package_interface_at: hd_base::HashMap<String, usize>,
    #[cfg(feature = "testing")]
    pub package_interface_probes: usize,
    /// The names of what the module holds.
    pub symbols: Symbols,
    /// What the instance being emitted adds to the shared tables
    /// ([`Module::merge`]).
    unit: Unit,
    /// The static slots of the top-level bindings, the module's first data
    /// symbols by [`DataId`]: each one's size and alignment.
    pub(crate) slots: Vec<(u32, u32)>,
    /// Static vtables: each one's slots, then the vtables of its direct
    /// supertraits, then async and blocking drive slots (§23.39), after the data.
    vtables: Vec<VTable>,
    /// The first unreserved vtable of each content hash (#1553): a
    /// request looks its table up here and compares it with one table,
    /// not with every table so far.
    vtable_at: hd_base::HashMap<Hash128, usize>,
    /// The vtable contents [`Module::vtable_full`] compared, which the
    /// cost test counts.
    #[cfg(feature = "testing")]
    pub vtable_compares: usize,
    /// Vtables [`Module::vtable_reserve`] holds for a table whose slots
    /// are still being built: no other table deduplicates into one.
    reserved_vtables: hd_base::HashSet<usize>,
    /// Host handle vtables by trait and package boundary
    /// (`boundary::handle_vtable`). Each is reserved before its
    /// slots are built, so a handle method that returns its own trait
    /// names the table being built (#1551).
    pub handle_vtables: hd_base::HashMap<(hd_base::DefId, bool), usize>,
    /// Concrete collected DAG nodes, once per payload adapter representation.
    /// `bool` distinguishes boxed leaves from a payload already an address.
    pub(crate) dyn_vtables: hd_base::HashMap<(hd_mono::VTableId, Ty, bool), usize>,
    /// First DFS paths per supplier, shared by dispatch and row adapters.
    pub(crate) dyn_paths: hd_base::HashMap<Ty, hd_mono::dyn_graph::DynPaths>,
    /// The recursive boundary types' codecs (`boundary::Named`, #1550).
    pub named_codecs: crate::boundary::Named,
    /// All count boundaries of an immutable body, shared by its instances
    /// and sub-bodies rather than rescanned for each parameter or closure.
    pub(crate) body_fact: Option<(hd_base::InstId, crate::emit::BodyFactCell)>,
    /// Lazy body loan facts shared by collected sub-bodies through stable IDs.
    /// Each suspending instance's frame payload size.
    pub frames: hd_base::HashMap<Hash128, u32>,
    /// Deferred scalar layout for shared frame materialization.
    pub(crate) frame_spills: hd_base::HashMap<Hash128, crate::task::FrameSpill>,
    /// In checked mode, each stored binding or once-cell, which the audit
    /// at exit releases and zeros first (§23.24).
    pub stored: BTreeMap<Hash128, Stored>,
    /// The constant-initialized top-level bindings in Wasm globals
    /// (`module.init.constant`), by path hash: the global's type, the bits
    /// it starts with, as no init stores it, and whether a checked build's
    /// teardown gives it back that value for a test's re-init: not a
    /// runtime binding, which the audit after the teardown reads and
    /// whose init no re-init runs again.
    pub const_inits: ConstInits,
    /// In a program that runs steps in step instances, every key a
    /// context can hold, by id, with its trait's name: entries record
    /// their roots' providers (`rt::Roots`), and `rt:step_foreign`
    /// names a key by it. `None` in any other program.
    pub step_keys: Option<Vec<(i64, String)>>,
    /// Each count shim emission asked for (`emit::shims`), by shape and
    /// kind: its key. Types of one shape share it; each is queued once, the
    /// first type of its shape, so the drain ends.
    pub shims: hd_base::HashMap<(Hash128, hd_layout::shims::Shim, bool), Hash128>,
    pub shim_queue: Vec<ShimRequest>,
    /// With origins: what each static data address holds, for
    /// development tools ([`crate::StaticData`]).
    pub static_labels: hd_base::HashMap<DataAddr, crate::StaticData>,
    /// With origins: each top-level binding's or once-cell's path, by its
    /// path hash, which names its globals.
    pub storage_names: hd_base::HashMap<Hash128, String>,
}

impl Module {
    #[must_use]
    pub fn new(runtime: &crate::Runtime) -> Self {
        Self {
            facts: Arc::new(Facts {
                target: hd_base::WasmTarget::default(),
                track_origins: Default::default(),
                #[cfg(feature = "checked-report")]
                count_audit: Default::default(),
                #[cfg(feature = "checked-report")]
                allocation_kind_reporting: true,
                init_insts: Vec::default(),
                slot_consts: BTreeMap::default(),
                init_values: BTreeMap::default(),
                open_world: Default::default(),
                driven: hd_base::HashSet::default(),
                blocking_driven: hd_base::HashSet::default(),
                drive_only: hd_base::HashSet::default(),
                ready: hd_base::HashSet::default(),
                runtime: *runtime,
                inst_of: hd_base::HashMap::default(),
                indirect_params: Vec::new(),
                addressed: hd_base::HashMap::default(),
                objects: hd_base::HashSet::default(),
                binding_slots: hd_base::HashMap::default(),
                gates: Gates::default(),
                cycle_insts: BTreeSet::default(),
                rt_insts: BTreeSet::default(),
                cold_insts: BTreeSet::default(),
                never_insts: BTreeSet::default(),
                threads: false,
                lent: hd_base::HashMap::default(),
                kept: hd_base::HashSet::default(),
                returned_loans: false,
                kept_sites: hd_base::HashSet::default(),
                crossed: hd_base::HashMap::default(),
                dyn_types: hd_base::HashMap::default(),
            }),
            package_contract: hd_host_abi::schema::Contract::default(),
            c_tables: std::collections::BTreeMap::new(),
            package_interface_at: hd_base::HashMap::default(),
            #[cfg(feature = "testing")]
            package_interface_probes: 0,
            symbols: Symbols::default(),
            unit: Unit::default(),
            slots: Vec::new(),
            vtables: Vec::default(),
            vtable_at: hd_base::HashMap::default(),
            #[cfg(feature = "testing")]
            vtable_compares: Default::default(),
            reserved_vtables: hd_base::HashSet::default(),
            handle_vtables: hd_base::HashMap::default(),
            dyn_vtables: hd_base::HashMap::default(),
            dyn_paths: hd_base::HashMap::default(),
            named_codecs: crate::boundary::Named::default(),
            body_fact: None,
            frames: hd_base::HashMap::default(),
            frame_spills: hd_base::HashMap::default(),
            stored: BTreeMap::default(),
            const_inits: BTreeMap::default(),
            step_keys: None,
            shims: hd_base::HashMap::default(),
            shim_queue: Vec::new(),
            static_labels: hd_base::HashMap::default(),
            storage_names: hd_base::HashMap::default(),
        }
    }
}

/// The module of a unit, as [`Module::emit_unit`] makes one.
#[cfg(feature = "testing")]
impl Default for Module {
    fn default() -> Self {
        let mut unit = Self::new(&crate::testing::runtime());
        unit.symbols = Symbols::unit();
        unit
    }
}

/// Stored values and how they count (§23.24), with a static
/// slot when addressed. A once-cell includes its uncounted flag after its
/// result values so teardown resets the cache between test cases.
#[derive(Clone, Debug)]
pub struct Stored {
    pub vals: Vec<Val>,
    pub counted: crate::rt::Counted,
    pub slot: Option<(Address, Vec<crate::layout::Leaf>)>,
}

impl Facts {
    /// Instance `key`, read for a unit's key, not by its emission.
    #[must_use]
    pub(crate) fn instance(&self, key: Hash128) -> Option<hd_base::InstId> {
        self.inst_of.get(&key).copied()
    }
    /// Indexes instance `id` by its key `key` ([`Module::inst`]).
    pub fn index_instance(&mut self, key: Hash128, id: hd_base::InstId) {
        self.inst_of.insert(key, id);
    }
}

impl crate::Reads for Facts {
    fn gates(&self) -> &Gates {
        &self.gates
    }
}

impl std::ops::Deref for Module {
    type Target = Facts;
    fn deref(&self) -> &Facts {
        &self.facts
    }
}
impl Module {
    /// The prepared facts to write: before emission, or after it, when
    /// no unit shares them, so no copy is made.
    pub fn facts_mut(&mut self) -> &mut Facts {
        Arc::make_mut(&mut self.facts)
    }
    pub fn func(&self, name: impl Into<String>, params: Vec<Val>, results: Vec<Val>) -> Func {
        let mut f = Func::new(self.symbols.clone(), name, params, results);
        f.target = self.facts.target;
        f
    }

    /// What the link prepared, for a unit of its own ([`Module::emit_unit`]).
    pub(crate) fn shared(&self) -> &Arc<Facts> {
        &self.facts
    }

    /// The class of an address on the module's target ([`Val::pointer`]).
    #[must_use]
    pub fn ptr(&self) -> Val {
        Val::pointer(self.facts.target)
    }

    /// The module's Wasm target.
    #[must_use]
    pub fn target(&self) -> hd_base::WasmTarget {
        self.facts.target
    }
    /// Defines a symbol without moving its semantic ordering into the id.
    /// The function key of `t`'s `kind` shim, queued for the drain the
    /// first time it is asked for: in an instance's unit while it is
    /// emitted, which the merge queues unless an earlier unit did.
    pub fn shim_key(
        &mut self,
        t: hd_types::Ty,
        shape: Hash128,
        kind: hd_layout::shims::Shim,
        portion: hd_layout::shims::Portion,
        by_value: bool,
    ) -> Hash128 {
        let local = self.symbols.is_local();
        if let Some(&key) = self.shims.get(&(shape, kind, by_value)).or_else(|| {
            local
                .then(|| self.unit.shims.get(&(shape, kind, by_value)))
                .flatten()
        }) {
            return key;
        }
        let mut h = hd_base::StableHasher::new("count-shim");
        h.hash(shape);
        let word = match kind {
            hd_layout::shims::Shim::Retain => 1,
            hd_layout::shims::Shim::Release => 0,
            hd_layout::shims::Shim::CellDrop => 4,
        };
        h.u32(word | u32::from(by_value) << 1);
        let key = h.finish();
        let request = (t, kind, portion, by_value, key);
        if local {
            self.unit.shims.insert((shape, kind, by_value), key);
            self.unit.shim_queue.push((shape, request));
        } else {
            self.shims.insert((shape, kind, by_value), key);
            self.shim_queue.push(request);
        }
        key
    }

    /// Defines `s`, a part of the unit being emitted.
    pub fn define(&mut self, s: Sym, f: Func) {
        let id = self.symbols.intern(s);
        assert!(
            self.symbols.is_local() && Arc::ptr_eq(&self.symbols.0, &f.symbols.0),
            "a function of the unit"
        );
        self.unit.defines.push((id, f));
    }
    /// Runs `emit`, instance `id`'s emission, on a module of its own: it
    /// reads `facts`, numbers what it names in tables of its own
    /// ([`Symbols::unit`]) and keeps what it adds in its [`Unit`] for
    /// [`Module::merge`]. Units emit at once on the task's threads.
    /// With `share_locals`, a dev unit's functions' locals are shared here
    /// ([`Func::coalesced`]).
    /// Cost: one empty module, and the cell of the instance's body facts,
    /// kept until the merge for a serial unit.
    pub(crate) fn emit_unit<E>(
        facts: &Arc<Facts>,
        cell: Option<(hd_base::InstId, crate::emit::BodyFactCell)>,
        share_locals: bool,
        emit: impl FnOnce(&mut Self) -> Result<Func, E>,
    ) -> Emitted<E> {
        let mut unit = Self::new(&facts.runtime);
        unit.facts = Arc::clone(facts);
        unit.symbols = Symbols::unit();
        unit.body_fact.clone_from(&cell);
        let emit_result = emit(&mut unit);
        // Dev shares each function's locals here, on the task's threads,
        // and the unit store keeps the result (Cranelift's per-function
        // regalloc, cached with rustc's codegen-unit work product): the
        // link's later rewrites (statics, cold calls, constant reads)
        // replace instructions, never a local's reads or writes. A serial
        // unit is emitted again at the merge, and the link shares that.
        // Only the functions direct calls reach are shared here: a
        // suspending instance's parts (its body, poll, cancel, drop and
        // lent constructor), and the instance's worker when it has one, as
        // the link drops the leaf-ABI wrapper that only tables call
        // (`emit/indirect.rs`), and sharing every wrapper cost
        // struct-chain-values quadratic work.
        let mut emitted = Emitted {
            symbols: unit.symbols,
            cell: cell.filter(|_| unit.unit.serial),
            unit: unit.unit,
            f: emit_result,
        };
        if share_locals && !facts.optimized() && !emitted.unit.serial {
            emitted.share_locals();
        }
        emitted
    }
    /// Queues the count shim a merged unit asked for, unless another unit
    /// asked for it first.
    fn queue_shim(&mut self, (shape, request): (Hash128, ShimRequest)) {
        let (_, kind, _, by_value, key) = request;
        if self.shims.insert((shape, kind, by_value), key).is_none() {
            self.shim_queue.push(request);
        }
    }
    /// Instance `key`, whose body or facts emission is about to read: a
    /// unit records the read ([`Unit::reads`]), so a stored unit is reused
    /// only while that instance's content is unchanged.
    #[must_use]
    pub(crate) fn inst(&self, key: Hash128) -> Option<hd_base::InstId> {
        if self.symbols.is_local() {
            self.unit.reads.borrow_mut().push(key);
        }
        self.facts.inst_of.get(&key).copied()
    }
    /// The facts the units read, shared ([`Module::emit_unit`]).
    #[must_use]
    pub(crate) fn shared_facts(&self) -> Arc<Facts> {
        Arc::clone(&self.facts)
    }
    /// Marks the unit being emitted as one the merge emits again in order
    /// ([`Module::merge`]): it made an entry of a table the module numbers
    /// and caches by content, as the named boundary types.
    pub(crate) fn in_order(&mut self) {
        self.unit.serial |= self.symbols.is_local();
    }
    /// Applies `edit`: in the instance's unit while one is emitted, which
    /// the merge applies in the order the emission made them.
    pub(crate) fn edit(&mut self, edit: Edit) {
        if self.symbols.is_local() {
            self.unit.edits.push(edit);
            return;
        }
        match edit {
            Edit::Stored(key, stored) => {
                self.stored.insert(key, stored);
            }
            Edit::StorageName(key, name, true) => {
                self.storage_names.insert(key, name);
            }
            Edit::StorageName(key, name, false) => {
                self.storage_names.entry(key).or_insert(name);
            }
            Edit::Frame(key, size) => {
                self.frames.insert(key, size);
            }
            Edit::FrameSpill(key, spill) => {
                self.frame_spills.insert(key, spill);
            }
            Edit::PackageInterface(interface) => {
                crate::boundary::add_package_interface(self, interface);
            }
            Edit::CTable(table) => {
                // ruled out: `rt::c_vtable` records a trait's table once
                // per provider key, from the trait's own declaration.
                debug_assert!(
                    self.c_tables
                        .get(&table.module)
                        .is_none_or(|known| *known == table),
                    "two C tables for one module"
                );
                self.c_tables.entry(table.module.clone()).or_insert(table);
            }
        }
    }

    /// The address of `bytes` in static data, one symbol per distinct
    /// content, aligned to `align`.
    pub fn static_bytes(&mut self, bytes: &[u8], align: u32) -> DataAddr {
        self.unit_static(Static::Bytes(bytes.to_vec(), align))
    }

    /// The address a top-level binding's literal of constants pushes
    /// (`emit/list.rs`): `bytes` from its header, the pointer `offset`
    /// bytes in. The link gives it static data only when code still
    /// pushes it after the init constants fold, so a binding no code
    /// reads costs no bytes.
    pub fn binding_literal(&mut self, bytes: &[u8], offset: u32) -> DataAddr {
        self.unit_static(Static::Literal(bytes.to_vec(), offset)) + offset
    }

    /// The static address of an immutable record `bytes` whose words at
    /// `pointers` (byte offsets, each 4-aligned) are static addresses, one
    /// copy per distinct content, as rustc's promoted constants: a
    /// constant literal's place (`ref.static.literal`). Each address word
    /// is a relocation the layout resolves, and a session extension
    /// relocates once.
    pub fn static_record(
        &mut self,
        bytes: &[u8],
        align: u32,
        pointers: &[(u32, DataAddr)],
    ) -> DataAddr {
        if pointers.is_empty() {
            return self.static_bytes(bytes, align);
        }
        self.unit_static(Static::Record(bytes.to_vec(), align, pointers.to_vec()))
    }

    /// Names static data address `at` for development tools.
    pub fn label_static(&mut self, at: DataAddr, label: &str) {
        if self.track_origins && at.data.0 & LOCAL != 0 && self.symbols.is_local() {
            self.unit.labels.push((at, label.to_owned()));
        } else if self.track_origins {
            self.static_labels
                .insert(at, crate::StaticData::Named(label.to_owned()));
        }
    }

    /// The address of a new copy of `bytes` in static data, aligned to
    /// `align`, which no other use shares: values the program writes in
    /// place, as Rust's `.data` holds a `static mut` array.
    pub fn static_room(&mut self, bytes: &[u8], align: u32) -> DataAddr {
        self.unit_static(Static::Room(bytes.to_vec(), align))
    }

    /// The address of `size` new zero bytes of static data, aligned to
    /// `align`, which no other use shares: a slot the program writes, the
    /// unit's own or, before emission, the module's.
    pub fn static_slot(&mut self, size: u32, align: u32) -> DataAddr {
        if self.symbols.is_local() {
            return self.unit_static(Static::Slot(size, align));
        }
        // ruled out: a slot is a top-level binding, fewer than 2^30.
        let id = crate::emit::required(
            u32::try_from(self.slots.len())
                .ok()
                .filter(|&k| k < DataId::ABS.0),
            "static data symbols",
        );
        self.slots.push((size.max(1), align.max(1)));
        DataAddr::of(DataId(id))
    }

    /// Unit request `request`, the unit's next data symbol: the merge
    /// makes it the module's ([`Module::place_statics`]).
    fn unit_static(&mut self, request: Static) -> DataAddr {
        let at = next_index(self.unit.statics.len(), LOCAL);
        self.unit.statics.push(request);
        DataAddr::of(DataId(at))
    }

    /// The number of a static vtable whose slots are `slots`' table
    /// indices, then the addresses of the vtables `parents`, then the drive
    /// slots `drives` (§23.39), an address each; [`Ins::VTable`] names its
    /// address.
    ///
    /// Cost: hashing the table and one index lookup
    /// ([`Module::vtable_at`]), plus one table comparison in a debug build,
    /// so n requests do O(n) work, as an interner does; a scan of every
    /// earlier table made it O(n²) (#1553).
    pub fn vtable_full(&mut self, slots: Vec<Sym>, parents: Vec<usize>, drives: Vec<Sym>) -> usize {
        self.in_order();
        let v = (
            slots.into_iter().map(|s| self.symbols.intern(s)).collect(),
            parents,
            drives.into_iter().map(|s| self.symbols.intern(s)).collect(),
        );
        self.vtable_of(v)
    }

    /// The number of vtable `v`, whose symbols are interned.
    fn vtable_of(&mut self, v: VTable) -> usize {
        let hash = vtable_hash(&v);
        if let Some(&k) = self.vtable_at.get(&hash) {
            #[cfg(feature = "testing")]
            {
                self.vtable_compares += 1;
            }
            // ruled out: vtable_hash is a 128-bit stable content hash, the
            // identity this backend gives instances (`Hash128` keys) too, so
            // an equal hash is an equal table.
            debug_assert!(self.vtables[k] == v, "a vtable hash collision");
            return k;
        }
        self.vtables.push(v);
        self.vtable_at.insert(hash, self.vtables.len() - 1);
        self.vtables.len() - 1
    }

    /// The vtable index of the static closure object of the capture-free
    /// code `code`: `[count 0][descriptor 0][code's table slot]`, whose
    /// payload address [`Ins::VTable`] names. One object per code, so a
    /// function's value is one address; retain and release skip its count
    /// 0. A unit numbers the objects it names itself, and the merge makes
    /// each the module's: no table entry the module numbers is read, so the
    /// unit is not emitted again in order ([`Module::merge`]). Cost: one
    /// hash lookup in the unit, one vtable lookup ([`Module::vtable_full`])
    /// in the module.
    pub fn fn_object(&mut self, code: Sym) -> usize {
        let code = self.symbols.intern(code);
        let unit = &mut self.unit;
        let at = *unit.fn_object_at.entry(code).or_insert_with(|| {
            unit.objects.push(Object::Code(code));
            unit.objects.len() - 1
        });
        LOCAL as usize | at
    }

    /// The vtable index of the table that instruction `at` of the unit's
    /// instance, a coercion of a value of type `from`, takes, as
    /// [`Module::fn_object`] numbers a closure object: the unit's own, which
    /// the merge makes the module's. Cost: O(1).
    pub(crate) fn trait_table(&mut self, at: u32, from: Ty) -> usize {
        // ruled out: a unit's symbol table numbers fewer than 2^31 names.
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let ask = TraitTable {
            at,
            from,
            names: count(self.symbols.live().names.len()),
            shims: count(self.unit.shim_queue.len()),
        };
        self.unit.objects.push(Object::Table(ask));
        LOCAL as usize | (self.unit.objects.len() - 1)
    }

    /// A vtable index whose table [`ReservedVtable::fill`] supplies later,
    /// for a table whose own slots refer to it.
    pub fn vtable_reserve(&mut self) -> ReservedVtable {
        self.in_order();
        self.vtables.push(Default::default());
        let k = self.vtables.len() - 1;
        self.reserved_vtables.insert(k);
        ReservedVtable(k)
    }

    /// Whether a host call lends the host a value in the heap.
    fn lends(&self) -> bool {
        !self.c_tables.is_empty()
            || self.package_contract.interfaces.iter().any(|i| {
                i.methods.iter().any(|m| {
                    m.params
                        .iter()
                        .any(|p| matches!(p.value, hd_host_abi::schema::Value::Lent(_)))
                })
            })
    }

    /// The custom sections that say what the packages' hosts give: the
    /// interfaces' contract and the C providers' tables.
    fn package_sections(&mut self) -> StageResult<Vec<(&'static str, Vec<u8>)>> {
        let mut sections = Vec::new();
        if !self.package_contract.interfaces.is_empty() {
            self.package_contract
                .interfaces
                .sort_stable_by(|a, b| (&a.identity, a.handle).cmp(&(&b.identity, b.handle)));
            self.package_contract
                .validate()
                .map_err(|why| NotImplemented::bug(Stage::Link, why))?;
            let contract = self.package_contract.encode();
            sections.push((hd_host_abi::schema::SECTION, contract));
        }
        if !self.c_tables.is_empty() {
            let tables: Vec<_> = self.c_tables.values().cloned().collect();
            sections.push((hd_host_abi::c::SECTION, hd_host_abi::c::encode(&tables)));
        }
        Ok(sections)
    }
}

/// [`Module::const_inits`]: per binding's path hash, its global's type,
/// the bits it starts with, and whether the teardown gives them back.
pub type ConstInits = BTreeMap<Hash128, (Val, u64, bool)>;
