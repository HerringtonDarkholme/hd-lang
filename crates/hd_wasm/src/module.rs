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

use hd_base::{Hash128, SliceSort as _, WasmTarget};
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

    /// The bindings a later input can refer to, then those in Wasm globals,
    /// each by path hash and in order.
    pub(crate) fn bindings(&self) -> [Vec<Hash128>; 2] {
        [&self.places, &self.stored].map(|of| {
            let mut all: Vec<Hash128> = of.iter().copied().collect();
            all.sort_stable();
            all
        })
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
    /// By the key of each init, the inits whose bindings' constants it
    /// stores first ([`crate::starts`]).
    pub starts: BTreeMap<Hash128, Vec<hd_base::InstId>>,
    /// Whether an init runs again, as a test program's does before each
    /// test: a written list's values are then copied back from a pristine
    /// copy each time it runs.
    pub reruns: bool,
    /// For a REPL session's build, the bindings that its earlier modules
    /// hold ([`Session::bindings`]).
    pub held: Option<[Vec<Hash128>; 2]>,
    /// Initialized session interfaces can receive callers from later modules.
    pub open_world: bool,
    /// The std runtime every linked program provides to its helpers.
    pub runtime: crate::Runtime,
    /// Each instance by its key, for a caller to read how its callee takes
    /// its parameters (`crates/hd_wasm/DESIGN.md` §23.25). Emission reads
    /// it through [`Module::inst`], which records the read.
    inst_of: hd_base::HashMap<Hash128, hd_base::InstId>,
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
    /// Each count shim emission asked for (`emit::shims`), by shape and
    /// kind: its key. Types of one shape share it; each is queued once, the
    /// first type of its shape, so the drain ends.
    pub shims: hd_base::HashMap<(Hash128, Shim, bool), Hash128>,
    pub shim_queue: Vec<ShimRequest>,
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
                starts: BTreeMap::default(),
                reruns: Default::default(),
                held: None,
                open_world: Default::default(),
                runtime: *runtime,
                inst_of: hd_base::HashMap::default(),
                gates: Gates::default(),
                cycle_insts: BTreeSet::default(),
                rt_insts: BTreeSet::default(),
                cold_insts: BTreeSet::default(),
                never_insts: BTreeSet::default(),
                threads: false,
            }),
            shims: hd_base::HashMap::default(),
            shim_queue: Vec::new(),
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
    /// The facts the units read, shared ([`Module::emit_unit`]).
    #[must_use]
    pub(crate) fn shared_facts(&self) -> Arc<Facts> {
        Arc::clone(&self.facts)
    }
}
