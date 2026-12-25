//! What a link settles before the linker makes its module: the facts its
//! instances' emission reads ([`Facts`]), the program's static vtables and
//! the slots of its bindings. The linker
//! is `selfhost/src/link` (`crates/hd_wasm/DESIGN.md` §23.45), and
//! [`request`] writes what it is asked.

// Keep Facts' instance index private while its child audits every field.
#[path = "units.rs"]
pub(super) mod units;

use hd_base::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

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

/// The functions that the module's vtables and its entry name, one number a
/// symbol.
#[derive(Clone, Debug, Default)]
pub struct Symbols {
    names: Vec<Sym>,
    ids: hd_base::HashMap<Sym, SymId>,
}

impl Symbols {
    pub fn intern(&mut self, symbol: Sym) -> SymId {
        if let Some(&id) = self.ids.get(&symbol) {
            return id;
        }
        // ruled out: a table holds under 2^32 entries, as Wasm index spaces do.
        let id = SymId(u32::try_from(self.names.len()).unwrap_or(u32::MAX));
        self.names.push(symbol.clone());
        self.ids.insert(symbol, id);
        id
    }
    #[must_use]
    pub fn get(&self, id: SymId) -> &Sym {
        &self.names[id.0 as usize]
    }
}

/// The bit of a top-level binding literal's address until the link places
/// it: the bits below number it. Static data stays below this bit, as
/// `selfhost/src/link/data.hd` checks.
pub(crate) const PENDING: u32 = 1 << 30;

/// A static data symbol: a binding's slot ([`Module::static_slot`]), numbered
/// in the order it was made.
/// Code names an address in it as the symbol and an offset ([`DataAddr`]),
/// which only the data's layout at encoding fixes
/// (`selfhost/src/link/data.hd`), as an object file's data symbol
/// stays one until wasm-ld resolves its `R_WASM_MEMORY_ADDR_*`
/// relocations.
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

impl std::ops::Add<u32> for DataAddr {
    type Output = Self;
    fn add(self, by: u32) -> Self {
        Self {
            offset: self.offset.wrapping_add(by),
            ..self
        }
    }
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
            slots: Vec::new(),
            vtables: Vec::default(),
            vtable_at: hd_base::HashMap::default(),
            #[cfg(feature = "testing")]
            vtable_compares: Default::default(),
            reserved_vtables: hd_base::HashSet::default(),
            handle_vtables: hd_base::HashMap::default(),
            dyn_vtables: hd_base::HashMap::default(),
            named_codecs: crate::boundary::Named::default(),
            const_inits: BTreeMap::default(),
            step_keys: None,
            shims: hd_base::HashMap::default(),
            shim_queue: Vec::new(),
            static_labels: hd_base::HashMap::default(),
            storage_names: hd_base::HashMap::default(),
        }
    }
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
        if let Some(&key) = self.shims.get(&(shape, kind, by_value)) {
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
        self.shims.insert((shape, kind, by_value), key);
        self.shim_queue.push(request);
        key
    }

    /// An empty module that reads `facts`, for what must not reach the link's.
    pub(crate) fn beside(facts: &Arc<Facts>) -> Self {
        let mut m = Self::new(&facts.runtime);
        m.facts = Arc::clone(facts);
        m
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
    /// Records the C table of a C-bound root interface.
    pub(crate) fn add_c_table(&mut self, table: hd_host_abi::c::Table) {
        // ruled out: `rt::c_vtable` records a trait's table once per
        // provider key, from the trait's own declaration.
        debug_assert!(
            self.c_tables
                .get(&table.module)
                .is_none_or(|known| *known == table),
            "two C tables for one module"
        );
        self.c_tables.entry(table.module.clone()).or_insert(table);
    }

    /// Names static data address `at` for development tools.
    pub fn label_static(&mut self, at: DataAddr, label: &str) {
        if self.track_origins {
            self.static_labels
                .insert(at, crate::StaticData::Named(label.to_owned()));
        }
    }

    /// The address of `size` new zero bytes of static data, aligned to
    /// `align`, which no other use shares: a slot the program writes.
    pub fn static_slot(&mut self, size: u32, align: u32) -> DataAddr {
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

    /// The number of a static vtable whose slots are `slots`' table
    /// indices, then the addresses of the vtables `parents`, then the drive
    /// slots `drives` (§23.39), an address each.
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
