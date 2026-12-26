//! What a link settles before the linker makes its module: the facts its
//! instances' emission reads ([`Facts`]), the program's static vtables and
//! the slots of its bindings. The linker
//! is `selfhost/src/link` (`crates/hd_wasm/DESIGN.md` §23.45), and
//! [`request`] writes what it is asked.

// Keep Facts' instance index private while its child audits every field.
#[path = "units.rs"]
pub(super) mod units;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hd_base::{Hash128, WasmTarget};
use hd_opt::steps::Gates;
use hd_types::Ty;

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
pub(crate) const HEADER: u32 = 8;
/// The descriptor word's bit that marks an object of a cycle-capable type,
/// set at its allocation: only such objects take part in cycle collection
/// (§23.28).
pub(crate) const CYCLIC: u32 = 1 << 31;
/// The descriptor word's bit that marks an object in the collector's
/// candidate buffer, which `std.rt.cycle` sets and clears.
pub(crate) const BUFFERED: u32 = 1 << 30;
/// First bit of the constant allocator class in the descriptor word.
pub(crate) const CLASS_SHIFT: u32 = 25;
/// Five descriptor bits carry a constant allocator class (zero is unknown).
pub(crate) const CLASS_MASK: u32 = 31 << CLASS_SHIFT;
/// First of the three descriptor bits that `std.rt.cycle` owns: an
/// object's color (two bits) and its frame mark (§23.28). The backend
/// writes them 0, black and no frame, with the rest of the word.
pub(crate) const COLLECTOR_SHIFT: u32 = 22;
/// First of the six descriptor bits that hold an object's borrow state
/// (`docs/compiler/ownership.md#pointer-loans-model-a`, model A): bits 16 to 20 count its
/// shared loans and bit 21 marks an exclusive one. Every object starts
/// with no loan, a state of 0.
pub(crate) const LOAN_SHIFT: u32 = 16;
/// One shared loan, the unit of the shared count.
pub(crate) const LOAN_SHARED: u32 = 1 << LOAN_SHIFT;
/// The descriptor bit of an exclusive loan.
pub(crate) const LOAN_EXCL: u32 = 1 << 21;
/// The whole borrow state: the shared count and the exclusive bit. A write
/// through a `*T` needs all of it clear; a read only [`LOAN_EXCL`].
pub(crate) const LOAN_STATE: u32 = (1 << COLLECTOR_SHIFT) - LOAN_SHARED;
/// The descriptor's release glue: its table slot plus one, zero for none,
/// below the borrow state.
pub(crate) const GLUE: u32 = LOAN_SHARED - 1;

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
pub(crate) struct DataId(pub u32);

impl DataId {
    /// The symbol of absolute addresses, at address 0, which no layout
    /// moves, as ELF's `SHN_ABS`: [`EMPTY`], whose bytes are never read.
    pub(crate) const ABS: Self = Self(PENDING - 1);
}

/// A static address: data symbol `data` plus `offset` bytes, which wraps
/// as an `i32` does: LLVM's `GlobalValue` plus an offset, a relocation and
/// its addend. Address arithmetic folds the offset and keeps the symbol
/// (`crate::opt::constant::evaluate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct DataAddr {
    pub data: DataId,
    pub offset: u32,
}

impl DataAddr {
    /// The address at the start of `data`.
    #[must_use]
    pub(crate) const fn of(data: DataId) -> Self {
        Self { data, offset: 0 }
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

/// A scalar value class (rustc's `Primitive`). An address is an `i32` on
/// Wasm32 and an `i64` on Wasm64.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Val {
    I32,
    I64,
    F32,
    F64,
    /// A Wasm `v128`: up to 16 bytes of a `std.simd` vector's lanes.
    V128,
}

/// Which count a shim, the retain or the release of a value of one type,
/// states (`selfhost/src/layout/shims.hd`, `selfhost/src/emit/count.hd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Shim {
    Retain,
    Release,
    /// The release of a value in a cell, under the drop slots after it
    /// (`selfhost/src/own/elaborate.hd`).
    CellDrop,
}

/// Which of a value's counted parts a shim counts. A function value's
/// input whose `Drop` ownership the callee takes splits them: the thin
/// counted references, lent (`Thin`), and every other part, hooks included,
/// transferred (`Rest`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Portion {
    #[default]
    All,
    Thin,
    Rest,
}

/// An explicit storage address. A binding keeps its original cell when a
/// later input first takes a reference to it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Address {
    Static(DataAddr),
    Binding(Hash128),
}

/// What the modules of a REPL session define, for a later one to import.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// The linker's own form of it (`pkg.link.session.Session`); empty before
    /// the first module.
    form: Vec<u8>,
    /// The bindings a later input can refer to.
    places: hd_base::HashSet<Hash128>,
    /// The bindings an earlier input gave Wasm globals, which keep the
    /// values it stored.
    stored: hd_base::HashSet<Hash128>,
    inputs: BTreeSet<u32>,
    initialized: BTreeSet<Hash128>,
}

impl Session {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.form.is_empty()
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
        self.places.contains(&key)
    }

    pub(crate) const fn stored_bindings(&self) -> &hd_base::HashSet<Hash128> {
        &self.stored
    }
}

/// A count shim that emission asks for (`ShimRequest` of
/// `selfhost/src/emit/unit.hd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShimRequest {
    /// The type whose values it counts.
    pub ty: hd_types::Ty,
    pub kind: Shim,
    pub portion: Portion,
    /// Whether it takes its value by value.
    pub by_value: bool,
    /// Whether it runs a `Drop` hook, so that releasing nothing counted is
    /// not doing nothing.
    pub hooked: bool,
    /// Its function's key.
    pub key: Hash128,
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

/// A constant-initialized binding of a type made of several values
/// (`module.init.constant`), which its module cycle's first init stores
/// ([`Facts::init_values`]).
#[derive(Clone, Debug)]
pub(crate) struct InitValue {
    /// The binding's path hash.
    pub binding: Hash128,
    /// Its type.
    pub ty: hd_types::Ty,
    /// Its value ([`hd_tir::Body::constants`]).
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
pub(crate) struct Facts {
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
    /// words ([`hd_tir::Body::constants`]).
    pub init_values: BTreeMap<Hash128, Vec<InitValue>>,
    /// Initialized session interfaces can receive callers from later modules.
    pub open_world: bool,
    /// The std runtime every linked program provides to its helpers.
    pub runtime: crate::Runtime,
    /// Each instance by its key, for a caller to read how its callee takes
    /// its parameters (`crates/hd_wasm/DESIGN.md` §23.25). Emission reads
    /// it through [`Module::inst`], which records the read.
    inst_of: hd_base::HashMap<Hash128, hd_base::InstId>,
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
}

/// The module under construction.
pub(crate) struct Module {
    /// What the link prepares before emission and emission only reads,
    /// shared by every unit's emission ([`Facts`]).
    facts: Arc<Facts>,
    /// The static slots of the top-level bindings, the module's first data
    /// symbols by [`DataId`]: each one's size and alignment.
    pub(crate) slots: Vec<(u32, u32)>,
    /// The constant-initialized top-level bindings in Wasm globals
    /// (`module.init.constant`), by path hash: the global's type, the bits
    /// it starts with, as no init stores it, and whether a checked build's
    /// teardown gives it back that value for a test's re-init: not a
    /// runtime binding, which the audit after the teardown reads and
    /// whose init no re-init runs again.
    pub const_inits: ConstInits,
    /// Each count shim emission asked for (`emit::shims`), by shape and
    /// kind: its key. Types of one shape share it; each is queued once, the
    /// first type of its shape, so the drain ends.
    pub shims: hd_base::HashMap<(Hash128, Shim, bool), Hash128>,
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
    pub(crate) fn new(runtime: &crate::Runtime) -> Self {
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
                runtime: *runtime,
                inst_of: hd_base::HashMap::default(),
                addressed: hd_base::HashMap::default(),
                objects: hd_base::HashSet::default(),
                binding_slots: hd_base::HashMap::default(),
                gates: Gates::default(),
                cycle_insts: BTreeSet::default(),
                rt_insts: BTreeSet::default(),
                cold_insts: BTreeSet::default(),
                never_insts: BTreeSet::default(),
                threads: false,
            }),
            slots: Vec::new(),
            const_inits: BTreeMap::default(),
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
    pub(crate) fn index_instance(&mut self, key: Hash128, id: hd_base::InstId) {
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
    pub(crate) fn facts_mut(&mut self) -> &mut Facts {
        Arc::make_mut(&mut self.facts)
    }

    /// Queues the count shim a merged unit asked for, unless another unit
    /// asked for it first.
    fn queue_shim(&mut self, (shape, request): (Hash128, ShimRequest)) {
        let ShimRequest {
            kind,
            by_value,
            key,
            ..
        } = request;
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
    /// Names static data address `at` for development tools.
    pub(crate) fn label_static(&mut self, at: DataAddr, label: &str) {
        if self.track_origins {
            self.static_labels
                .insert(at, crate::StaticData::Named(label.to_owned()));
        }
    }

    /// The address of `size` new zero bytes of static data, aligned to
    /// `align`, which no other use shares: a slot the program writes.
    pub(crate) fn static_slot(&mut self, size: u32, align: u32) -> DataAddr {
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
}

/// [`Module::const_inits`]: per binding's path hash, its global's type,
/// the bits it starts with, and whether the teardown gives them back.
pub(crate) type ConstInits = BTreeMap<Hash128, (Val, u64, bool)>;
