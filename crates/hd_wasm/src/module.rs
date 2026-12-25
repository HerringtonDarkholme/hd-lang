//! What a link settles before the linker makes its module: the facts its
//! instances' emission reads ([`Facts`]), the program's static vtables, the
//! slots of its bindings, and a unit's own tables ([`Emitted`]). The linker
//! is `selfhost/src/link` (`crates/hd_wasm/DESIGN.md` §23.45), and
//! [`request`] writes what it is asked.

// Keep Facts' instance index private while its child audits every field.
#[path = "units.rs"]
pub(super) mod units;

use crate::op::Op as Instruction;
use hd_base::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

use hd_base::{Hash128, NotImplemented, Stage, StageResult, WasmTarget};
use hd_opt::steps::Gates;
use hd_types::Ty;

use crate::rt::Helper;

pub(crate) mod wire;

pub(crate) mod request;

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
    /// per key.
    CellDrop(Hash128),
    /// A part of a suspending instance, beside its cold constructor.
    Part(Hash128, Part),
    Helper(Helper),
    Import(Import),
}

/// A function's dense index in its module's symbol table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymId(pub u32);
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
/// numbers what it names apart from the module, and the link renumbers it.
const LOCAL: u32 = 1 << 31;

/// The bit of a top-level binding literal's address until the link places
/// it: the bits below number it. Static data stays below this bit, as
/// `selfhost/src/link/data.hd` checks.
pub(crate) const PENDING: u32 = 1 << 30;

/// A static data symbol: one allocation of static data ([`Static`], or a
/// binding's slot, [`Module::static_slot`]), numbered in the order it was
/// made.
/// Code names an address in it as the symbol and an offset ([`DataAddr`]),
/// which only the data's layout at encoding fixes
/// (`selfhost/src/link/data.hd`), as an object file's data symbol
/// stays one until wasm-ld resolves its `R_WASM_MEMORY_ADDR_*`
/// relocations. A unit's own symbols have [`LOCAL`] set until its merge;
/// a binding literal's has [`PENDING`] set and numbers the literal until
/// the link places it.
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
    /// static data starts at `STATIC_BASE` and stays below [`PENDING`],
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

/// Entry `len` of a table: its id bits, `LOCAL` added in a unit's.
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
    /// The running root's table of its own providers (`Roots` of `selfhost/src/emit/rt/program.hd`), 0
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
/// the linker resolves.
#[derive(Clone, Copy, Debug)]
pub enum Ins {
    Op(Instruction),
    /// `i32.const` of a static address, which stays a data symbol and
    /// an offset until encoding ([`DataAddr`]). Session linking relocates
    /// this operand without interpreting unrelated integer constants.
    Static(DataAddr),
    /// `i64.const` of two words, low then high, either a static address:
    /// a copy of static data that holds one or a value packed
    /// from one.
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
    /// only their count bounds the field.
    Glue(SymId),
    /// A descriptor's release glue can recursively reach itself. This is a
    /// code-only marker: the linker emits no Wasm instruction for it.
    DrainGlue(SymId),
    /// A descriptor alias: a distinct slot with the same release glue, keyed
    /// by checked-report allocation kind.
    Descriptor(SymId, DescriptorKey),
    /// `call_indirect` through the function table, with its site.
    CallIndirect(SigId, Site),
    /// `i32.const` of a static vtable's address ([`Module::vtable_full`]).
    VTable(usize),
}

/// Where a call stands: its panic-frame source location, and whether the
/// IR marked it a tail call (`hd_tir::ir::Body::tail_calls`). Every pass
/// before the link's last step treats a marked call as any other; that
/// step makes one a `return_call` where nothing follows it and clears
/// every other mark, as LLVM's instruction selection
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
/// until a late step makes it a call (`lower_counts` of `selfhost/src/link/linker.hd`).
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
    /// When counts are named: why the count code written now stands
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
    /// place of its callee's stable path in `frame_paths`, its instruction and
    /// the call's anchor (`hd_tir::ir::Body::inlined`).
    pub inlined: Vec<(u32, u32, u32)>,
    pub frame_paths: Vec<String>,
    /// Its locals are shared already (`selfhost/src/emit/share.hd`): a dev
    /// unit shares its functions' locals as it is made, so a stored
    /// unit brings them shared and the link does not share them again.
    pub coalesced: bool,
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
    pub fn table_slot(&mut self, s: Sym) {
        let id = self.intern(s);
        self.push(Ins::TableSlot(id));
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

    /// The class of an address on this function's target
    /// ([`Val::pointer`]): the type of an address local or parameter.
    #[must_use]
    pub fn ptr(&self) -> Val {
        Val::pointer(self.target)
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
/// emission order.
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
    /// The static objects it named, by local number, which its
    /// `Ins::VTable` holds with [`LOCAL`] set: the merge makes each the
    /// module's.
    objects: Vec<Object>,
}

/// A static object a unit names and the module numbers. A unit holds no
/// copy of a vtable, as rustc's codegen units and wasm-ld's comdats do,
/// each of which emits one and lets the linker keep the first: it says
/// which it needs, and the merge builds each once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Object {
    /// The closure object of a capture-free code.
    Code(SymId),
    /// The vtable of a coercion to a trait value.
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

/// One instance's emission, apart from any module, as the emitter gives it
/// ([`wire`]): its local symbol view, its unit and its function.
pub(crate) struct Emitted {
    symbols: Symbols,
    unit: Unit,
    f: Func,
}

impl Emitted {
    /// The count shims it asks for, in order.
    pub(crate) fn shims(&self) -> impl Iterator<Item = ShimRequest> {
        self.unit.shim_queue.iter().map(|&(_, ask)| ask)
    }
}

/// A static data request of a unit, which the merge makes of the module
/// in order.
#[cfg_attr(feature = "testing", derive(Debug))]
enum Static {
    /// Bytes, at an alignment.
    Bytes(Vec<u8>, u32),
    /// The same, with an address word at each offset, still a unit's.
    Record(Vec<u8>, u32, Vec<(u32, DataAddr)>),
    /// [`Module::static_slot`].
    Slot(u32, u32),
    /// A binding's literal: the bytes and the pointer's offset.
    Literal(Vec<u8>, u32),
    /// Bytes of its own, which no other request shares, at an alignment.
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
    /// The instances of `@cold` functions: the linker makes each direct
    /// call of one a call through the function table
    /// (`annot.inline.cold`).
    pub cold_insts: BTreeSet<Hash128>,
    /// The instances of `@inline(.Never)` and `@cold` functions, whose
    /// calls the linker keeps (`annot.inline.never`).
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
    /// What the unit being made holds ([`Module::emit_unit`]).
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
    /// The recursive boundary types' codecs (`boundary::Named`, #1550).
    pub named_codecs: crate::boundary::Named,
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
    /// their roots' providers (`Roots` of `selfhost/src/emit/rt/program.hd`), and `rt:step_foreign`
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
            named_codecs: crate::boundary::Named::default(),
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

    /// Runs `emit` on a module of its own: it reads `facts`, numbers what it
    /// names in tables of its own ([`Symbols::unit`]) and keeps what it adds
    /// in its [`Unit`].
    /// Cost: one empty module.
    pub(crate) fn emit_unit(
        facts: &Arc<Facts>,
        emit: impl FnOnce(&mut Self) -> StageResult<Func>,
    ) -> StageResult<Emitted> {
        let mut unit = Self::new(&facts.runtime);
        unit.facts = Arc::clone(facts);
        unit.symbols = Symbols::unit();
        let f = emit(&mut unit)?;
        Ok(Emitted {
            symbols: unit.symbols,
            unit: unit.unit,
            f,
        })
    }
    /// Queues the count shim a merged unit asked for, unless another unit
    /// asked for it first.
    fn queue_shim(&mut self, (shape, request): (Hash128, ShimRequest)) {
        let (_, kind, _, by_value, key) = request;
        if self.shims.insert((shape, kind, by_value), key).is_none() {
            self.shim_queue.push(request);
        }
    }
    /// Instance `key`.
    #[must_use]
    pub(crate) fn inst(&self, key: Hash128) -> Option<hd_base::InstId> {
        self.facts.inst_of.get(&key).copied()
    }
    /// The facts the units read, shared ([`Module::emit_unit`]).
    #[must_use]
    pub(crate) fn shared_facts(&self) -> Arc<Facts> {
        Arc::clone(&self.facts)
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

    /// Names static data address `at` for development tools.
    pub fn label_static(&mut self, at: DataAddr, label: &str) {
        if self.track_origins && at.data.0 & LOCAL != 0 && self.symbols.is_local() {
            self.unit.labels.push((at, label.to_owned()));
        } else if self.track_origins {
            self.static_labels
                .insert(at, crate::StaticData::Named(label.to_owned()));
        }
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
    /// makes it the module's.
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

    /// A vtable index whose table [`ReservedVtable::fill`] supplies later,
    /// for a table whose own slots refer to it.
    pub fn vtable_reserve(&mut self) -> ReservedVtable {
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
