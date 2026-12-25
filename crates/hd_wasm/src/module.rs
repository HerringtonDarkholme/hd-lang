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
use crate::static_data::DataRank;
use hd_base::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock, RwLock};

use crate::Reads as _;
use hd_base::{Hash128, NotImplemented, Stage, StageResult, WasmTarget};
use hd_opt::steps::Gates;
use hd_opt::steps::{
    Input::Flag,
    phases::{Phase, Segment},
};
use hd_types::Ty;
use wasm_encoder::{
    CodeSection, ConstExpr, DataSection, ElementSection, Elements, EntityType, ExportKind,
    ExportSection, FunctionSection, GlobalSection, GlobalType, ImportSection,
    Instruction as WasmInstruction, MemorySection, MemoryType, NameMap, NameSection, RefType,
    TableSection, TableType, TypeSection, ValType,
};

use crate::rt::Helper;

pub(crate) mod wire;

mod fold;
mod memo;
mod object;
mod objects;
pub(crate) mod request;

/// The exchange buffer `hd.x`, the host contract's memory
/// (`crates/hd_run_wasmtime/DESIGN.md` §17.3).
pub const BUF: u32 = 1;

/// The heap memory (`crates/hd_wasm/DESIGN.md` §23.2).
pub const HEAP: u32 = 0;

/// The shared frame region: 8 MiB (#2396), Rust's main-thread stack, over
/// seventy times the measured 114,480-byte peak of the wide dev frame case.
/// Its pages cost nothing until a frame touches them.
pub const STACK_PAGES: u32 = 128;

/// The first address of static data: addresses below it are never used,
/// so 0 stays null.
pub const STATIC_BASE: u32 = 16;

/// The address of the one empty string (§23.7): every string of no bytes
/// is this view, whose bytes are never read.
pub const EMPTY: u32 = STATIC_BASE;

/// A shared heap, the import of a program that starts threads
/// (`module.rt.thread.heap`): one page at first, the host's. A shared
/// memory must declare its maximum, and an engine refuses to compile a
/// module whose maximum passes its own limit. So the maximum is the most
/// every engine hd runs on allows: 65,536 pages on Wasm32
/// (`module.rt.memory.pages.wasm32`), and 262,144 pages (16 GiB) on Wasm64.
/// That is the limit of V8 and of Firefox's engine for a 64-bit memory, a host's
/// lower limit by `module.rt.memory.pages.wasm64`. A shared memory cannot
/// move, so its host reserves what it allows up front and may allow less
/// (Wasmtime: its memory reservation, 4 GiB by default).
const fn shared_heap(target: WasmTarget) -> MemoryType {
    MemoryType {
        minimum: 1,
        maximum: Some(shared_heap_pages(target)),
        memory64: target.memory64(),
        shared: true,
        page_size_log2: None,
    }
}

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

/// The custom section, with no bytes, of a Wasm64 module that imports its
/// shared heap: a JavaScript host must make the heap a 64-bit memory before
/// it instantiates the module, and the JS API shows no import's type.
pub const MEMORY64_SECTION: &str = "hd.memory64";

/// The word below static data that the first instance on a shared heap
/// sets (`heap_start`).
const HEAP_READY: u32 = 8;

/// The start function of a program on a shared heap: the first instance to
/// run it (the word at [`HEAP_READY`] was 0) grows the heap to `pages` and
/// copies the passive segments of `ranges` to their addresses; a thread's
/// instance finds the word set and leaves the heap alone. Addresses and
/// the page delta are `target`'s address class (a memory64 heap indexes
/// with an `i64`); a segment's offset and length stay `i32`. Cost: one
/// atomic step per instance, and one `memory.init` per segment once.
fn heap_start(
    ranges: &[std::ops::Range<usize>],
    pages: u32,
    target: WasmTarget,
) -> wasm_encoder::Function {
    use wasm_encoder::{Instruction as I, MemArg};
    let word = MemArg {
        offset: 0,
        align: 2,
        memory_index: HEAP,
    };
    let addr = |v: u32| match target {
        WasmTarget::Wasm32 => I::I32Const(v.cast_signed()),
        WasmTarget::Wasm64 => I::I64Const(i64::from(v)),
    };
    let mut f = wasm_encoder::Function::new([]);
    f.instruction(&addr(HEAP_READY))
        .instruction(&I::I32Const(0))
        .instruction(&I::I32Const(1))
        .instruction(&I::I32AtomicRmwCmpxchg(word))
        .instruction(&I::I32Eqz)
        .instruction(&I::If(wasm_encoder::BlockType::Empty));
    if pages > 1 {
        f.instruction(&addr(pages - 1))
            .instruction(&I::MemoryGrow(HEAP))
            .instruction(&I::Drop);
    }
    for (segment, range) in (0..).zip(ranges.iter().filter(|r| !r.is_empty())) {
        // ruled out: static data fits the 32-bit heap (`Module::static_end`).
        let fits = |n: usize| crate::emit::required(u32::try_from(n).ok(), "static data fits");
        let (at, len) = (fits(range.start) + STATIC_BASE, fits(range.len()));
        f.instruction(&addr(at))
            .instruction(&I::I32Const(0))
            .instruction(&I::I32Const(len.cast_signed()))
            .instruction(&I::MemoryInit {
                mem: HEAP,
                data_index: segment,
            });
    }
    f.instruction(&I::End).instruction(&I::End);
    f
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
/// The glue field's top bit: the field is no table slot but an
/// owned-address mask, one bit per payload word below this bit that holds
/// a known payload start or null (`rt::drop_mask`, §23.43). Only a link
/// whose glues all take slots below it gives masks (`Module::mask_glues`).
pub const MASKED: u32 = (GLUE >> 1) + 1;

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

/// One shared name/signature arena for a module and its function builders.
/// Interning takes its lock. Once the link freezes it ([`Symbols::freeze`]),
/// a read of an entry made before then takes no lock, so the link cleans
/// functions up on several threads (#2383); a later entry is read under
/// the lock.
#[derive(Clone, Debug, Default)]
pub struct Symbols(Arc<Shared>);
#[derive(Debug, Default)]
struct Shared {
    live: RwLock<SymbolData>,
    /// The tables as they stood when the link froze them.
    frozen: OnceLock<SymbolData>,
    /// A local view's module table, which it reads through: the module's
    /// own, for a unit the merge emits again in order. The view's own
    /// entries take ids with [`LOCAL`] set.
    base: Option<Symbols>,
    /// A unit's own tables ([`Symbols::unit`]): every entry its emission
    /// names, with [`LOCAL`] set, and no base.
    unit: bool,
}

/// The bit of a local view's own ids ([`Symbols::local`]): one instance's
/// emission numbers what it adds apart from the module, and the link
/// renumbers it ([`Symbols::absorb`]).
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
/// ([`crate::static_data::lay_out`]), as an object file's data symbol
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

/// What [`Symbols::absorb`] gave a local view's entries: the module ids
/// of its symbols, globals and signatures, by local index; and the
/// module's data symbol of each of the unit's ([`Module::place_statics`]).
#[derive(Default)]
pub(crate) struct Remap {
    syms: Vec<SymId>,
    globals: Vec<GlobalId>,
    signatures: Vec<SigId>,
    /// Each static request's module data symbol, by its local number.
    data: Vec<DataId>,
    /// Each static object the unit names, by its local number: the
    /// module's vtable ([`Unit::objects`]).
    vtables: Vec<usize>,
}
/// Id `id`, whose bits are `bits`: the module's own, or `table`'s entry.
fn remapped<T: Copy>(table: &[T], bits: u32, id: T) -> T {
    if bits & LOCAL == 0 {
        id
    } else {
        table[(bits & !LOCAL) as usize]
    }
}
impl Remap {
    fn is_empty(&self) -> bool {
        self.syms.is_empty()
            && self.globals.is_empty()
            && self.signatures.is_empty()
            && self.data.is_empty()
            && self.vtables.is_empty()
    }
    /// Static address `at`, the module's own or at the same offset in the
    /// module's copy of a unit's request.
    fn addr(&self, at: DataAddr) -> DataAddr {
        DataAddr {
            data: remapped(&self.data, at.data.0, at.data),
            ..at
        }
    }
    fn sym(&self, id: SymId) -> SymId {
        remapped(&self.syms, id.0, id)
    }
    /// Renumbers `ins` into the module's ids.
    fn ins(&self, ins: &mut Ins) {
        match ins {
            Ins::Call(s, _)
            | Ins::TableSlot(s)
            | Ins::Glue(s)
            | Ins::DrainGlue(s)
            | Ins::Descriptor(s, _) => *s = self.sym(*s),
            Ins::Count(c, _) => c.to = self.sym(c.to),
            Ins::GlobalGet(g) | Ins::GlobalSet(g) => *g = remapped(&self.globals, g.0, *g),
            Ins::CallIndirect(sig, _) => *sig = remapped(&self.signatures, sig.0, *sig),
            Ins::Static(at) => *at = self.addr(*at),
            Ins::Static64(words) => *words = words.map(|at| self.addr(at)),
            Ins::VTable(k) if *k & LOCAL as usize != 0 => {
                *k = self.vtables[*k & !(LOCAL as usize)];
            }
            Ins::Op(_) | Ins::VTable(_) | Ins::LoadAll | Ins::SpillBase => {}
        }
    }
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

/// An entry of [`Symbols`]: in the frozen tables, or read under the lock.
pub struct Entry<'a, T> {
    at: At<'a, T>,
}
enum At<'a, T> {
    Frozen(&'a T),
    Live(
        std::sync::RwLockReadGuard<'a, SymbolData>,
        for<'d> fn(&'d SymbolData) -> &'d [T],
        usize,
    ),
}
impl<T> std::ops::Deref for Entry<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match &self.at {
            At::Frozen(entry) => entry,
            At::Live(data, of, i) => &of(data)[*i],
        }
    }
}

#[cfg(feature = "testing")]
thread_local! {
    static SYMBOL_READS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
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
    /// Entry `id` of the table `of` picks: in a local view, the base's or
    /// the view's own by its [`LOCAL`] bit; else the frozen one's when it
    /// was made before the freeze, else the live one's under the lock.
    fn entry<T>(&self, id: u32, of: for<'d> fn(&'d SymbolData) -> &'d [T]) -> Entry<'_, T> {
        if self.0.unit || self.0.base.is_some() {
            if let Some(base) = self.0.base.as_ref().filter(|_| id & LOCAL == 0) {
                return base.entry(id, of);
            }
            // ruled out: a unit's tables number every id its emission
            // names, so each has LOCAL set.
            debug_assert!(id & LOCAL != 0, "a unit names a module id");
            return Entry {
                at: At::Live(self.live(), of, (id & !LOCAL) as usize),
            };
        }
        let i = id as usize;
        let frozen = self.0.frozen.get().and_then(|f| of(f).get(i));
        Entry {
            at: match frozen {
                Some(entry) => At::Frozen(entry),
                None => At::Live(self.live(), of, i),
            },
        }
    }
    /// [`LOCAL`] in a local view, else nothing.
    fn local_bit(&self) -> u32 {
        if self.is_local() { LOCAL } else { 0 }
    }
    /// What `look` finds in the tables: the frozen copy's, when there is
    /// one, as a local view's base is frozen whole or not at all.
    fn lookup<R>(&self, look: impl FnOnce(&SymbolData) -> R) -> R {
        match self.0.frozen.get() {
            Some(data) => look(data),
            None => look(&self.live()),
        }
    }
    /// A local view of `base` for one instance's emission against the
    /// module, in order: it reads `base`, which stays as it is while the
    /// view lives, and numbers what it adds with [`LOCAL`] set, in
    /// first-use order. Cost: one empty table.
    #[must_use]
    pub(crate) fn local(base: &Self) -> Self {
        Self(Arc::new(Shared {
            base: Some(base.clone()),
            ..Shared::default()
        }))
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
        self.0.unit || self.0.base.is_some()
    }
    /// Interns local view `local`'s globals and signatures into this table
    /// in their first-use order, as the emission would have interned them
    /// here: an entry the module has keeps its id, and the others are added
    /// in the order the emission first named them. Its names, in that order
    /// too, are the caller's to intern, which builds the unit's vtables
    /// among them ([`Module::merge`]).
    /// Cost: one intern per entry the view holds.
    fn absorb(&self, local: &Self) -> (Vec<Sym>, Remap) {
        let added = std::mem::take(&mut *local.live_mut());
        let remap = Remap {
            data: Vec::new(),
            vtables: Vec::new(),
            syms: Vec::with_capacity(added.names.len()),
            globals: added
                .globals
                .into_iter()
                .map(|g| self.intern_global(g))
                .collect(),
            signatures: added
                .signatures
                .into_iter()
                .map(|(p, r)| self.intern_signature(p, r))
                .collect(),
        };
        (added.names, remap)
    }
    /// Copies the tables as they stand, so reads of their entries take no
    /// lock. Cost: one copy of the tables, once per module.
    pub fn freeze(&self) {
        let data = self.live().clone();
        let _ = self.0.frozen.set(data);
    }
    #[must_use]
    pub fn intern_global(&self, global: Global) -> GlobalId {
        if let Some(id) = self
            .0
            .base
            .as_ref()
            .and_then(|b| b.lookup(|d| d.global_ids.get(&global).copied()))
        {
            return id;
        }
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
    pub fn global(&self, id: GlobalId) -> Global {
        *self.entry(id.0, |d| &d.globals)
    }
    #[must_use]
    #[cfg_attr(
        feature = "testing",
        expect(
            clippy::len_without_is_empty,
            reason = "no caller asks whether it is empty"
        )
    )]
    pub fn len(&self) -> usize {
        self.live().names.len()
    }
    #[must_use]
    pub fn intern(&self, symbol: Sym) -> SymId {
        if let Some(id) = self
            .0
            .base
            .as_ref()
            .and_then(|b| b.lookup(|d| d.ids.get(&symbol).copied()))
        {
            return id;
        }
        let mut data = self.live_mut();
        if let Some(&id) = data.ids.get(&symbol) {
            return id;
        }
        let id = SymId(next_index(data.names.len(), self.local_bit()));
        data.names.push(symbol.clone());
        data.ids.insert(symbol, id);
        id
    }
    /// The id of `symbol` when the table has it, interning nothing.
    pub(crate) fn find(&self, symbol: &Sym) -> Option<SymId> {
        #[cfg(feature = "testing")]
        hd_base::work::tally(&SYMBOL_READS, 1);
        self.live().ids.get(symbol).copied()
    }
    #[must_use]
    pub fn get(&self, id: SymId) -> Entry<'_, Sym> {
        #[cfg(feature = "testing")]
        hd_base::work::tally(&SYMBOL_READS, 1);
        self.entry(id.0, |d| &d.names)
    }
    #[must_use]
    pub fn cmp(&self, a: SymId, b: SymId) -> std::cmp::Ordering {
        let data = self.live();
        data.names[a.idx()].cmp(&data.names[b.idx()])
    }
    #[must_use]
    pub fn intern_signature(&self, params: Vec<Val>, results: Vec<Val>) -> SigId {
        let signature = (params, results);
        if let Some(id) = self
            .0
            .base
            .as_ref()
            .and_then(|b| b.lookup(|d| d.signature_ids.get(&signature).copied()))
        {
            return id;
        }
        let mut data = self.live_mut();
        if let Some(&id) = data.signature_ids.get(&signature) {
            return id;
        }
        let id = SigId(next_index(data.signatures.len(), self.local_bit()));
        data.signatures.push(signature.clone());
        data.signature_ids.insert(signature, id);
        id
    }
    #[must_use]
    pub fn signature(&self, id: SigId) -> Entry<'_, (Vec<Val>, Vec<Val>)> {
        self.entry(id.0, |d| &d.signatures)
    }

    /// Actual emitted signatures take precedence after wide lowering. A
    /// newly referenced helper still has its declared logical signature.
    #[must_use]
    pub fn call_arities(&self, functions: &[Option<Func>]) -> crate::opt::Arity {
        self.live()
            .names
            .iter()
            .enumerate()
            .map(|(index, symbol)| {
                functions
                    .get(index)
                    .and_then(Option::as_ref)
                    .map(|function| (function.params.len(), function.results.len()))
                    .or_else(|| match symbol {
                        Sym::Helper(helper) => Some(crate::rt::arity(helper)),
                        Sym::Import(import) => Some((import.params.len(), import.results.len())),
                        // A shim takes its value's values and gives nothing,
                        // known before the drain defines it.
                        Sym::Shim(_, _, width, _) => Some((*width as usize, 0)),
                        // The cell's payload address; defined when named.
                        Sym::CellDrop(_) => Some((1, 0)),
                        Sym::Inst(_) | Sym::Part(..) => None,
                    })
            })
            .collect()
    }
}

/// Membership in a reachability walk, one bit per symbol.
#[derive(Default)]
pub struct Reached(Vec<u64>);
impl Reached {
    pub fn insert(&mut self, id: SymId) -> bool {
        let word = id.idx() / 64;
        self.0.resize(self.0.len().max(word + 1), 0);
        let mask = 1 << (id.0 % 64);
        let fresh = self.0[word] & mask == 0;
        self.0[word] |= mask;
        fresh
    }
    #[must_use]
    pub fn contains(&self, id: SymId) -> bool {
        self.0
            .get(id.idx() / 64)
            .is_some_and(|w| w & (1 << (id.0 % 64)) != 0)
    }
    pub fn iter(&self) -> impl Iterator<Item = SymId> + '_ {
        self.0.iter().enumerate().flat_map(|(word, &bits)| {
            let mut bits = bits;
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let bit = bits.trailing_zeros();
                bits &= bits - 1;
                Some(SymId(u32::try_from(word * 64).expect("symbols") + bit))
            })
        })
    }
}

/// Dense optional numbering, preserving the semantic order chosen by linking.
#[derive(Default)]
pub struct Numbers(Vec<Option<u32>>);
impl Numbers {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    pub fn insert(&mut self, id: SymId, number: u32) {
        self.0.resize(self.0.len().max(id.idx() + 1), None);
        self.0[id.idx()] = Some(number);
    }
    fn get(&self, id: SymId) -> Option<&u32> {
        self.0.get(id.idx())?.as_ref()
    }
}
impl std::ops::Index<&SymId> for Numbers {
    type Output = u32;
    fn index(&self, id: &SymId) -> &u32 {
        self.get(*id).expect("numbered symbol")
    }
}

/// One thing a body holds that the link's reachability reads
/// ([`held`]).
#[cfg(debug_assertions)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Held {
    Function(SymId),
    VTable(usize),
    Global(GlobalId),
    Data(DataAddr),
}

/// Everything `f` holds that reachability reads: the functions and
/// vtables its body names, its globals, and its static data, in the body
/// or beside it ([`Func::data_refs`], [`Func::statics`]).
#[cfg(debug_assertions)]
fn held(f: &Func) -> BTreeSet<Held> {
    let mut out: BTreeSet<Held> = (f.data_refs.iter().chain(f.statics.iter().flatten()))
        .map(|at| Held::Data(*at))
        .collect();
    for &ins in &f.body {
        match ins {
            Ins::Static(at) => {
                out.insert(Held::Data(at));
            }
            Ins::Static64(words) => out.extend(words.map(Held::Data)),
            Ins::GlobalGet(g) | Ins::GlobalSet(g) => {
                out.insert(Held::Global(g));
            }
            _ => match Func::edge(ins) {
                Some(Edge::Function(s)) => {
                    out.insert(Held::Function(s));
                }
                Some(Edge::VTable(k)) => {
                    out.insert(Held::VTable(k));
                }
                None => {}
            },
        }
    }
    out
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

impl Global {
    /// The global's value class on `target`: an address global's is the
    /// address class ([`Val::pointer`]), a counter's or a flag's `i32`.
    pub(crate) const fn val(&self, target: hd_base::WasmTarget) -> Val {
        match self {
            Global::HeapFloor
            | Global::HeapTop
            | Global::HeapEnd
            | Global::Stack
            | Global::StackLimit
            | Global::SessionData
            | Global::Binding(_)
            | Global::IdleHook
            | Global::Root
            | Global::WakeTab
            | Global::NodeTab
            | Global::BlockingWakes
            | Global::Waker
            | Global::ReleaseHead
            | Global::LoanResult
            | Global::StepRoots => Val::pointer(target),
            Global::Forbid
            | Global::HashSeedReady
            | Global::PathDialect
            | Global::HeldLocks
            | Global::Aband
            | Global::AbSeen
            | Global::Rewake
            | Global::Owner
            | Global::WakeCap
            | Global::NodeCap
            | Global::NodeLen
            | Global::NodeFree
            | Global::WakeBit
            | Global::AllPolls
            | Global::Releasing
            | Global::Tracing => Val::I32,
            Global::HashSeed | Global::MapSeedCounter => Val::I64,
            Global::Storage(_, _, v) => *v,
        }
    }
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

/// A leaf's code as its callers copy it, with the static data it names
/// ([`Module::inline_leaves`]).
type Leaf = (Vec<Ins>, Vec<DataAddr>, Option<BTreeSet<DataAddr>>);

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
    /// The rank of the package its code comes from, which ranks the data
    /// the link makes for it ([`crate::static_data::DataRank`]).
    pub data_rank: DataRank,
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
    #[must_use]
    pub fn signature(&self, id: SigId) -> Entry<'_, (Vec<Val>, Vec<Val>)> {
        self.symbols.signature(id)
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
    /// Moves this function, emitted against a local view of `symbols`,
    /// into `symbols`' ids and the module's static addresses. Cost: one
    /// pass over the body when the unit added any entry.
    fn remap(&mut self, remap: &Remap, symbols: &Symbols) {
        self.symbols = symbols.clone();
        if !remap.is_empty() {
            self.body.iter_mut().for_each(|ins| remap.ins(ins));
        }
        if !remap.data.is_empty() {
            self.data_refs
                .iter_mut()
                .for_each(|at| *at = remap.addr(*at));
            if let Some(statics) = &mut self.statics {
                *statics = statics.iter().map(|&at| remap.addr(at)).collect();
            }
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
    pub fn source_origin(&self, origin: Option<u32>) -> Option<u32> {
        source_origin_in(&self.count_origins, self.count_origin_base, origin)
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

    /// Labels what is pushed next as the count whose code is being
    /// pushed, inlined ([`crate::views::CountOrigin::inlined`]); gives
    /// the origin to restore after it.
    pub(crate) fn inlined_count(&mut self) -> Option<u32> {
        let at = self.origin_at;
        let note = at.and_then(|o| self.count_origin(o)).cloned();
        if let (Some(note), Some(base)) = (note, self.count_origin_base)
            && let Some(token) = u32::try_from(self.count_origins.len())
                .ok()
                .and_then(|k| base.checked_add(k))
        {
            self.count_origins.push(crate::views::CountOrigin {
                inlined: true,
                ..note
            });
            self.origin_at = Some(token);
        }
        at
    }

    /// Annotates generated runtime count code. Its named ownership cause
    /// travels through existing remappers with an absent TIR source origin.
    pub fn note_runtime_count(
        &mut self,
        start: usize,
        action: crate::views::CountAction,
        subject: &str,
        reason: hd_tir::own::Reason,
    ) {
        self.note_count_site(start, None, action, subject, Some(reason));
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

    /// Makes each count a call of its runtime function
    /// ([`Ins::lowered`]).
    pub fn lower_counts(&mut self) {
        for ins in &mut self.body {
            *ins = ins.lowered();
        }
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

    /// `local += by`.
    pub fn bump(&mut self, local: u32, by: i32) {
        self.get(local);
        self.add(by);
        self.set(local);
    }

    /// Emits `while i < n { body; i += 1 }` over the `i32` locals `i` and
    /// `n`, compared unsigned. `body` must leave the stack as it found it
    /// and must not branch to the loop's own labels.
    pub fn while_lt(&mut self, i: u32, n: u32, body: impl FnOnce(&mut Self)) {
        self.loop_until(
            |f| {
                f.get(i);
                f.get(n);
                f.op(Instruction::I32GeU);
            },
            |f| {
                body(f);
                f.bump(i, 1);
            },
        );
    }

    /// Emits `while x != 0 { body }` over the `i32` local `x`, under the
    /// same conditions on `body` as [`Func::while_lt`].
    pub fn while_nonzero(&mut self, x: u32, body: impl FnOnce(&mut Self)) {
        let eqz = match self.local_val(x) {
            Val::I64 => Instruction::I64Eqz,
            _ => Instruction::I32Eqz,
        };
        self.loop_until(
            |f| {
                f.get(x);
                f.op(eqz);
            },
            body,
        );
    }

    /// The loop frame: a block around a loop that leaves when `exit`'s
    /// condition holds, else runs `body` and repeats.
    fn loop_until(&mut self, exit: impl FnOnce(&mut Self), body: impl FnOnce(&mut Self)) {
        self.op(Instruction::Block(wasm_encoder::BlockType::Empty));
        self.op(Instruction::Loop(wasm_encoder::BlockType::Empty));
        exit(self);
        self.op(Instruction::BrIf(1));
        body(self);
        self.op(Instruction::Br(0));
        self.op(Instruction::End);
        self.op(Instruction::End);
    }

    const_operand! {
        add => I32Add, sub => I32Sub, and => I32And, or => I32Or,
        mul => I32Mul, shl => I32Shl, shr_u => I32ShrU,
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

/// A static record's bytes and its address words, by which it is
/// deduplicated ([`Module::static_record`]).
type RecordKey = (Vec<u8>, Vec<(u32, DataAddr)>);

/// A static vtable's slots, its direct supertraits' vtables and its drive
/// slots ([`Module::vtable_full`]).
type VTable = (Vec<SymId>, Vec<usize>, Vec<SymId>);

/// The word at byte `offset` of static vtable `v`, as it is laid out: its
/// slots' table slots, its parents' addresses, then its drive slots. A
/// vtable is immutable data, so a load of it at a constant address folds
/// to this ([`crate::opt::fold_local_constants`]).
fn static_word(v: &VTable, offset: u64) -> Option<Ins> {
    if !offset.is_multiple_of(4) {
        return None;
    }
    let (slots, parents, drives) = v;
    let i = usize::try_from(offset / 4).ok()?;
    if let Some(&s) = slots.get(i) {
        return Some(Ins::TableSlot(s));
    }
    let i = i - slots.len();
    if let Some(&p) = parents.get(i) {
        return Some(Ins::VTable(p));
    }
    drives.get(i - parents.len()).map(|&s| Ins::TableSlot(s))
}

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
    /// Whether the merge emits it again on the module ([`Module::merge`]):
    /// then its body is not its unit's alone.
    pub(crate) const fn serial(&self) -> bool {
        self.unit.serial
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
    /// Initializer bodies and instructions visited by null-release compaction.
    #[cfg(feature = "testing")]
    pub null_release_work: (usize, usize),
    /// Defined functions by symbol. A helper is defined when
    /// [`Module::finish`] finds a body naming it.
    pub symbols: Symbols,
    funcs: Vec<Option<Func>>,
    /// Each function placed with an emission marker or a stack its code
    /// does not keep, in a build that verifies ([`crate::verify`]); the
    /// link reports those it still has once it reaches from its roots.
    misdefined: Vec<(SymId, String)>,
    /// What the instance being emitted adds to the shared tables
    /// ([`Module::merge`]).
    unit: Unit,
    /// Instances in the order they were defined: content order.
    inst_order: Vec<SymId>,
    /// Static data: each data symbol's definition, by its [`DataId`], in
    /// the order the module made them; the layout orders them by package
    /// ([`crate::static_data::lay_out`]).
    data: Vec<crate::static_data::Datum>,
    /// The plain bytes' symbols, deduplicated by content.
    data_at: hd_base::HashMap<Vec<u8>, DataId>,
    /// Static records holding static addresses ([`Module::static_record`]),
    /// deduplicated apart from `data_at`, by their bytes and their address
    /// words: those words move with a session extension's segment, plain
    /// bytes never do.
    record_at: hd_base::HashMap<RecordKey, DataId>,
    data_roots: Vec<DataAddr>,
    /// The rank of the code whose data requests the module now takes,
    /// and the number of requests so far ([`Datum::request`]).
    ///
    /// [`Datum::request`]: crate::static_data::Datum::request
    data_rank: DataRank,
    data_requests: u32,
    /// Top-level binding literals, each placed once code still uses it
    /// ([`Module::place_literals`]): its bytes, the pointer's offset, the
    /// data symbol once placed.
    literals: Vec<(Vec<u8>, u32, Option<DataId>, DataRank)>,
    /// Each literal's number by its bytes, so equal literals share one.
    literal_at: hd_base::HashMap<Vec<u8>, u32>,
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
    /// The one-slot vtables that are static closure objects
    /// ([`Module::fn_object`]): each is laid out after a zero count and
    /// descriptor word.
    fn_objects: hd_base::HashSet<usize>,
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
    exports: Vec<(String, SymId)>,
    /// The functions only one REPL input's entry runs: its body and the
    /// polls `hd.poll.N` wraps it in. Their symbols name the input, so no
    /// later input defines them again or imports them: a session extension
    /// leaves them out of its manifest and its `hd.session.f.*` exports.
    input_entries: hd_base::HashSet<SymId>,
    /// Development fixture roots, independent of the public export ABI.
    retained: Vec<SymId>,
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
    /// Set by [`Module::finish`] when no object of the program takes part
    /// in cycle collection: the helpers then call the runtime's releases
    /// without collector hooks and never collect, so `std.rt.cycle` is not
    /// linked (§23.28).
    pub acyclic: bool,
    /// Set once the link has made each count a call
    /// ([`Module::lower_counts`]): a function defined after that is
    /// lowered as it is defined.
    counts_lowered: bool,
    /// The inits whose calls do nothing once [`crate::opt::constants`]
    /// took their constant stores: the entry helpers leave them out
    /// (#1423, #1719), such as `std.time`'s list of waiting clocks in a
    /// program that sleeps on no `ManualClock`, or a module that holds
    /// only constants.
    pub quiet_inits: BTreeSet<Hash128>,
    /// The constant-initialized top-level bindings in Wasm globals
    /// (`module.init.constant`), by path hash: the global's type, the bits
    /// it starts with, as no init stores it, and whether a checked build's
    /// teardown gives it back that value for a test's re-init: not a
    /// runtime binding, which the audit after the teardown reads and
    /// whose init no re-init runs again.
    pub const_inits: ConstInits,
    /// Those of them [`crate::opt::constants`] folded: no function writes
    /// one, so the teardown has nothing to give back.
    pub const_folded: BTreeSet<Hash128>,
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
    /// Some emitted object has a constant small allocation class.
    pub fixed_allocations: bool,
    /// The release glue of the objects that take part in cycle collection,
    /// at most [`DRAIN_GLUES`]: `rt:release_drain` calls these directly
    /// when a block's descriptor names one (§23.28).
    pub drain_glues: Vec<Sym>,
    /// The owned-address masks ([`MASKED`]) that descriptors hold, as the
    /// runtime's helpers test for them (`Module::mask_glues`).
    pub masks: Masks,
    /// Reachable join! nodes use generation-checked weak waker targets.
    pub wakers: bool,
    /// A reachable idle hook: the drivers run it before they wait.
    pub idle: bool,
    /// Reachable program operations or exported entry hooks can cancel.
    /// Selected from the conservative reachable graph before specialization.
    pub cancellable: bool,
    /// With origins: what each static data address holds, for
    /// development tools ([`crate::StaticData`]).
    pub static_labels: hd_base::HashMap<DataAddr, crate::StaticData>,
    /// With origins: each top-level binding's or once-cell's path, by its
    /// path hash, which names its globals.
    pub storage_names: hd_base::HashMap<Hash128, String>,
    /// What each stored unit's emission read, by its instance's key
    /// ([`crate::StoredUnit::emission`]): the body the link starts from
    /// is the unit's, so its object's key holds this in its place
    /// ([`objects`]).
    pub(crate) unit_emissions: hd_base::HashMap<Hash128, Hash128>,
    /// The functions, by index, whose bodies a whole-program step of the
    /// link rewrote before the objects are keyed ([`objects`]): their key
    /// holds their body, not their unit's key.
    link_touched: Vec<usize>,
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
            #[cfg(feature = "testing")]
            null_release_work: (0, 0),
            symbols: Symbols::default(),
            funcs: Vec::default(),
            misdefined: Vec::new(),
            unit: Unit::default(),
            inst_order: Vec::default(),
            data: Vec::default(),
            data_at: hd_base::HashMap::default(),
            record_at: hd_base::HashMap::default(),
            data_roots: Vec::new(),
            data_rank: DataRank::Toolchain,
            data_requests: 0,
            literals: Vec::new(),
            literal_at: hd_base::HashMap::default(),
            vtables: Vec::default(),
            vtable_at: hd_base::HashMap::default(),
            #[cfg(feature = "testing")]
            vtable_compares: Default::default(),
            reserved_vtables: hd_base::HashSet::default(),
            fn_objects: hd_base::HashSet::default(),
            handle_vtables: hd_base::HashMap::default(),
            dyn_vtables: hd_base::HashMap::default(),
            dyn_paths: hd_base::HashMap::default(),
            named_codecs: crate::boundary::Named::default(),
            exports: Vec::default(),
            input_entries: hd_base::HashSet::default(),
            retained: Vec::default(),
            body_fact: None,
            frames: hd_base::HashMap::default(),
            frame_spills: hd_base::HashMap::default(),
            stored: BTreeMap::default(),
            acyclic: Default::default(),
            counts_lowered: false,
            quiet_inits: BTreeSet::default(),
            const_inits: BTreeMap::default(),
            const_folded: BTreeSet::default(),
            step_keys: None,
            shims: hd_base::HashMap::default(),
            shim_queue: Vec::new(),
            fixed_allocations: Default::default(),
            drain_glues: Vec::default(),
            masks: Masks::default(),
            wakers: Default::default(),
            idle: Default::default(),
            cancellable: Default::default(),
            static_labels: hd_base::HashMap::default(),
            storage_names: hd_base::HashMap::default(),
            unit_emissions: hd_base::HashMap::default(),
            link_touched: Vec::new(),
        }
    }
}

#[cfg(feature = "testing")]
impl Default for Module {
    fn default() -> Self {
        let mut module = Self::new(&crate::testing::runtime());
        crate::testing::define_runtime(&mut module);
        module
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

/// How many release glues `rt:release_drain` calls directly.
pub const DRAIN_GLUES: usize = 8;

/// The recursive release glues marked by allocations in `f`, whose last
/// release drains a structure of any size.
fn recursive_glues(f: &Func, out: &mut Vec<Sym>) -> bool {
    let mut any = false;
    for ins in &f.body {
        if let Ins::DrainGlue(id) = ins {
            any = true;
            let s = f.symbol(*id).clone();
            if out.len() < DRAIN_GLUES && !out.contains(&s) {
                out.push(s);
            }
        }
    }
    any
}

/// What the owned-address masks of a link's descriptors ask of the
/// runtime's helpers (`Module::mask_glues`, §23.43).
#[derive(Clone, Debug, Default)]
pub struct Masks {
    /// The masks of recursive layouts, at most [`DRAIN_GLUES`], which
    /// `rt:release_drain` tests first and runs unrolled.
    pub unrolled: Vec<u32>,
    /// Some other mask, which the drain walks bit by bit.
    pub walked: bool,
    /// Some cycle-capable object holds a mask, which the collector's
    /// trace walks.
    pub traced: bool,
}

impl Masks {
    /// Whether any descriptor holds a mask.
    #[must_use]
    pub fn any(&self) -> bool {
        self.walked || !self.unrolled.is_empty()
    }
}

/// The constant a descriptor's `Glue` at `k` in `body` adds (`rt::push_desc`):
/// one, plus the cycle bit when set.
fn descriptor_flags(body: &[Ins], k: usize) -> Option<u32> {
    match body.get(k + 1..k + 3) {
        Some(
            &[
                Ins::Op(Instruction::I32Const(c)),
                Ins::Op(Instruction::I32Add),
            ],
        ) => Some(c.cast_unsigned()),
        _ => None,
    }
}

fn cyclic_desc(f: &Func) -> bool {
    f.body.windows(2).any(|w| {
        matches!(
            w,
            [Ins::Glue(_) | Ins::Descriptor(..), Ins::Op(Instruction::I32Const(c))]
                if c.cast_unsigned() & CYCLIC != 0
        )
    })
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

    pub fn define(&mut self, s: Sym, mut f: Func) {
        if self.counts_lowered {
            f.lower_counts();
        }
        let id = self.symbols.intern(s);
        assert!(
            Arc::ptr_eq(&self.symbols.0, &f.symbols.0),
            "function belongs to module"
        );
        if self.symbols.is_local() {
            // Its id is the local view's: the link places it once the
            // view's entries have module ids ([`Module::merge`]).
            self.unit.defines.push((id, f));
        } else {
            self.place(id, f);
        }
    }
    /// Places function `f` at symbol `id`.
    fn place(&mut self, id: SymId, mut f: Func) {
        let instance = matches!(
            &*self.symbols.get(id),
            Sym::Inst(_) | Sym::Shim(..) | Sym::CellDrop(_) | Sym::Part(..)
        );
        if instance {
            self.inst_order.push(id);
        }
        f.rebuild_callees();
        self.misdefined.retain(|(s, _)| *s != id);
        if self.gates.verifies() {
            let funcs = |s: SymId| {
                let g = self.funcs.get(s.idx())?.as_ref()?;
                Some((g.params.len(), g.results.len()))
            };
            let at = hd_opt::steps::phases::prop::MARKERS_EXPANDED;
            if let Err(e) = crate::verify::body(&f, at, &funcs) {
                self.misdefined
                    .push((id, format!("function {} as emitted: {e}", f.name)));
            }
        }
        self.funcs
            .resize_with(self.funcs.len().max(id.idx() + 1), || None);
        self.funcs[id.idx()] = Some(f);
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
    /// Merges one instance's emission into the module, in emission order:
    /// interns what its view added in first-use order, places its static
    /// data, queues its shims, applies its edits, renumbers what it made
    /// into the module's ids and places the functions it defined, in the
    /// order it defined them. `table` builds a vtable the unit asks for
    /// ([`Object::Table`]) when the merge reaches the names and shims that
    /// followed it. The module ends as if the emission had written straight
    /// into it. A unit that made a named boundary type, whose numbers and
    /// caches the module holds, is emitted again by `emit` against the
    /// module, in order.
    /// Cost: one intern per added entry, and one pass over each function
    /// the emission made and over each vtable it added; a unit emitted
    /// again costs its emission twice.
    pub(crate) fn merge<E>(
        &mut self,
        emitted: Emitted<E>,
        rank: DataRank,
        emit: impl FnOnce(&mut Self) -> Result<Func, E>,
        mut table: impl FnMut(&mut Self, TraitTable) -> Result<usize, E>,
    ) -> Result<Func, E> {
        let vtables = self.vtables.len();
        let Emitted {
            symbols, unit, f, ..
        } = if emitted.unit.serial {
            self.body_fact = emitted.cell;
            // Its view reads the module as it stands, so a vtable entry
            // takes the id an earlier unit gave its symbol and the table
            // deduplicates as it would have.
            let view = Symbols::local(&self.symbols);
            let module = std::mem::replace(&mut self.symbols, view);
            let f = emit(self);
            Emitted {
                symbols: std::mem::replace(&mut self.symbols, module),
                unit: std::mem::take(&mut self.unit),
                f,
                cell: None,
            }
        } else {
            emitted
        };
        let mut f = f?;
        let (names, mut remap) = self.symbols.absorb(&symbols);
        // The unit's names and count shims, with each vtable it asked for
        // built where it asked.
        let mut names = names.into_iter();
        let mut shims = unit.shim_queue.into_iter();
        let mut queued = 0;
        remap.vtables = vec![0; unit.objects.len()];
        for (k, object) in unit.objects.iter().enumerate() {
            let Object::Table(ask) = object else { continue };
            let more = (ask.names as usize).saturating_sub(remap.syms.len());
            let more = names.by_ref().take(more);
            remap.syms.extend(more.map(|s| self.symbols.intern(s)));
            let more = (ask.shims as usize).saturating_sub(queued);
            for request in shims.by_ref().take(more) {
                queued += 1;
                self.queue_shim(request);
            }
            remap.vtables[k] = table(self, *ask)?;
        }
        remap.syms.extend(names.map(|s| self.symbols.intern(s)));
        for (k, object) in unit.objects.iter().enumerate() {
            if let Object::Code(code) = object {
                remap.vtables[k] = self.module_fn_object(remap.sym(*code));
            }
        }
        // The merge's work, which the cost test counts: one intern per
        // entry of the unit's tables, one step per static request, per
        // static object and per instruction remapped.
        let work = remap.syms.len() + remap.globals.len() + remap.signatures.len();
        let work = work + unit.statics.len() + unit.objects.len();
        self.data_rank = rank;
        self.place_statics(unit.statics, unit.labels, &mut remap);
        self.data_rank = DataRank::Toolchain;
        f.data_rank = rank;
        let work = work
            + f.body.len()
            + unit
                .defines
                .iter()
                .map(|(_, g)| g.body.len())
                .sum::<usize>();
        crate::work::merge(work);
        for request in shims {
            self.queue_shim(request);
        }
        for mut edit in unit.edits {
            if let Edit::Stored(
                _,
                Stored {
                    slot: Some((Address::Static(at), _)),
                    ..
                },
            ) = &mut edit
            {
                *at = remap.addr(*at);
            }
            self.edit(edit);
        }
        for (id, mut g) in unit.defines {
            g.remap(&remap, &self.symbols);
            g.data_rank = rank;
            self.place(remap.sym(id), g);
        }
        if !remap.syms.is_empty() {
            self.remap_vtables(vtables, &remap);
        }
        f.remap(&remap, &self.symbols);
        Ok(f)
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
    /// Renumbers vtables `from..` into the module's ids, and their hash
    /// entries with them. A table holding a local id holds a symbol no
    /// earlier table holds, so it stays apart from them.
    fn remap_vtables(&mut self, from: usize, remap: &Remap) {
        for k in from..self.vtables.len() {
            let v = &self.vtables[k];
            if !v.0.iter().chain(&v.2).any(|s| s.0 & LOCAL != 0) {
                continue;
            }
            let old = vtable_hash(v);
            if self.vtable_at.get(&old) == Some(&k) {
                self.vtable_at.remove(&old);
            }
            let v = &mut self.vtables[k];
            v.0.iter_mut()
                .chain(&mut v.2)
                .for_each(|s| *s = remap.sym(*s));
            let at = self
                .vtable_at
                .entry(vtable_hash(&self.vtables[k]))
                .or_insert(k);
            *at = (*at).min(k);
        }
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
    pub fn export(&mut self, name: impl Into<String>, s: Sym) {
        self.exports.push((name.into(), self.symbols.intern(s)));
    }

    /// Marks `s` as code only one REPL input's entry runs ([`Self::input_entries`]).
    pub(crate) fn input_entry(&mut self, s: Sym) {
        let id = self.symbols.intern(s);
        self.input_entries.insert(id);
    }
    pub fn retain_instances(&mut self, keys: &[Hash128]) {
        let keys = hd_base::btree_set(keys.iter().copied());
        // `place` indexes this table by interned SymId; retain that domain
        // while walking its rows, including holes. Cost: the same one scan.
        for (id, f) in (0..=u32::MAX).map(SymId).zip(&self.funcs) {
            if f.is_some()
                && matches!(&*self.symbols.get(id), Sym::Inst(h) | Sym::Part(h, _) if keys.contains(h))
            {
                self.retained.push(id);
            }
        }
        self.retained
            .sort_stable_by(|a, b| self.symbols.cmp(*a, *b));
        self.retained.dedup();
    }
    fn keep(&mut self, mut wanted: impl FnMut(SymId, &Sym) -> bool) {
        for (id, f) in (0..=u32::MAX).map(SymId).zip(&mut self.funcs) {
            if f.is_some() && !wanted(id, &self.symbols.get(id)) {
                *f = None;
            }
        }
    }

    /// The address of `bytes` in static data, one symbol per distinct
    /// content, aligned to `align`.
    pub fn static_bytes(&mut self, bytes: &[u8], align: u32) -> DataAddr {
        if self.symbols.is_local() {
            return self.unit_static(Static::Bytes(bytes.to_vec(), align));
        }
        if let Some(&id) = self.data_at.get(bytes) {
            self.request(id);
            return DataAddr::of(id);
        }
        let at = self.datum(crate::static_data::Datum::bytes(
            bytes.to_vec(),
            align,
            Vec::new(),
        ));
        self.data_at.insert(bytes.to_vec(), at.data);
        if self.track_origins {
            self.static_labels
                .insert(at, crate::StaticData::Bytes(bytes.to_vec()));
        }
        at
    }

    /// The address `at` names in the data as it stands.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn static_address(&self, at: DataAddr) -> u32 {
        crate::static_data::lay_out(&self.data, 0, None).resolve(at)
    }

    /// What a constant copy reads at `at` ([`crate::static_data::read`]).
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn static_read(&self, at: DataAddr, len: u32) -> Option<crate::static_data::Read<'_>> {
        crate::static_data::read(&self.data, at, len)
    }

    /// The address of new data symbol `datum`, the module's next.
    fn datum(&mut self, datum: crate::static_data::Datum) -> DataAddr {
        // ruled out: each symbol is at least one byte of static data or
        // one request for it, and static data stays below `PENDING`
        // (`static_data::lay_out`), as V8 and wasmtime refuse a module
        // over 1 GiB.
        let id = crate::emit::required(
            u32::try_from(self.data.len())
                .ok()
                .filter(|&k| k < DataId::ABS.0),
            "static data symbols",
        );
        self.data.push(datum);
        self.request(DataId(id));
        DataAddr::of(DataId(id))
    }

    /// Records a request for data symbol `id` from code of the module's
    /// current rank ([`crate::static_data::lay_out`] orders by them).
    fn request(&mut self, id: DataId) {
        self.data[id.0 as usize].request(self.data_rank, self.data_requests);
        self.data_requests += 1;
    }

    /// The address a top-level binding's literal of constants pushes
    /// (`emit/list.rs`): `bytes` from its header, the pointer `offset`
    /// bytes in. The link gives it static data only when code still
    /// pushes it after the init constants fold, so a binding no code
    /// reads costs no bytes ([`Module::place_literals`]). Until then its
    /// symbol is [`PENDING`] and its number; equal literals share one.
    pub fn binding_literal(&mut self, bytes: &[u8], offset: u32) -> DataAddr {
        if self.symbols.is_local() {
            return self.unit_static(Static::Literal(bytes.to_vec(), offset)) + offset;
        }
        if let Some(&k) = self.literal_at.get(bytes) {
            let rank = &mut self.literals[k as usize].3;
            *rank = (*rank).min(self.data_rank);
            return DataAddr::of(DataId(PENDING | k)) + offset;
        }
        // ruled out: each literal is at least one static byte, and static
        // data stays below `PENDING` (`static_data::lay_out`).
        let k = crate::emit::required(
            u32::try_from(self.literals.len())
                .ok()
                .filter(|&k| k < PENDING),
            "binding literals",
        );
        self.literals
            .push((bytes.to_vec(), offset, None, self.data_rank));
        self.literal_at.insert(bytes.to_vec(), k);
        DataAddr::of(DataId(PENDING | k)) + offset
    }

    /// Places each binding literal that a function still pushes, or all
    /// of them with `all`, at the lowest rank of the code pushing it,
    /// and gives every push its data symbol and a data reference.
    /// Cost: one pass over the bodies, and one per literal.
    fn place_literals(&mut self, all: bool) {
        if self.literals.is_empty() {
            return;
        }
        let pending = |at: DataAddr| at.data.0 & (PENDING | LOCAL) == PENDING;
        let mut live = vec![all; self.literals.len()];
        for f in self.funcs.iter().flatten() {
            for ins in &f.body {
                if let Ins::Static(at) = *ins
                    && pending(at)
                {
                    live[(at.data.0 & !PENDING) as usize] = true;
                }
            }
        }
        let mut literals = std::mem::take(&mut self.literals);
        for ((bytes, offset, placed, rank), live) in literals.iter_mut().zip(live) {
            if live && placed.is_none() {
                self.data_rank = *rank;
                let at = self.static_bytes(bytes, 8) + *offset;
                self.data_rank = DataRank::Toolchain;
                self.label_static(at, "scalar-list-buffer");
                // A later fold may forward it and delete its init.
                self.data_roots.push(at);
                *placed = Some(at.data);
            }
        }
        self.literals = literals;
        let literals = &self.literals;
        let place = |at: DataAddr| {
            let data = literals[(at.data.0 & !PENDING) as usize].2?;
            Some(DataAddr { data, ..at })
        };
        hd_sched::par_each_mut(&mut self.funcs, |_, f| {
            let Some(f) = f else { return };
            for ins in &mut f.body {
                if let Ins::Static(at) = *ins
                    && pending(at)
                    && let Some(placed) = place(at)
                {
                    f.data_refs.push(placed);
                    *ins = Ins::Static(placed);
                }
            }
            // A literal no function pushes any more, whose init store went
            // with the last function that read it, is dead data, as LLVM's
            // GlobalDCE drops a global nothing names: no origin names it.
            if let Some(statics) = &mut f.statics {
                *statics = statics
                    .iter()
                    .filter_map(|&at| if pending(at) { place(at) } else { Some(at) })
                    .collect();
            }
        });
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
        if self.symbols.is_local() {
            let record = Static::Record(bytes.to_vec(), align, pointers.to_vec());
            return self.unit_static(record);
        }
        let key = (bytes.to_vec(), pointers.to_vec());
        if let Some(&id) = self.record_at.get(&key) {
            self.request(id);
            return DataAddr::of(id);
        }
        let datum = crate::static_data::Datum::bytes(key.0.clone(), align.max(4), key.1.clone());
        let at = self.datum(datum);
        self.record_at.insert(key, at.data);
        at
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
        if self.symbols.is_local() {
            return self.unit_static(Static::Room(bytes.to_vec(), align));
        }
        self.datum(crate::static_data::Datum::bytes(
            bytes.to_vec(),
            align,
            Vec::new(),
        ))
    }

    /// The address of `size` new zero bytes of static data, aligned to
    /// `align`, which no other use shares: a slot the program writes.
    pub fn static_slot(&mut self, size: u32, align: u32) -> DataAddr {
        if self.symbols.is_local() {
            return self.unit_static(Static::Slot(size, align));
        }
        self.datum(crate::static_data::Datum::slot(size, align))
    }

    /// Unit request `request`, the unit's next data symbol: the merge
    /// makes it the module's ([`Module::place_statics`]).
    fn unit_static(&mut self, request: Static) -> DataAddr {
        let at = next_index(self.unit.statics.len(), LOCAL);
        self.unit.statics.push(request);
        DataAddr::of(DataId(at))
    }

    /// Makes `unit`'s static requests of the module in their order, as
    /// its emission would have made them, into `remap`, then its labels.
    /// A record's address words move to the module's symbols first, so it
    /// deduplicates as it would have. Cost: the requests' own work.
    fn place_statics(
        &mut self,
        statics: Vec<Static>,
        labels: Vec<(DataAddr, String)>,
        remap: &mut Remap,
    ) {
        for request in statics {
            let placed = match request {
                Static::Bytes(bytes, align) => self.static_bytes(&bytes, align),
                Static::Record(bytes, align, mut pointers) => {
                    for (_, at) in &mut pointers {
                        *at = remap.addr(*at);
                    }
                    self.static_record(&bytes, align, &pointers)
                }
                Static::Slot(size, align) => self.static_slot(size, align),
                Static::Literal(bytes, offset) => self.binding_literal(&bytes, offset),
                Static::Room(bytes, align) => self.static_room(&bytes, align),
            };
            remap.data.push(placed.data);
        }
        for (at, label) in labels {
            self.label_static(remap.addr(at), &label);
        }
    }

    /// The number of a static vtable whose slots are `slots`' table
    /// indices, one `i32` each; [`Ins::VTable`] names its address.
    #[cfg(feature = "testing")]
    pub fn vtable(&mut self, slots: Vec<Sym>) -> usize {
        self.vtable_with(slots, Vec::new())
    }

    /// The number of a static vtable whose slots are `slots`' table
    /// indices, then the addresses of the vtables `parents`, one `i32`
    /// each.
    #[cfg(feature = "testing")]
    pub fn vtable_with(&mut self, slots: Vec<Sym>, parents: Vec<usize>) -> usize {
        self.vtable_full(slots, parents, Vec::new())
    }

    /// [`Module::vtable_with`] with the drive slots `drives` after the
    /// parents (§23.39).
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
        if !self.symbols.is_local() {
            return self.module_fn_object(code);
        }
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

    /// [`Module::fn_object`] of the module's interned `code`.
    fn module_fn_object(&mut self, code: SymId) -> usize {
        let k = self.vtable_of((vec![code], Vec::new(), Vec::new()));
        self.fn_objects.insert(k);
        k
    }

    /// The static closure objects no defined function names, as after
    /// [`Module::reach`] dropped their only users: laid out nowhere. Cost:
    /// one pass over the defined functions' callee edges.
    fn dead_fn_objects(&self) -> hd_base::HashSet<usize> {
        if self.fn_objects.is_empty() {
            return hd_base::HashSet::default();
        }
        let named: hd_base::HashSet<usize> = (self.funcs.iter().flatten())
            .flat_map(|f| &f.callees)
            .filter_map(|e| match e {
                Edge::VTable(k) => Some(*k),
                Edge::Function(_) => None,
            })
            .collect();
        (self.fn_objects.iter())
            .filter(|&&k| !named.contains(&k))
            .copied()
            .collect()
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

    /// Builds the helpers that the exports reach, to a fixed point, and
    /// drops every function that nothing reaches: an instance collected
    /// only for the runtime, such as the allocator of a program that never
    /// allocates (§23.6, "Reachable code only").
    fn reach(&mut self) {
        let seen = self.reached();
        self.keep(|s, _| seen.contains(s));
        self.inst_order.retain(|s| seen.contains(*s));
    }

    /// What the exports reach, building the helpers among it.
    fn reached(&mut self) -> Reached {
        let mut seen = Reached::default();
        let mut work: Vec<SymId> = self.exports.iter().map(|(_, s)| *s).collect();
        work.extend(self.retained.iter().copied());
        // A static closure object is reached only through a function that
        // names it ([`Module::fn_object`]).
        work.extend(
            (self.vtables.iter().enumerate())
                .filter(|(k, _)| !self.fn_objects.contains(k))
                .flat_map(|(_, v)| v.0.iter().chain(&v.2))
                .copied(),
        );
        while let Some(s) = work.pop() {
            if matches!(&*self.symbols.get(s), Sym::Import(_)) || !seen.insert(s) {
                continue;
            }
            if self.funcs.get(s.idx()).is_none_or(Option::is_none) {
                let helper = match &*self.symbols.get(s) {
                    Sym::Helper(h) => Some(h.clone()),
                    _ => None,
                };
                if let Some(h) = helper {
                    let f = crate::rt::helper(&h, self);
                    self.define(Sym::Helper(h), f);
                }
            }
            let Some(Some(f)) = self.funcs.get(s.idx()) else {
                continue;
            };
            for edge in &f.callees {
                match edge {
                    Edge::Function(c) => work.push(*c),
                    Edge::VTable(k) => {
                        let v = &self.vtables[*k];
                        work.extend(v.0.iter().chain(&v.2).copied());
                    }
                }
            }
        }
        seen
    }

    /// Builds the reachable helpers, numbers every function and encodes
    /// the module.
    #[cfg(feature = "testing")]
    pub fn finish(self) -> StageResult<Vec<u8>> {
        self.finish_with_origins().map(|mapped| mapped.wasm)
    }

    #[cfg(feature = "testing")]
    pub fn finish_with_origins(self) -> StageResult<crate::MappedModule> {
        self.finish_stored(None)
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

    /// [`Module::finish_with_origins`], reusing each function's finish
    /// from `store` while what it read is unchanged ([`memo`]).
    pub(crate) fn finish_stored(
        self,
        store: Option<&dyn crate::UnitStore>,
    ) -> StageResult<crate::MappedModule> {
        self.finish_link(false, None, store)
            .map(|(mapped, _)| mapped)
    }

    /// Exposes the base's shared storage and the exact linked symbol ABI.
    pub fn finish_session(self, session: bool) -> StageResult<(crate::MappedModule, Session)> {
        self.finish_link(session, None, None)
    }

    pub fn finish_extension(
        self,
        previous: &Session,
    ) -> StageResult<(crate::MappedModule, Session)> {
        self.finish_link(true, Some(previous), None)
    }

    /// Replaces earlier definitions only after wide lowering, when the
    /// manifest and every call agree on their lowered ABI signatures.
    fn import_session(&mut self, previous: &Session) -> StageResult<()> {
        let mut imports = BTreeMap::new();
        for (symbol, export) in &previous.functions {
            // EntryInit is reusable too: sessions force cyclic support and
            // disable quiet-init elision. Its calls and forbid updates then
            // depend only on the init list and flags already in its key.
            let id = self.symbols.intern(symbol.clone());
            if let Some(Some(f)) = self.funcs.get(id.idx())
                && (f.params != export.params || f.results != export.results)
            {
                return Err(NotImplemented::bug(
                    Stage::Link,
                    "a session symbol changed its lowered signature",
                ));
            }
            let imported = self.symbols.intern(Sym::Import(Import::new(
                &format!("hd:session:{}", export.module),
                &export.name,
                &export.params,
                &export.results,
            )));
            imports.insert(id, imported);
        }
        let rewrite = |id: &mut SymId| {
            if let Some(imported) = imports.get(id) {
                *id = *imported;
            }
        };
        for f in self.funcs.iter_mut().flatten() {
            for ins in &mut f.body {
                match ins {
                    Ins::Call(id, _) | Ins::TableSlot(id) | Ins::Glue(id) | Ins::DrainGlue(id) => {
                        rewrite(id);
                    }
                    Ins::Count(c, _) => rewrite(&mut c.to),
                    Ins::Descriptor(id, _) => rewrite(id),
                    Ins::Op(_)
                    | Ins::Static(_)
                    | Ins::Static64(_)
                    | Ins::GlobalGet(_)
                    | Ins::GlobalSet(_)
                    | Ins::CallIndirect(..)
                    | Ins::VTable(_)
                    | Ins::LoadAll
                    | Ins::SpillBase => {}
                }
            }
            f.rebuild_callees();
        }
        for (_, id) in &mut self.exports {
            rewrite(id);
        }
        for (slots, _, drives) in &mut self.vtables {
            for id in slots.iter_mut().chain(drives) {
                rewrite(id);
            }
        }
        self.retained.retain(|id| !imports.contains_key(id));
        self.inst_order.retain(|id| !imports.contains_key(id));
        for id in imports.keys() {
            if let Some(f) = self.funcs.get_mut(id.idx()) {
                *f = None;
            }
        }
        Ok(())
    }

    /// Run the retain pass outside a worker pool, counting actual name and
    /// ID lookups on this thread. Return the caller's instructions for checks.
    #[cfg(feature = "testing")]
    pub fn count_retain_reads(&mut self, caller: SymId) -> (u64, Option<&[Ins]>) {
        let ((), reads) = hd_base::work::count(&SYMBOL_READS, || self.call_retains_directly());
        let body = self.funcs.get(caller.idx()).and_then(Option::as_ref);
        (reads, body.map(|f| f.body.as_slice()))
    }

    /// Calls std's retain directly where code calls a retain helper that
    /// only forwards to it: [`Helper::RetainKnown`] to `retain_known`,
    /// [`Helper::RetainAny`] to
    /// `retain`. The helpers stay distinct symbols until here, for the count
    /// passes that read them (`opt::inline_counts`, `count_tests`); after
    /// the last of those, each is one call level that V8 charges to the
    /// caller's inlining budget and Cranelift runs as a call. A checked
    /// build keeps them, as its audit reads them, and so does a REPL
    /// session, whose later inputs link against its symbols (§23.30).
    /// Cost: at most four symbol reads per link. Only when a helper
    /// can forward, scan the instructions and rebuild changed callees.
    fn call_retains_directly(&mut self) {
        let resolve = |helper, key| {
            let from = self.symbols.find(&Sym::Helper(helper))?;
            let to = self.symbols.find(&Sym::Inst(key))?;
            self.funcs.get(to.idx())?.as_ref()?;
            Some((from, to))
        };
        let known = resolve(Helper::RetainKnown, self.runtime.retain_known);
        let any = resolve(Helper::RetainAny, self.runtime.retain);
        if known.is_none() && any.is_none() {
            return;
        }
        hd_sched::par_each_mut(&mut self.funcs, |_, f| {
            let Some(f) = f else { return };
            let mut changed = false;
            for ins in &mut f.body {
                let Ins::Call(id, _) = ins else { continue };
                *id = match (known, any) {
                    (Some((from, to)), _) if *id == from => to,
                    (_, Some((from, to))) if *id == from => to,
                    _ => continue,
                };
                changed = true;
            }
            if changed {
                f.rebuild_callees();
            }
        });
    }

    /// Replaces each call of a callee that costs no more than the call,
    /// as LLVM's inline cost always inlines such a callee and Binaryen's
    /// inliner always copies a trivial function:
    /// - a leaf, a function of no locals whose body pushes its results
    ///   with one constant or global read each and reads no parameter,
    ///   becomes that body after the `drop` of the call's arguments: a
    ///   `Drop` hook with nothing left to do, or `rt.cycle.hold_room`
    ///   where nothing is collected (#3216);
    /// - a forwarder, a count shim or cell glue of no locals whose body
    ///   passes its parameters, in order, to leaves that give nothing
    ///   and then to one last call whose results it gives, becomes a
    ///   call of that last callee, or of the last of a chain of
    ///   forwarders: a count shim whose `Drop` hook did nothing (#3216).
    ///   Only the compiler's glue forwards, as a source function's frame
    ///   is a line of a panic's backtrace; a leaf is never on the stack
    ///   when a panic unwinds, as it neither calls nor traps.
    ///
    /// A leaf that is a count operation keeps its calls, which are the
    /// sites the count views read.
    ///
    /// The TIR inliner has run before the backend writes its helpers'
    /// calls into std (`std.rt.alloc.metadata` from the allocator's fast
    /// paths) and before the link's own passes empty a body, and a
    /// release image is compiled without Wasmtime's inliner
    /// (`hd_run_wasmtime::precompiled`), so without this such a call
    /// stays a native call and return. The caller takes over the leaf's
    /// static data references, or the data that a folded address names
    /// would go with the leaf. A call goes to a forwarder's callee only
    /// where both are the same count operation, so the count views read
    /// the same sites, and never past a runtime helper, which a checked
    /// build's audit reads by name. A function marked `@inline(.Never)`
    /// or `@cold` keeps its calls. Cost: one pass over the bodies, and
    /// one over the F forwarders' chains that visits each function on
    /// them once and keeps four last functions for each, one per count
    /// action and one for none: O(F).
    ///
    /// A function `known` gives came from the object cache: its leaf and
    /// its forward are as it stored them, and its code is final. Gives
    /// each leaf and each forwarder's last callee, which the cache stores.
    fn inline_leaves<'k>(
        &mut self,
        original: &crate::Runtime,
        known: &dyn Fn(SymId) -> Option<&'k objects::Known>,
    ) -> (
        hd_base::HashMap<SymId, Leaf>,
        hd_base::HashMap<SymId, SymId>,
    ) {
        // A body without the returns that close it.
        let closed = |body: &[Ins]| -> usize {
            body.len()
                - (body.iter().rev())
                    .take_while(|i| matches!(i, Ins::Op(Instruction::Return)))
                    .count()
        };
        // A function marked `@inline(.Never)` or `@cold` keeps its calls
        // (`annot.inline.never`).
        let kept = |id: SymId| matches!(&*self.symbols.get(id), Sym::Inst(k) if self.never_insts.contains(k));
        // As the count views read it: the link relinks `runtime` to the
        // acyclic instances, so a call may name either.
        let action = |id: SymId| {
            let sym = self.symbols.get(id);
            crate::views::count_action(&sym, &self.runtime)
                .or_else(|| crate::views::count_action(&sym, original))
        };
        let leaves: hd_base::HashMap<SymId, Leaf> = (0..=u32::MAX)
            .map(SymId)
            .zip(&self.funcs)
            .filter_map(|(id, f)| {
                let f = f.as_ref()?;
                if let Some(k) = known(id) {
                    return k.leaf.clone().map(|l| (id, l));
                }
                // A count operation's call is a site the count views read.
                if kept(id) || action(id).is_some() {
                    return None;
                }
                let body = &f.body[..closed(&f.body)];
                let leaf = f.locals.is_empty()
                    && f.raw.is_none()
                    && body.len() == f.results.len()
                    && body.iter().all(|i| {
                        matches!(
                            i,
                            Ins::GlobalGet(_)
                                | Ins::Static(_)
                                | Ins::Op(
                                    Instruction::I32Const(_)
                                        | Instruction::I64Const(_)
                                        | Instruction::F32Const(_)
                                        | Instruction::F64Const(_)
                                )
                        )
                    });
                let copy = std::iter::repeat_n(Ins::Op(Instruction::Drop), f.params.len())
                    .chain(body.iter().copied())
                    .collect();
                leaf.then(|| (id, (copy, f.data_refs.clone(), f.statics.clone())))
            })
            .collect();
        // Each forwarder's last callee. Its empty-typed blocks are only
        // brackets, as the body has no branch.
        let forwards: hd_base::HashMap<SymId, SymId> = (0..=u32::MAX)
            .map(SymId)
            .zip(&self.funcs)
            .filter_map(|(id, f)| {
                let f = f.as_ref()?;
                if let Some(k) = known(id) {
                    return k.forward.map(|to| (id, to));
                }
                // Only the compiler's glue, which no backtrace names.
                if !f.locals.is_empty()
                    || f.raw.is_some()
                    || leaves.contains_key(&id)
                    || !matches!(&*self.symbols.get(id), Sym::Shim(..) | Sym::CellDrop(_))
                {
                    return None;
                }
                let steps: Vec<Ins> = (f.body[..closed(&f.body)].iter())
                    .filter(|i| {
                        !matches!(
                            i,
                            Ins::Op(
                                Instruction::Block(wasm_encoder::BlockType::Empty)
                                    | Instruction::End
                            )
                        )
                    })
                    .copied()
                    .collect();
                let n = f.params.len();
                if steps.is_empty() || !steps.len().is_multiple_of(n + 1) {
                    return None;
                }
                let mut callees = (steps.chunks(n + 1))
                    .map(|step| {
                        match step {
                        [gets @ .., Ins::Call(callee, _)]
                            if (gets.iter().enumerate()).all(|(k, g)| {
                                matches!(g, Ins::Op(Instruction::LocalGet(l)) if *l as usize == k)
                            }) =>
                        {
                            Some(*callee)
                        }
                        _ => None,
                    }
                    })
                    .collect::<Option<Vec<SymId>>>()?;
                let to = callees.pop()?;
                // Only leaves that give nothing come before: each is `n` drops.
                (callees.iter())
                    .all(|c| leaves.get(c).is_some_and(|l| l.0.len() == n))
                    .then_some((id, to))
            })
            .collect();
        if leaves.is_empty() && forwards.is_empty() {
            return (leaves, forwards);
        }
        // A forwarder's calls go to the last function along its chain
        // that is the same count operation. The chains form a graph of
        // one edge per forwarder, resolved in one pass: `lasts` holds,
        // for each function on a chain, the last function of each count
        // action from it on, itself included, and a function on a cycle
        // has none, so calls along a cycle stay.
        let slot = |id: SymId| match action(id) {
            None => 0,
            Some(crate::views::CountAction::Retain) => 1,
            Some(crate::views::CountAction::Release) => 2,
            Some(crate::views::CountAction::Free) => 3,
        };
        let mut lasts: hd_base::HashMap<SymId, [Option<SymId>; 4]> = hd_base::HashMap::default();
        let mut path: Vec<SymId> = Vec::new();
        let mut on_path: hd_base::HashMap<SymId, usize> = hd_base::HashMap::default();
        for &start in forwards.keys() {
            let mut at = start;
            // Walk to a resolved function, one that forwards nowhere, or
            // back onto the walk, whose functions from there are a cycle.
            let mut tail = loop {
                if let Some(last) = lasts.get(&at) {
                    break *last;
                }
                if let Some(&k) = on_path.get(&at) {
                    for &c in &path[k..] {
                        lasts.insert(c, [None; 4]);
                    }
                    path.truncate(k);
                    break [None; 4];
                }
                let Some(&next) = forwards.get(&at) else {
                    let mut last = [None; 4];
                    last[slot(at)] = Some(at);
                    lasts.insert(at, last);
                    break last;
                };
                on_path.insert(at, path.len());
                path.push(at);
                at = next;
            };
            for &f in path.iter().rev() {
                tail[slot(f)].get_or_insert(f);
                lasts.insert(f, tail);
            }
            path.clear();
            on_path.clear();
        }
        let targets: hd_base::HashMap<SymId, SymId> = (forwards.iter())
            .filter_map(|(&from, next)| Some((from, lasts.get(next)?[slot(from)]?)))
            .collect();
        #[cfg(debug_assertions)]
        let leaf_holds: hd_base::HashMap<SymId, BTreeSet<Held>> = leaves
            .keys()
            .filter_map(|id| Some((*id, held(self.funcs.get(id.idx())?.as_ref()?))))
            .collect();
        hd_sched::par_each_mut(&mut self.funcs, |_, f| {
            let Some(f) = f else { return };
            if !(f.body.iter()).any(
                |i| matches!(i, Ins::Call(id, _) if leaves.contains_key(id) || targets.contains_key(id)),
            ) {
                return;
            }
            // What the caller and the leaves it calls hold together; the
            // caller alone must hold it after, but for the leaves' calls.
            #[cfg(debug_assertions)]
            let before = {
                let mut all = held(f);
                for ins in &f.body {
                    if let Ins::Call(id, _) = ins {
                        all.extend(leaf_holds.get(id).into_iter().flatten().copied());
                    }
                }
                all
            };
            f.rewrite(Vec::new(), |f, _, ins, out| {
                let ins = match ins {
                    Ins::Call(id, site) => Ins::Call(targets.get(&id).copied().unwrap_or(id), site),
                    ins => ins,
                };
                match ins {
                    Ins::Call(id, _) if let Some((body, refs, statics)) = leaves.get(&id) => {
                        out.extend_from_slice(body);
                        f.data_refs.extend_from_slice(refs);
                        if let (Some(mine), Some(theirs)) = (&mut f.statics, statics) {
                            mine.extend(theirs);
                        }
                    }
                    _ => out.push(ins),
                }
            });
            f.rebuild_callees();
            #[cfg(debug_assertions)]
            {
                let after = held(f);
                let lost: Vec<_> = (before.iter())
                    .filter(|h| !after.contains(h))
                    .filter(|h| !matches!(h, Held::Function(s) if leaves.contains_key(s) || targets.contains_key(s)))
                    .collect();
                assert!(
                    lost.is_empty(),
                    "inlining a leaf into {} lost {lost:?}",
                    f.name
                );
            }
        });
        (leaves, forwards)
    }

    /// Gives each object whose release glue an owned-address mask
    /// describes ([`crate::rt::drop_mask`]) that mask in its descriptor's
    /// glue field, in place of the glue's table slot: the allocation's
    /// `Glue(g); i32.const c; i32.add` becomes one constant, and its
    /// recursive-glue mark goes. The glue is then linked only where some
    /// other object still names it. Records in [`Module::masks`] what the
    /// runtime's helpers must test for. It gives no mask when the glues
    /// that keep their slots could reach [`MASKED`], so the glue field's
    /// limit stays [`GLUE`]. Cost: two passes over the reached bodies.
    fn mask_glues(&mut self, seen: &Reached) {
        let mut masks: hd_base::HashMap<SymId, u32> = hd_base::HashMap::default();
        let mut kept = hd_base::HashSet::default();
        let mut cyclic = hd_base::HashSet::default();
        let mut recursive = Vec::new();
        for (id, f) in (0..=u32::MAX).map(SymId).zip(&self.funcs) {
            let Some(f) = f else { continue };
            if !seen.contains(id) {
                continue;
            }
            for (k, ins) in f.body.iter().enumerate() {
                if let Ins::DrainGlue(g) = ins {
                    recursive.push(*g);
                    continue;
                }
                let (Ins::Glue(g) | Ins::Descriptor(g, _)) = ins else {
                    continue;
                };
                let flags = descriptor_flags(&f.body, k);
                let mask = match (&*self.symbols.get(*g), ins, flags) {
                    (Sym::Helper(Helper::DropParts { leaves, parts }), Ins::Glue(_), Some(_)) => {
                        crate::rt::drop_mask(leaves, parts)
                    }
                    _ => None,
                };
                match mask {
                    Some(mask) => {
                        masks.insert(*g, mask);
                        if flags.is_some_and(|c| c & CYCLIC != 0) {
                            cyclic.insert(*g);
                        }
                    }
                    None => {
                        kept.insert(*g);
                    }
                }
            }
        }
        // A glue that some descriptor still names keeps its slot.
        masks.retain(|g, _| !kept.contains(g));
        if masks.is_empty() || u32::try_from(kept.len()).map_or(true, |n| n >= MASKED - 1) {
            return;
        }
        let mut unrolled = Vec::new();
        for g in recursive {
            if let Some(&mask) = masks.get(&g)
                && unrolled.len() < DRAIN_GLUES
                && !unrolled.contains(&mask)
            {
                unrolled.push(mask);
            }
        }
        self.masks = Masks {
            walked: masks.values().any(|m| !unrolled.contains(m)),
            traced: masks.keys().any(|g| cyclic.contains(g)),
            unrolled,
        };
        for (id, f) in self.funcs.iter_mut().enumerate() {
            let Some(f) = f else { continue };
            let mut changed = false;
            for k in (0..f.body.len()).rev() {
                let mask = match &f.body[k] {
                    Ins::Glue(g) | Ins::DrainGlue(g) => masks.get(g).copied(),
                    _ => None,
                };
                let Some(mask) = mask else { continue };
                if matches!(f.body[k], Ins::DrainGlue(_)) {
                    f.remove(k);
                    changed = true;
                    continue;
                }
                let Some(c) = descriptor_flags(&f.body, k) else {
                    continue;
                };
                // The constant is the glue field's one plus the flags.
                f.body[k] = Ins::Op(Instruction::I32Const(
                    (mask + c.wrapping_sub(1)).cast_signed(),
                ));
                f.remove(k + 2);
                f.remove(k + 1);
                changed = true;
            }
            if changed {
                f.rebuild_callees();
                self.link_touched.push(id);
            }
        }
    }

    /// Drops each release of null after constant propagation. Checked
    /// builds observe even a no-op release, so keep those calls. Cost:
    /// one in-place compaction of instructions, origins and callee edges;
    /// no allocation, per-removal vector shifts or input-dependent recursion.
    pub(crate) fn drop_null_releases(&mut self, id: SymId) -> bool {
        if self.runtime.checked.is_some() {
            return false;
        }
        let Some(f) = self.funcs.get_mut(id.idx()).and_then(Option::as_mut) else {
            return false;
        };
        #[cfg(feature = "testing")]
        {
            self.null_release_work.0 += 1;
        }
        let mut read = 0;
        let mut write = 0;
        f.callees.clear();
        let mut dropped = false;
        while read < f.body.len() {
            let ins = f.body[read];
            #[cfg(feature = "testing")]
            {
                self.null_release_work.1 += 1;
            }
            let nothing = matches!(ins, Ins::Op(Instruction::I32Const(0)))
                && f.body.get(read + 1).is_some_and(
                    |next| matches!(next, Ins::Count(c, _) if !c.retain && c.width == 1),
                );
            if nothing {
                read += 2;
                #[cfg(feature = "testing")]
                {
                    self.null_release_work.1 += 1;
                }
                dropped = true;
            } else {
                // Like Vec::retain_mut, write never overtakes read.
                if write != read {
                    f.body[write] = ins;
                    if let Some(origins) = &mut f.origins {
                        origins[write] = origins[read];
                    }
                }
                f.callees.extend(Func::edge(ins));
                read += 1;
                write += 1;
            }
        }
        f.body.truncate(write);
        if let Some(origins) = &mut f.origins {
            origins.truncate(write);
        }
        dropped
    }

    /// Leaves out of every entry helper the calls of inits that do
    /// nothing ([`crate::opt::does_nothing`]) once [`crate::opt::constants`]
    /// took their constant stores, std's and the program's own alike: the
    /// `hd.init` exports, a script's later inits ([`Helper::EntryPoll`]'s
    /// `then`), and a test program's unit dispatch ([`Helper::TestInit`],
    /// reached from its walk, [`Helper::TestInitWalk`]) and
    /// checked mode's `reinit` after each case ([`Helper::TestPoll`]). The
    /// final reach then drops those inits. The other inits keep their
    /// order. The cost is one look at each init an entry helper names, a
    /// set lookup once it is known quiet, and only a helper that names a
    /// quiet init is built again. A test program's init dispatch too large
    /// for one function calls its parts ([`Helper::TestInitPart`]), each
    /// looked at as its own helper, so the walk visits each unit once per
    /// level of the dispatch tree ([`crate::rt::dispatch_span`]).
    fn skip_quiet_inits(&mut self) {
        let mut helpers: Vec<(SymId, Helper, Vec<Hash128>)> = Vec::new();
        let mut work: Vec<SymId> = self
            .exports
            .iter()
            .rev()
            .map(|&(_, export)| export)
            .collect();
        while let Some(mut id) = work.pop() {
            // `hd.poll` wraps its `EntryPoll`, a helper of its own.
            loop {
                // A copy: the loop interns, which waits for every read to end.
                let symbol = Sym::clone(&self.symbols.get(id));
                let Sym::Helper(h) = symbol else { break };
                let inits: Option<Vec<Hash128>> = match &h {
                    Helper::EntryInit { inits } => Some(inits.iter().map(|k| k.0).collect()),
                    // The walk names no init; its unit dispatch does.
                    Helper::TestInitWalk { inits, .. } => {
                        work.push(self.symbols.intern(Sym::Helper(Helper::TestInit {
                            inits: inits.clone(),
                        })));
                        None
                    }
                    Helper::TestInit { inits } | Helper::TestInitPart { inits } => {
                        work.extend(
                            crate::rt::dispatch_parts(inits, |inits| Helper::TestInitPart {
                                inits,
                            })
                            .into_iter()
                            .map(|part| self.symbols.intern(Sym::Helper(part))),
                        );
                        Some(inits.iter().flatten().map(|k| k.0).collect())
                    }
                    // A suspending root's poll calls no later init.
                    Helper::EntryPoll {
                        then, bang: None, ..
                    } => Some(then.iter().map(|k| k.0).collect()),
                    Helper::TestPoll { reinit, .. } => Some(reinit.clone()),
                    _ => None,
                };
                let inner = match &h {
                    Helper::CollectPoll { poll } | Helper::CheckedPoll { poll, .. } => {
                        Some((**poll).clone())
                    }
                    _ => None,
                };
                if let Some(inits) = inits {
                    helpers.push((id, h, inits));
                }
                let Some(inner) = inner else { break };
                id = self.symbols.intern(Sym::Helper(inner));
            }
        }
        let mut rebuild = Vec::new();
        for (id, h, keys) in helpers {
            let mut quiet = false;
            for key in keys {
                if self.quiet_inits.contains(&key) {
                    quiet = true;
                    continue;
                }
                let init = self.symbols.intern(Sym::Inst(key));
                if self
                    .funcs
                    .get(init.idx())
                    .and_then(Option::as_ref)
                    .is_some_and(crate::opt::does_nothing)
                {
                    self.quiet_inits.insert(key);
                    quiet = true;
                }
            }
            // Only a helper that is emitted is built again.
            if quiet && self.funcs.get(id.idx()).is_some_and(Option::is_some) {
                rebuild.push((id, h));
            }
        }
        for (id, h) in rebuild {
            let mut f = crate::rt::helper(&h, self);
            f.rebuild_callees();
            self.funcs[id.idx()] = Some(f);
        }
    }

    /// Makes each count of each function a call of its runtime function
    /// ([`Func::lower_counts`]), and each function defined from here on.
    fn lower_counts(&mut self) {
        self.counts_lowered = true;
        hd_sched::par_each_mut(&mut self.funcs, |_, f| {
            if let Some(f) = f {
                f.lower_counts();
            }
        });
    }

    /// The arity of each function, by symbol.
    fn arities(&self) -> crate::opt::Arity {
        let mut arity = vec![None; self.symbols.len()];
        for (k, f) in self.funcs.iter().enumerate() {
            if let Some(f) = f {
                arity[k] = Some((f.params.len(), f.results.len()));
            }
        }
        arity
    }

    /// Reads each top-level binding an init writes once with a constant as
    /// that constant ([`crate::opt::constants`]); whether it folded one.
    /// Every link runs it, dev too: a checked report's count hooks
    /// (`count_audit`) run in the runtime's init dispatch, before
    /// `std.rt.alloc`'s init, and its `block_of` divides by `PAGE`, which
    /// holds 65536 only once that init ran or this fold made it a constant.
    fn fold_init_constants(&mut self, session: bool, arity: &crate::opt::Arity) -> bool {
        let inits = if session || self.open_world {
            &[][..]
        } else {
            &self.facts.init_insts
        };
        let starts = if session || self.open_world {
            BTreeMap::new()
        } else {
            self.const_inits.clone()
        };
        let folded = crate::opt::constants(
            &mut self.funcs,
            &self.symbols,
            (inits, &starts),
            arity,
            &mut self.link_touched,
        );
        self.forget_folded(&folded);
        !folded.is_empty()
    }

    /// A folded binding holds a constant, a scalar or static data, which no
    /// count covers: a checked build's teardown neither releases nor zeroes
    /// it, so a program that never reads a std table pays no call for it at
    /// exit. Only a binding whose every value folded leaves
    /// [`Module::stored`], and a folded constant-initialized one needs no
    /// value back ([`Module::const_folded`]); the teardown is built again
    /// once, if emitted.
    fn forget_folded(&mut self, folded: &[Global]) {
        let mut values: hd_base::HashMap<Hash128, usize> = hd_base::HashMap::default();
        let mut constants = false;
        for g in folded {
            if let Global::Storage(h, ..) = g {
                *values.entry(*h).or_default() += 1;
                constants |= self.const_inits.contains_key(h) && self.const_folded.insert(*h);
            }
        }
        let before = self.stored.len();
        self.stored.retain(|h, s| {
            values
                .get(h)
                .is_none_or(|n| *n < s.vals.len() || s.slot.is_some())
        });
        if self.stored.len() == before && !constants {
            return;
        }
        let id = self.symbols.intern(Sym::Helper(Helper::Teardown));
        if self.funcs.get(id.idx()).is_some_and(Option::is_some) {
            let mut f = crate::rt::helper(&Helper::Teardown, self);
            f.rebuild_callees();
            self.funcs[id.idx()] = Some(f);
        }
    }

    /// The optimized pipeline's module-level rewrites after
    /// [`Self::fold_init_constants`], which `folded` reports: the local
    /// rules, count tests, block and loop cleanup, lookup tables.
    fn optimize(
        &mut self,
        session: bool,
        folded: bool,
        arity: &crate::opt::Arity,
        (store, check): (Option<&dyn crate::UnitStore>, &crate::verify::Check),
    ) -> StageResult<()> {
        if !session && !self.open_world {
            // An init's release of its binding's old value reads the
            // constant the fold just gave it. Dropping a release of a
            // value that holds no reference leaves its helper's writes
            // unreached (#1423), and so can a fold itself: a branch on a
            // folded binding that guarded the collector's only writes of
            // another. Either way the fold runs once more, so what it
            // finds does not hang on whether an init happened to release
            // anything (#2328).
            let mut dropped = false;
            for key in self.init_insts.clone() {
                let init = self.symbols.intern(Sym::Inst(key));
                dropped |= self.drop_null_releases(init);
            }
            if dropped || folded {
                self.reach();
                let folded = crate::opt::constants(
                    &mut self.funcs,
                    &self.symbols,
                    (&self.facts.init_insts, &self.const_inits),
                    arity,
                    &mut Vec::new(),
                );
                self.forget_folded(&folded);
            }
            self.skip_quiet_inits();
        }
        self.symbols.freeze();
        // The per-function work runs in segments between the
        // whole-program steps, and a release link reuses a function's
        // segments from the store while what they read is unchanged
        // ([`memo`], #2826). Each segment reads only its function, the
        // arities, the symbols and the answers of the steps before it, so
        // the functions run on the task's threads (#2383).
        let closed = !session && !self.open_world;
        let r = self.runtime;
        // Checked mode keeps every count a call, so its runtime audits them.
        let inline = self.gates.runs_phase(Phase::InlineCounts) && r.checked.is_none();
        let mut p = memo::Pipeline {
            gates: self.gates,
            check,
            arity,
            counts: crate::count_tests::Counts {
                acyclic: self.acyclic,
                known_inlined: inline,
                skipped: r.checked.map(|c| c.skipped_test),
            },
            inline,
            double: self
                .gates
                .phase_reads(Phase::FoldLocals, Flag(hd_opt::passes::flags::DOUBLE_ADD)),
            params: Vec::new(),
            free: Vec::new(),
            any_inlined: false,
        };
        let mut memo = memo::Memo::start(self, &p, store.filter(|_| closed));
        memo.enter(self, &p, memo::Seg::Locals);
        memo.run(self, &p, memo::Seg::Locals);
        check.result()?;
        // Retained fixture roots are entered by the harness, and a suspending
        // body can resume with frame-loaded arguments that no direct call site
        // supplies. Neither is closed-world input to the static-value proof.
        let body_roots = (0..=u32::MAX)
            .map(SymId)
            .zip(&self.funcs)
            .filter_map(|(id, function)| {
                function.as_ref()?;
                matches!(&*self.symbols.get(id), Sym::Part(_, Part::Body)).then_some(id)
            });
        let roots: Vec<SymId> = self
            .exports
            .iter()
            .map(|(_, id)| *id)
            .chain(self.retained.iter().copied())
            .chain(body_roots)
            .chain(
                self.vtables
                    .iter()
                    .flat_map(|(slots, _, drives)| slots.iter().chain(drives))
                    .copied(),
            )
            .collect();
        let mut values = memo.values(self, arity);
        p.params = crate::opt::solve_values(&mut values, roots);
        drop(values);
        memo.enter(self, &p, memo::Seg::Counts);
        memo.run(self, &p, memo::Seg::Counts);
        check.result()?;
        // A helper the folds above emptied leaves calls that do nothing.
        p.free = crate::opt::quiet_functions(&memo.quiet(self));
        memo.enter(self, &p, memo::Seg::Quiet);
        p.any_inlined = memo.run(self, &p, memo::Seg::Quiet);
        check.result()?;
        if p.any_inlined {
            for f in self.funcs.iter_mut().flatten() {
                f.rebuild_callees();
            }
            memo.callees(self, memo::Seg::Quiet);
            self.reach();
        }
        // Reserve the floor before workers or replay can race to intern
        // it with Tracing. Only a guard that uses it links the global.
        let _ = self.symbols.intern_global(Global::HeapFloor);
        memo.enter(self, &p, memo::Seg::Tests);
        memo.run(self, &p, memo::Seg::Tests);
        check.result()?;
        memo.callees(self, memo::Seg::Tests);
        self.reach();
        memo.enter(self, &p, memo::Seg::Rules);
        memo.run(self, &p, memo::Seg::Rules);
        check.result()?;
        // The segment lowered each function's counts.
        self.counts_lowered = true;
        memo.finish(self, &p, closed);
        check.result()
    }

    fn finish_link(
        mut self,
        session: bool,
        previous: Option<&Session>,
        store: Option<&dyn crate::UnitStore>,
    ) -> StageResult<(crate::MappedModule, Session)> {
        if self.threads && session {
            // gap: #2288. A REPL session's inputs share one unshared heap.
            return Err(NotImplemented::new(
                Stage::Link,
                "threads in a REPL session",
            ));
        }
        // Discover cancellation roots without following the cancel slots of
        // every cold frame. Once a root exists, expand those slots before
        // choosing physical layouts and cycle-collection support.
        self.cancellable = false;
        let original_runtime = self.runtime;
        // The count tests call it, after reachability is first known.
        if let Some(c) = self.runtime.checked {
            self.retain_instances(&[c.skipped_test]);
        }
        // The per-function steps of the link below read only their function,
        // the symbols and the static data, so they run on the task's threads
        // (#2392); each leaves its function the same at any thread count.
        hd_sched::par_each_mut(&mut self.funcs, |_, f| {
            let Some(f) = f else { return };
            f.origins_before_opt = f
                .origins
                .as_ref()
                .map_or_default(|os| os.iter().map(|o| f.source_origin(*o)).collect());
        });
        let mut seen = self.reached();
        self.cancellable = session
            || seen.iter().any(|s| {
                matches!(
                    &*self.symbols.get(s),
                    Sym::Helper(
                        crate::rt::Helper::CancellationRoot
                            | crate::rt::Helper::EntryCancel { .. }
                            | crate::rt::Helper::CleanupCold
                            | crate::rt::Helper::Race { part: 0, .. }
                            | crate::rt::Helper::WakerNew
                    )
                )
            });
        if self.cancellable {
            self.keep(|_, s| !matches!(s, Sym::Helper(_)));
            seen = self.reached();
        }
        // An extension can introduce cyclic objects, wakers
        // and cancellation after this base has already been initialized.
        // Closed-world absence facts are valid only for ordinary programs.
        let cyclic = session
            || (0..=u32::MAX).map(SymId).zip(&self.funcs).any(|(id, f)| {
                f.as_ref()
                    .is_some_and(|f| seen.contains(id) && cyclic_desc(f))
            });
        // Read the linked helper feature from the reached helpers rather
        // than from mutable state left by emission.
        self.fixed_allocations = session
            || seen.iter().any(|s| {
                matches!(
                    &*self.symbols.get(s),
                    Sym::Helper(
                        crate::rt::Helper::NewFixed { .. }
                            | crate::rt::Helper::NewFixedCycle { .. }
                    )
                )
            });
        self.wakers = session
            || seen.iter().any(|s| {
                matches!(
                    &*self.symbols.get(s),
                    Sym::Helper(crate::rt::Helper::WakerNew)
                )
            });
        self.idle = session
            || seen.iter().any(|s| {
                matches!(
                    &*self.symbols.get(s),
                    Sym::Helper(crate::rt::Helper::IdleHook)
                )
            });
        #[cfg(feature = "checked-report")]
        let aliases = self.runtime.report().is_some() && self.allocation_kind_reporting;
        #[cfg(not(feature = "checked-report"))]
        let aliases = false;
        self.masks = Masks::default();
        if !session && !self.open_world && !aliases {
            self.mask_glues(&seen);
        }
        let mut glues = Vec::new();
        let mut drains = Vec::new();
        for (id, f) in (0..=u32::MAX).map(SymId).zip(&self.funcs) {
            if let Some(f) = f
                && seen.contains(id)
                && recursive_glues(f, &mut glues)
            {
                drains.push(id);
            }
        }
        self.drain_glues = glues;
        // Only a body with a drain marker changes; one the program does
        // not reach goes at the next `reach`, which builds again only
        // helpers, and those after this.
        for id in drains {
            let Some(f) = self.funcs.get_mut(id.idx()).and_then(Option::as_mut) else {
                continue;
            };
            crate::work::link_rewrite();
            for k in (0..f.body.len()).rev() {
                if matches!(f.body[k], Ins::DrainGlue(_)) {
                    f.remove(k);
                }
            }
            f.rebuild_callees();
        }
        if self.fixed_allocations
            || self.wakers
            || self.idle
            || self.masks.any()
            || !self.drain_glues.is_empty()
        {
            self.keep(|_, s| !matches!(s, Sym::Helper(_)));
        }
        if !cyclic {
            let r = self.runtime;
            // No allocation takes part in cycle collection: build the
            // helpers again over the runtime's releases without hooks.
            self.acyclic = true;
            self.facts_mut().runtime = crate::Runtime {
                free: r.acyclic.free,
                release: r.acyclic.release,
                release_known: r.acyclic.release_known,
                ..r
            };
            self.keep(|_, s| !matches!(s, Sym::Helper(_)));
            // Code that calls the collector itself, as std's own tests do,
            // still needs its state: run its module init after all.
            let seen = self.reached();
            if self
                .cycle_insts
                .iter()
                .any(|k| seen.contains(self.symbols.intern(Sym::Inst(*k))))
            {
                self.facts_mut().cycle_insts.clear();
                self.keep(|_, s| !matches!(s, Sym::Helper(_)));
            }
        }
        self.reach();
        // A body as emitted, of a function the program reaches.
        let misdefined = std::mem::take(&mut self.misdefined);
        if let Some((_, e)) = (misdefined.into_iter())
            .find(|(id, _)| self.funcs.get(id.idx()).is_some_and(Option::is_some))
        {
            return Err(NotImplemented::bug(Stage::Link, e));
        }
        // A direct call of a `@cold` function goes through the function
        // table, at the callee's own signature (`annot.inline.cold`), for
        // the reason [`Func::cold_helper`] gives.
        let cold: hd_base::HashMap<SymId, SigId> = (0..=u32::MAX)
            .map(SymId)
            .zip(&self.funcs)
            .filter_map(|(id, f)| {
                let f = f.as_ref()?;
                let Sym::Inst(key) = *self.symbols.get(id) else {
                    return None;
                };
                self.cold_insts.contains(&key).then(|| {
                    let sig = self
                        .symbols
                        .intern_signature(f.params.clone(), f.results.clone());
                    (id, sig)
                })
            })
            .collect();
        // The calls this rewrites: of a cold function and of the two
        // cancellation helpers. A body that calls none, by its callee
        // edges, stays as it is.
        let mut rewritten: hd_base::HashSet<SymId> = cold.keys().copied().collect();
        rewritten.extend(
            (0..=u32::MAX)
                .map(SymId)
                .zip(&self.funcs)
                .filter(|(id, f)| {
                    f.is_some()
                        && matches!(
                            &*self.symbols.get(*id),
                            Sym::Helper(
                                crate::rt::Helper::CanCancel | crate::rt::Helper::CancellationRoot
                            )
                        )
                })
                .map(|(id, _)| id),
        );
        let (symbols, cancellable) = (&self.symbols, self.cancellable);
        hd_sched::par_each_mut(&mut self.funcs, |_, f| {
            let Some(f) = f else { return };
            debug_assert!(
                f.callees
                    == f.body
                        .iter()
                        .copied()
                        .filter_map(Func::edge)
                        .collect::<Vec<_>>(),
                "{}: callee edges out of date",
                f.name
            );
            let calls = |e: &Edge| matches!(e, Edge::Function(id) if rewritten.contains(id));
            if !f.callees.iter().any(calls) {
                return;
            }
            crate::work::link_rewrite();
            f.replay(|f, _, ins| {
                if let Ins::Call(id, anchor) = ins
                    && let Some(sig) = cold.get(&id)
                {
                    f.push(Ins::TableSlot(id));
                    f.push(Ins::CallIndirect(*sig, anchor));
                    return;
                }
                let helper = match ins {
                    Ins::Call(id, _) => match &*symbols.get(id) {
                        Sym::Helper(crate::rt::Helper::CanCancel) => 3,
                        Sym::Helper(crate::rt::Helper::CancellationRoot) => 4,
                        _ => 0,
                    },
                    _ => 0,
                };
                match helper {
                    3 => f.i32(i32::from(cancellable)),
                    4 => {}
                    _ => f.push(ins),
                }
            });
            f.rebuild_callees();
        });
        self.reach();
        let init_keys: hd_base::HashSet<_> = self.init_insts.iter().copied().collect();
        // Without the init constants fold, every binding literal stays.
        if session || self.open_world {
            self.place_literals(true);
        }
        for (id, f) in (0..=u32::MAX).map(SymId).zip(&self.funcs) {
            let Some(f) = f else { continue };
            // Constant storage can forward an init's address to another
            // function and delete the init. Keep its literal dependencies.
            if matches!(&*self.symbols.get(id), Sym::Inst(key) if init_keys.contains(key)) {
                self.data_roots.extend_from_slice(&f.data_refs);
            }
        }
        // Dev skips the optional rewrites, as Cranelift's `opt_level=none`
        // skips its egraph pass (`Context::optimize`). It still shares
        // locals: an engine frame holds each one, and without that a
        // recursion 2,310 calls deep exhausts V8's stack.
        let arity = self.arities();
        let folded = self.fold_init_constants(session, &arity);
        // The fold moved each literal's address into the reads of its
        // binding; one no code pushes now gets no static data.
        self.place_literals(false);
        let check = crate::verify::Check::new(&self.gates)?;
        let mut cache = None;
        if self.optimized() {
            self.optimize(session, folded, &arity, (store, &check))?;
        } else {
            self.lower_counts();
            // An init the fold emptied is never called, in dev as in
            // release: a module that holds only constants costs a program
            // that imports it no call. The optimized pipeline skips them
            // after its second fold.
            if !session && !self.open_world {
                self.skip_quiet_inits();
            }
            // The link shares the locals of what its units did not bring
            // shared: the helpers and shims it builds, and serial units.
            let ran: Vec<String> = (self.funcs.iter().flatten())
                .filter(|f| !f.coalesced)
                .map(|f| f.name.clone())
                .collect();
            let cx = LinkCx::new(&arity);
            for phase in Phase::of(Segment::Share) {
                hd_sched::par_each_mut(&mut self.funcs, |k, f| {
                    if let Some(f) = f {
                        link_step(phase, k, f, &cx);
                        check.after(phase, f, &arity);
                    }
                });
            }
            check.result()?;
            if let Some(store) = store.filter(|_| !session) {
                let reused = self.funcs.iter().flatten().count() - ran.len();
                drop(hd_base::trace::span("phase", || {
                    format!("link: finish ran {}, reused {reused}", ran.len())
                }));
                store.report_finished(ran, reused);
            }
            // A dev link takes each function whose input is unchanged
            // from its object cache (`objects`), but where origins are
            // tracked, which name a run's numbers, and in a count audit,
            // which instruments every body.
            #[cfg(feature = "checked-report")]
            let audit = self.count_audit;
            #[cfg(not(feature = "checked-report"))]
            let audit = false;
            if let Some(store) = store
                && !session
                && previous.is_none()
                && !self.open_world
                && !self.track_origins
                && !audit
            {
                cache = objects::Cache::start(&self, store, &original_runtime);
            }
        }
        // The signatures wide lowering lowers, as the steps find them:
        // before a hit's function, whose own is lowered, takes its place.
        let mut wide = cache.as_ref().map(|_| crate::wide::signatures(&self.funcs));
        let done = cache
            .as_mut()
            .map_or_else(Vec::new, |c| c.install(&mut self.funcs));
        let done = |k: usize| done.get(k).copied().unwrap_or(false);
        let data = &self.data;
        let static_bytes = |at, len| {
            if session {
                None
            } else {
                crate::static_data::read(data, at, len)
            }
        };
        // Wide storage introduces a frame fill after the ordinary lowering.
        // Its only new scalar scratch is bounded; all earlier scratch locals
        // participate in wide lowering with the body's other locals.
        for phase in Phase::of(Segment::Lower) {
            if phase == Phase::WideLower {
                let sig = wide
                    .take()
                    .unwrap_or_else(|| crate::wide::signatures(&self.funcs));
                crate::wide::lower(&mut self.funcs, &self.exports, &self.symbols, &sig, &done)?;
            } else {
                let cx = LinkCx {
                    static_bytes: &static_bytes,
                    ..LinkCx::new(&arity)
                };
                hd_sched::par_each_mut(&mut self.funcs, |k, f| {
                    if let Some(f) = f.as_mut().filter(|_| !done(k)) {
                        link_step(phase, k, f, &cx);
                    }
                });
            }
            if check.on() {
                let arity = self.symbols.call_arities(&self.funcs);
                for (k, f) in self.funcs.iter().enumerate() {
                    if let Some(f) = f.as_ref().filter(|_| !done(k)) {
                        check.after(phase, f, &arity);
                    }
                }
                check.result()?;
            }
        }
        if self.runtime.checked.is_none() && !session {
            self.call_retains_directly();
        }
        let inlined = if session {
            Default::default()
        } else {
            self.inline_leaves(&original_runtime, &|id| {
                cache.as_ref().and_then(|c| c.known(id.idx()))
            })
        };
        #[cfg(feature = "checked-report")]
        let mut count_sites = hd_base::wire::Writer::default();
        #[cfg(feature = "checked-report")]
        if let Some(c) = self.runtime.report()
            && self.count_audit
        {
            let r = self.runtime;
            count_sites.u8(1);
            let mut next = 1;
            for f in self.funcs.iter_mut().flatten() {
                crate::count_audit::instrument(f, &r, c.count_audit, &mut next, &mut count_sites);
            }
        }
        if let Some(previous) = previous {
            // Wide lowering can introduce helpers; discover them before
            // translating every old target to its imported ABI.
            self.reach();
            self.import_session(previous)?;
        }
        // Wide lowering can change signatures and add helpers: read the
        // final ones for the stack heights of rule 18, an optional rewrite.
        let finals = Phase::of(Segment::Final).any(|p| self.gates.runs_phase(p));
        let arity = if finals || check.on() {
            self.symbols.call_arities(&self.funcs)
        } else {
            Vec::new()
        };
        // The calls the IR marked become tail calls where nothing follows
        // them, after the last pass that edits code (`crate::tail`).
        let marked = self.funcs.iter().flatten().any(|f| {
            f.body
                .iter()
                .any(|i| matches!(i, Ins::Call(_, s) | Ins::CallIndirect(_, s) if s.tail))
        });
        let results: Vec<Option<Vec<Val>>> = if marked {
            (self.funcs.iter())
                .map(|f| f.as_ref().map(|f| f.results.clone()))
                .collect()
        } else {
            Vec::new()
        };
        let symbols = &self.symbols;
        let results = |ins: &Ins| match *ins {
            Ins::Call(id, _) => match &*symbols.get(id) {
                Sym::Import(im) => Some(im.results.clone()),
                _ => results.get(id.idx()).cloned().flatten(),
            },
            Ins::CallIndirect(sig, _) => Some(symbols.signature(sig).1.clone()),
            _ => None,
        };
        let cx = LinkCx {
            results: &results,
            ..LinkCx::new(&arity)
        };
        for seg in [Segment::Final, Segment::Tail] {
            let phases: Vec<Phase> = Phase::of(seg)
                .filter(|&p| self.gates.runs_phase(p) && (p != Phase::TailCalls || marked))
                .collect();
            if phases.is_empty() {
                continue;
            }
            hd_sched::par_each_mut(&mut self.funcs, |k, f| {
                if let Some(f) = f.as_mut().filter(|_| !done(k)) {
                    for &phase in &phases {
                        link_step(phase, k, f, &cx);
                        check.after(phase, f, &arity);
                    }
                }
            });
            check.result()?;
        }
        // Wide lowering rebuilds each body's callees from its final code.
        // Calls removed by local/count optimization no longer keep helpers.
        self.reach();
        // Each body's code, encoded once, with what only the link numbers
        // left to relocations: folding, the table and the code section
        // read these, not the instructions (`object`).
        let objects: Vec<Option<object::Object>> = {
            let cx = object::Cx {
                track_origins: self.track_origins,
                symbols: &self.symbols,
                runtime: &self.runtime,
                original_runtime: &original_runtime,
            };
            (0..=u32::MAX)
                .map(SymId)
                .zip(&self.funcs)
                .map(|(s, f)| {
                    if let Some(o) = cache.as_mut().and_then(|c| c.take_object(s.idx())) {
                        return Ok(Some(o));
                    }
                    f.as_ref().map(|f| object::encode(s, f, &cx)).transpose()
                })
                .collect::<StageResult<_>>()?
        };
        if let Some(cache) = cache {
            cache.finish(&self, &objects, (&inlined.0, &inlined.1))?;
        }
        // Every import and global a body names; imports come first.
        let mut import_ids = Reached::default();
        let mut imports = Vec::new();
        // Keep the resolved import, not just the symbol whose kind proved it.
        // Each body edge checks one bit; only distinct imports are cloned.
        let mut import = |id| {
            if let Sym::Import(im) = &*self.symbols.get(id)
                && import_ids.insert(id)
            {
                imports.push(im.clone());
            }
        };
        let mut globals: BTreeSet<Global> = BTreeSet::new();
        for o in objects.iter().flatten() {
            for id in &o.drains {
                import(*id);
            }
            for r in &o.relocs {
                match r.kind {
                    object::Kind::Call { to, .. }
                    | object::Kind::TableSlot { to, .. }
                    | object::Kind::Glue { to, .. }
                    | object::Kind::Descriptor { to, .. } => import(to),
                    object::Kind::GlobalGet(g) | object::Kind::GlobalSet(g) => {
                        globals.insert(self.symbols.global(g));
                    }
                    object::Kind::Static(_)
                    | object::Kind::Static64(_)
                    | object::Kind::Indirect { .. }
                    | object::Kind::VTable(_) => {}
                }
            }
        }
        // An earlier module may supply an export or a vtable entry even
        // when no new body calls it directly.
        if previous.is_some() {
            for id in self.exports.iter().map(|(_, id)| id).chain(
                self.vtables
                    .iter()
                    .flat_map(|(slots, _, drives)| slots.iter().chain(drives)),
            ) {
                import(*id);
            }
        }
        if session {
            globals.extend([Global::Stack, Global::StackLimit]);
        }
        let stack = globals.contains(&Global::Stack);
        let imports = hd_base::btree_set(imports);
        let mut index = Numbers::new();
        let mut next = 0u32;
        for im in &imports {
            index.insert(self.symbols.intern(Sym::Import(im.clone())), next);
            next += 1;
        }
        let undefined = |s: &SymId| {
            NotImplemented::bug(
                Stage::Link,
                format!(
                    "the linear backend names an undefined function {:?}",
                    *self.symbols.get(*s)
                ),
            )
        };
        // Resolve definitions once. Every later linker pass receives the
        // function together with its symbol; missing bodies are link errors.
        let mut defined: Vec<_> = std::mem::take(&mut self.inst_order)
            .into_iter()
            .map(|id| {
                self.funcs
                    .get(id.idx())
                    .and_then(Option::as_ref)
                    .map(|f| (id, f))
                    .ok_or_else(|| undefined(&id))
            })
            .collect::<StageResult<_>>()?;
        let mut helpers: Vec<_> = (0..=u32::MAX)
            .map(SymId)
            .zip(&self.funcs)
            .filter_map(|(id, f)| {
                let f = f.as_ref()?;
                matches!(&*self.symbols.get(id), Sym::Helper(_)).then_some((id, f))
            })
            .collect();
        helpers.sort_stable_by(|(a, _), (b, _)| self.symbols.cmp(*a, *b));
        defined.extend(helpers);
        // Identical bodies fold into one (`fold::folds`), with or without
        // origins, so both builds write the same bytes. A REPL session
        // links against earlier inputs' numbering, and a count audit
        // reports each instance's counts by itself.
        #[cfg(feature = "checked-report")]
        let audit = self.count_audit;
        #[cfg(not(feature = "checked-report"))]
        let audit = false;
        let folded = if session || previous.is_some() || audit {
            Vec::new()
        } else {
            fold::folds(&defined, &objects)
        };
        if !folded.is_empty() {
            let gone: hd_base::HashSet<SymId> = folded.iter().map(|&(s, _)| s).collect();
            defined.retain(|(s, _)| !gone.contains(s));
        }
        for &(s, _) in &defined {
            index.insert(s, next);
            next += 1;
        }
        for &(s, rep) in &folded {
            index.insert(s, index[&rep]);
        }
        // A shared heap's start function follows every other function.
        let heap_init = next;
        // The function table: every function a slot or a vtable names,
        // release glues first, then the rest in the order first named.
        let mut slots: Vec<u32> = Vec::new();
        let table_start = previous.map_or(0, |p| p.table_len);
        let mut slot_of = Numbers::new();
        let mut descriptor_origins = BTreeMap::new();
        let mut descriptors: BTreeMap<(SymId, DescriptorKey), u32> = BTreeMap::new();
        if let Some(previous) = previous {
            for (symbol, export) in &previous.functions {
                let imported = self.symbols.intern(Sym::Import(Import::new(
                    &format!("hd:session:{}", export.module),
                    &export.name,
                    &export.params,
                    &export.results,
                )));
                descriptor_origins.insert(imported, symbol.clone());
            }
            for (symbol, slot) in &previous.table_slots {
                let Some(export) = previous.functions.get(symbol) else {
                    continue;
                };
                let imported = self.symbols.intern(Sym::Import(Import::new(
                    &format!("hd:session:{}", export.module),
                    &export.name,
                    &export.params,
                    &export.results,
                )));
                slot_of.insert(imported, *slot);
                descriptor_origins.insert(imported, symbol.clone());
            }
            for ((symbol, key), slot) in &previous.descriptor_slots {
                let Some(export) = previous.functions.get(symbol) else {
                    continue;
                };
                let imported = self.symbols.intern(Sym::Import(Import::new(
                    &format!("hd:session:{}", export.module),
                    &export.name,
                    &export.params,
                    &export.results,
                )));
                descriptor_origins.insert(imported, symbol.clone());
                descriptors.insert((imported, *key), *slot);
            }
        }
        let mut slot = |s: &SymId, slots: &mut Vec<u32>| -> StageResult<u32> {
            if let Some(k) = slot_of.get(*s) {
                return Ok(*k);
            }
            let f = *index.get(*s).ok_or_else(|| undefined(s))?;
            let k = table_start + u32::try_from(slots.len()).expect("table");
            slots.push(f);
            slot_of.insert(*s, k);
            Ok(k)
        };
        // Release glues take the table's first slots, before vtables,
        // closures and cold helpers: a descriptor word's glue field
        // (§23.4) then bounds only the count of distinct glues, and the
        // rest of the table is unbounded. A checked build gives each
        // descriptor its own alias slot, which names its allocation kind.
        #[cfg(feature = "checked-report")]
        let checked = self.runtime.report().is_some() && self.allocation_kind_reporting;
        #[cfg(not(feature = "checked-report"))]
        let checked = false;
        // The largest glue field value a descriptor word holds.
        let mut glue_top = 0;
        let object_of = |s: SymId| objects.get(s.idx()).and_then(Option::as_ref);
        for (s, _) in &defined {
            for r in object_of(*s).map_or(&[][..], |o| &o.relocs) {
                let (t, key) = match r.kind {
                    object::Kind::Glue { to, .. } if !checked => {
                        glue_top = glue_top.max(slot(&to, &mut slots)? + 1);
                        continue;
                    }
                    object::Kind::Glue { to, .. } => (to, DescriptorKey::default()),
                    object::Kind::Descriptor { to, key, .. } => (to, key),
                    _ => continue,
                };
                let k = descriptor_slot(t, key, table_start, &index, &mut slots, &mut descriptors)?;
                glue_top = glue_top.max(k + 1);
            }
        }
        assert!(
            glue_top <= GLUE,
            "{} release glues after a table prefix of {table_start} need a descriptor glue \
             field of {glue_top}, past its limit of {GLUE}; each type layout an \
             allocation names in its descriptor word (`rt::push_desc`) has one glue, and checked \
             descriptors add aliases",
            slots.len()
        );
        // Every vtable's offset in theirs first, one `i32` slot index
        // each: a reserved handle vtable (`Module::vtable_reserve`) is
        // numbered before its parents.
        let mut vtable_at = Vec::with_capacity(self.vtables.len());
        let mut at = 0;
        let dead = self.dead_fn_objects();
        for (k, v) in self.vtables.iter().enumerate() {
            if dead.contains(&k) {
                vtable_at.push(0);
                continue;
            }
            // A static closure object's zero count and descriptor.
            if self.fn_objects.contains(&k) {
                at += 8;
            }
            vtable_at.push(at);
            // One 4-byte word per slot, parent and drive slot.
            for _ in v.0.iter().chain(&v.2) {
                at += 4;
            }
            for _ in &v.1 {
                at += 4;
            }
        }
        // The data symbols' addresses, now that no pass adds data, with
        // the vtables' between the other packages' data and the root's. A
        // session extension places only the data its own functions and
        // bindings reach: the rest was asked for by code it imports, whose
        // module holds that data already.
        let keep = previous.map(|previous| {
            let bindings = globals.iter().filter_map(|g| match g {
                Global::Binding(key) if !previous.globals.contains_key(g) => {
                    self.binding_slots.get(key).copied()
                }
                _ => None,
            });
            let code = defined.iter().flat_map(|(_, f)| {
                f.body
                    .iter()
                    .flat_map(|ins| match ins {
                        Ins::Static(at) => [Some(*at), None],
                        Ins::Static64(words) => words.map(Some),
                        _ => [None, None],
                    })
                    .flatten()
                    .chain(f.data_refs.iter().copied())
                    .chain(f.statics.iter().flatten().copied())
            });
            crate::static_data::reached(&self.data, bindings.chain(code))
        });
        let mut layout = crate::static_data::lay_out(&self.data, at, keep.as_deref());
        for (k, at) in vtable_at.iter_mut().enumerate() {
            if !dead.contains(&k) {
                *at += layout.gap;
            }
        }
        let mut data_relocations = Vec::new();
        if previous.is_some() {
            data_relocations.extend_from_slice(&layout.pointers);
        }
        for (k, (v, &at)) in self.vtables.iter().zip(&vtable_at).enumerate() {
            if dead.contains(&k) {
                continue;
            }
            // A static closure object's zero count and descriptor precede
            // it, zeros already.
            let mut word = (at - STATIC_BASE) as usize;
            let mut write = |value: u32| {
                layout.bytes[word..word + 4].copy_from_slice(&value.to_le_bytes());
                word += 4;
                word - 4
            };
            for s in &v.0 {
                write(slot(s, &mut slots)?);
            }
            for p in &v.1 {
                let word = write(vtable_at[*p]);
                if previous.is_some() {
                    // ruled out: static data stays below `PENDING`
                    // (`static_data::lay_out`).
                    data_relocations.push(u32::try_from(word).expect("data relocation"));
                }
            }
            for s in &v.2 {
                write(slot(s, &mut slots)?);
            }
        }
        // Resolve every other body slot, so the table is complete before
        // encoding.
        for (s, _) in &defined {
            for r in object_of(*s).map_or(&[][..], |o| &o.relocs) {
                if let object::Kind::TableSlot { to, .. } = r.kind {
                    slot(&to, &mut slots)?;
                }
            }
        }
        // ruled out: static data stays below `PENDING` (`static_data::lay_out`).
        let static_end = STATIC_BASE + u32::try_from(layout.bytes.len()).expect("static data");
        let stack_base = static_end.next_multiple_of(8);
        let heap_base = stack_base.saturating_add(if stack { STACK_PAGES << 16 } else { 0 }) & !7;
        if previous.is_some() {
            globals.insert(Global::SessionData);
        }
        let imported_global = |g: &Global| {
            previous.is_some_and(|p| *g == Global::SessionData || p.globals.contains_key(g))
        };
        let ordered_globals: Vec<_> = globals
            .iter()
            .filter(|g| imported_global(g))
            .chain(globals.iter().filter(|g| !imported_global(g)))
            .copied()
            .collect();
        let gindex = hd_base::btree_map((0..=u32::MAX).zip(&ordered_globals).map(|(k, g)| (*g, k)));

        let mut mapped_functions = Vec::new();
        let mut types = TypeSection::new();
        let mut type_of: hd_base::HashMap<(Vec<Val>, Vec<Val>), u32> = hd_base::HashMap::default();
        let mut ty = |params: &[Val], results: &[Val], types: &mut TypeSection| {
            let key = (params.to_vec(), results.to_vec());
            if let Some(t) = type_of.get(&key) {
                return *t;
            }
            let t = u32::try_from(type_of.len()).expect("types");
            types.ty().function(
                params.iter().map(|v| v.wasm()),
                results.iter().map(|v| v.wasm()),
            );
            type_of.insert(key, t);
            t
        };
        let mut import_sec = ImportSection::new();
        for im in &imports {
            let t = ty(&im.params, &im.results, &mut types);
            import_sec.import(&im.module, &im.name, EntityType::Function(t));
        }
        if self.threads {
            import_sec.import(
                "hd:rt",
                "heap",
                EntityType::Memory(shared_heap(self.target)),
            );
        }
        if let Some(previous) = previous {
            for g in ordered_globals.iter().filter(|g| imported_global(g)) {
                let (module, name, mutable) = if *g == Global::SessionData {
                    ("hd:session".to_owned(), "data".to_owned(), false)
                } else {
                    let export = &previous.globals[g];
                    (
                        format!("hd:session:{}", export.module),
                        export.name.clone(),
                        *g != Global::HeapFloor,
                    )
                };
                import_sec.import(
                    &module,
                    &name,
                    EntityType::Global(GlobalType {
                        val_type: g.val(self.target).wasm(),
                        mutable,
                        shared: false,
                    }),
                );
            }
            for name in ["hd.session.heap", "hd.x"] {
                import_sec.import(
                    "hd:session:0",
                    name,
                    EntityType::Memory(MemoryType {
                        minimum: 1,
                        maximum: None,
                        memory64: false,
                        shared: false,
                        page_size_log2: None,
                    }),
                );
            }
            import_sec.import(
                "hd:session:0",
                "hd.session.table",
                EntityType::Table(TableType {
                    element_type: RefType::FUNCREF,
                    table64: false,
                    minimum: 0,
                    maximum: None,
                    shared: false,
                }),
            );
        }
        let mut funcs = FunctionSection::new();
        let mut code = CodeSection::new();
        let mut names = NameMap::new();
        let mut lines: Vec<(u32, Vec<(u32, u32)>)> = Vec::new();
        let (mut frames, mut paths) = (Vec::new(), Paths::default());
        for im in &imports {
            names.append(
                index[&self.symbols.intern(Sym::Import(im.clone()))],
                &format!("{}/{}", im.module, im.name),
            );
        }
        // A helper name that several helpers share, at different
        // arguments, takes its place among them as a suffix. An instance
        // keeps its item's `path#sub`, which a panic's frames read.
        let mut seen: hd_base::HashMap<&str, u32> = hd_base::HashMap::default();
        for (_, f) in &defined {
            *seen.entry(f.name.as_str()).or_default() += 1;
        }
        let mut taken: hd_base::HashMap<&str, u32> = hd_base::HashMap::default();
        let mut own: Vec<(u32, String)> = Vec::new();
        // A session's static address adds its segment's base, which only
        // the run knows; each instruction maps to the origin of the one it
        // stands for.
        let session_base = previous.map(|_| gindex[&Global::SessionData]);
        let target = self.facts.target;
        for (s, f) in &defined {
            let name = if f.name.starts_with("rt:") && seen[f.name.as_str()] > 1 {
                let k = taken.entry(f.name.as_str()).or_default();
                *k += 1;
                format!("{}#{}", f.name, *k - 1)
            } else {
                f.name.clone()
            };
            funcs.function(ty(&f.params, &f.results, &mut types));
            if let Some(raw) = &f.raw {
                assert!(f.locals.is_empty() && f.body.is_empty());
                own.push((index[s], name));
                code.raw(raw);
                continue;
            }
            let o = object_of(*s).ok_or_else(|| undefined(s))?;
            let linked = object::link(o, self.track_origins, f.origin_root, |kind, sink| {
                use object::Kind;
                let op = match kind {
                    Kind::Call { to, site, .. } => {
                        let callee = *index.get(to).ok_or_else(|| undefined(&to))?;
                        if site.tail {
                            WasmInstruction::ReturnCall(callee)
                        } else {
                            WasmInstruction::Call(callee)
                        }
                    }
                    Kind::GlobalGet(g) => {
                        WasmInstruction::GlobalGet(gindex[&self.symbols.global(g)])
                    }
                    Kind::GlobalSet(g) => {
                        WasmInstruction::GlobalSet(gindex[&self.symbols.global(g)])
                    }
                    Kind::Glue { to, plus }
                    | Kind::TableSlot { to, plus }
                    | Kind::Descriptor { to, plus, .. } => {
                        // Resolve every symbolic table constant before
                        // folding its addend, including allocation-kind
                        // descriptors.
                        let key = match kind {
                            Kind::Descriptor { key, .. } => Some(key),
                            Kind::Glue { .. } if checked => Some(DescriptorKey::default()),
                            _ => None,
                        };
                        let k = if let Some(key) = key {
                            descriptor_slot(
                                to,
                                key,
                                table_start,
                                &index,
                                &mut slots,
                                &mut descriptors,
                            )?
                        } else {
                            slot(&to, &mut slots)?
                        };
                        WasmInstruction::I32Const(k.wrapping_add(plus).cast_signed())
                    }
                    Kind::Static(at) => {
                        let at = layout.resolve(at);
                        if let Some(base) = session_base {
                            sink.ops(session_address(target, base, at), true);
                            return Ok(());
                        }
                        address_const(target, at)
                    }
                    Kind::Static64(words) => {
                        let Some(base) = session_base else {
                            let [lo, hi] = words.map(|at| layout.resolve(at));
                            let value = u64::from(hi) << 32 | u64::from(lo);
                            sink.ops([WasmInstruction::I64Const(value.cast_signed())], true);
                            return Ok(());
                        };
                        // Each word, widened, the address's from the base.
                        for (k, &w) in words.iter().enumerate() {
                            let ops = match Word::from(w) {
                                // ruled out: a Wasm64 session's pair. Two
                                // words pack only into a Wasm32 `i64`.
                                Word::Static(at) => {
                                    session_address(target, base, layout.resolve(at))
                                }
                                Word::Number(n) => vec![WasmInstruction::I32Const(n)],
                            };
                            let shift = [
                                WasmInstruction::I64Const(32),
                                WasmInstruction::I64Shl,
                                WasmInstruction::I64Or,
                            ];
                            let widen = std::iter::once(WasmInstruction::I64ExtendI32U);
                            let ops = ops
                                .into_iter()
                                .chain(widen)
                                .chain(shift.into_iter().filter(|_| k == 1));
                            sink.ops(ops, k == 0);
                        }
                        return Ok(());
                    }
                    Kind::Indirect { sig, site } => {
                        let signature = self.symbols.signature(sig);
                        let type_index = ty(&signature.0, &signature.1, &mut types);
                        if site.tail {
                            WasmInstruction::ReturnCallIndirect {
                                type_index,
                                table_index: 0,
                            }
                        } else {
                            WasmInstruction::CallIndirect {
                                type_index,
                                table_index: 0,
                            }
                        }
                    }
                    Kind::VTable(k) => {
                        if let Some(base) = session_base {
                            sink.ops(session_address(target, base, vtable_at[k]), true);
                            return Ok(());
                        }
                        address_const(target, vtable_at[k])
                    }
                };
                sink.ops([op], true);
                Ok(())
            })?;
            let (mut map, mut kept) = (vec![None; f.inlined.len()], Vec::new());
            let rows: Vec<(u32, u32)> = (linked.rows.iter())
                .map(|&(at, a)| (at, reach(a, &f.inlined, &mut map, &mut kept, &mut paths)))
                .collect();
            if self.track_origins {
                let mut origin = crate::FunctionOrigins {
                    index: index[s],
                    name: name.clone(),
                    item: f.origin_item.clone(),
                    type_args: f.origin_args.clone(),
                    before_opt: f.origins_before_opt.clone(),
                    counts: linked.counts,
                    instructions: linked.mapped,
                    locals: Vec::new(),
                    statics: Vec::new(),
                    globals: Vec::new(),
                };
                function_origin(
                    &self,
                    f,
                    &index,
                    &gindex,
                    (&layout, &vtable_at),
                    &mut origin,
                )?;
                mapped_functions.push(origin);
            }
            code.raw(&linked.bytes);
            own.push((index[s], name));
            if !rows.is_empty() {
                lines.push((index[s], rows));
            }
            if !kept.is_empty() {
                frames.push((index[s], kept));
            }
        }
        let mut tables = TableSection::new();
        let mut elements = ElementSection::new();
        // A `call_indirect` needs the table even when nothing fills it, as
        // release glue's does in a program whose objects hold no counted
        // reference.
        let indirect = (objects.iter().flatten())
            .any(|o| (o.relocs.iter()).any(|r| matches!(r.kind, object::Kind::Indirect { .. })));
        let table = session || indirect || !slots.is_empty();
        if table && previous.is_none() {
            let n = u64::try_from(slots.len()).expect("table");
            tables.table(TableType {
                element_type: RefType::FUNCREF,
                table64: false,
                minimum: n,
                maximum: if session { None } else { Some(n) },
                shared: false,
            });
        }
        if !slots.is_empty() {
            elements.active(
                None,
                &ConstExpr::i32_const(table_start.cast_signed()),
                Elements::Functions(slots.as_slice().into()),
            );
        }
        let mut memories = MemorySection::new();
        // Memory 0: the heap, whose first pages hold static data. A shared
        // one is the import, which its start function grows.
        let heap_pages = heap_base.div_ceil(1 << 16).max(1);
        if !self.threads {
            memories.memory(MemoryType {
                minimum: u64::from(heap_pages),
                maximum: None,
                memory64: self.target.memory64(),
                shared: false,
                page_size_log2: None,
            });
        }
        // Memory 1: the exchange buffer, grown by the host's results.
        memories.memory(MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut global_sec = GlobalSection::new();
        for g in globals.iter().filter(|g| !imported_global(g)) {
            let v = g.val(self.target);
            let init = match (g, v) {
                (Global::Binding(key), _) => {
                    let at = layout.resolve(self.binding_slots[key]);
                    if previous.is_some() {
                        ConstExpr::extended([
                            WasmInstruction::GlobalGet(gindex[&Global::SessionData]),
                            WasmInstruction::I32Const((at - STATIC_BASE).cast_signed()),
                            WasmInstruction::I32Add,
                        ])
                    } else {
                        crate::static_data::heap_offset(self.target, at)
                    }
                }
                (Global::Storage(h, 0, _), v)
                    if let Some(&(_, bits, _)) = self.const_inits.get(h) =>
                {
                    const_value(v, bits)
                }
                // Round the exclusion bound down, never the heap itself.
                // AArch64 can compare a 12-bit immediate shifted by 12.
                // The last partial 4 KiB of static data or stack may reach
                // the helper, which checks ownership independently.
                // An extension without an imported floor may see earlier
                // allocations, so only null can be excluded there.
                (Global::HeapFloor, _) => crate::static_data::heap_offset(
                    self.target,
                    if previous.is_some() {
                        1
                    } else {
                        (heap_base & !0xfff).max(1)
                    },
                ),
                (Global::HeapTop, _) => crate::static_data::heap_offset(self.target, heap_base),
                (Global::HeapEnd, _) => {
                    crate::static_data::heap_offset(self.target, heap_pages << 16)
                }
                (Global::Stack, _) => crate::static_data::heap_offset(self.target, heap_base),
                (Global::StackLimit, _) => crate::static_data::heap_offset(self.target, stack_base),
                (_, Val::I32) => ConstExpr::i32_const(0),
                (_, Val::I64) => ConstExpr::i64_const(0),
                (_, Val::F32) => ConstExpr::f32_const(wasm_encoder::Ieee32::from(0.0)),
                (_, Val::F64) => ConstExpr::f64_const(wasm_encoder::Ieee64::from(0.0)),
                (_, Val::V128) => ConstExpr::v128_const(0),
            };
            global_sec.global(
                GlobalType {
                    val_type: v.wasm(),
                    mutable: *g != Global::HeapFloor,
                    shared: false,
                },
                &init,
            );
        }
        let mut exports = ExportSection::new();
        for (name, s) in &self.exports {
            exports.export(
                name,
                ExportKind::Func,
                *index.get(*s).ok_or_else(|| undefined(s))?,
            );
        }
        if !self.release()
            && let Some(index) = gindex.get(&Global::AllPolls)
        {
            exports.export("hd.all_polls", ExportKind::Global, *index);
        }
        if let Some(index) = gindex.get(&Global::HeldLocks) {
            exports.export("hd.held_locks", ExportKind::Global, *index);
        }
        exports.export("hd.x", ExportKind::Memory, BUF);
        // A C provider's host reads its pointer arguments in the heap
        // (`module.host.package.c-references`), as the count audit does,
        // and a test runner reads a property case's draw buffer there,
        // after a trap too (`std-testing.runner.buffer`).
        #[cfg(feature = "checked-report")]
        let report = self.runtime.report().is_some();
        #[cfg(not(feature = "checked-report"))]
        let report = false;
        let property = imports.iter().any(|im| im.module == "hd:TestExecution");
        // A native provider reads the references a call lends it there
        // too (`module.host.package.native-references`).
        if report || property || self.lends() {
            exports.export("hd.heap", ExportKind::Memory, HEAP);
        }
        let mut manifest = previous.cloned().unwrap_or_default();
        let module_number = manifest.modules;
        if session {
            manifest.modules += 1;
        }
        if session {
            exports.export("hd.session.heap", ExportKind::Memory, HEAP);
            exports.export("hd.session.table", ExportKind::Table, 0);
            for (s, f) in &defined {
                if self.input_entries.contains(s) {
                    continue;
                }
                let name = format!("hd.session.f.{}", index[s]);
                exports.export(&name, ExportKind::Func, index[s]);
                manifest.functions.insert(
                    self.symbols.get(*s).clone(),
                    SessionFunction {
                        module: module_number,
                        name,
                        params: f.params.clone(),
                        results: f.results.clone(),
                    },
                );
            }
            for (g, index) in gindex.iter().filter(|(g, _)| !imported_global(g)) {
                let name = format!("hd.session.g.{index}");
                exports.export(&name, ExportKind::Global, *index);
                manifest.globals.insert(
                    *g,
                    SessionGlobal {
                        module: module_number,
                        name,
                    },
                );
            }
            for (s, _) in &defined {
                if let Some(index) = slot_of.get(*s) {
                    manifest
                        .table_slots
                        .insert(self.symbols.get(*s).clone(), *index);
                }
            }
            for ((s, key), slot) in &descriptors {
                let symbol = descriptor_origins
                    .get(s)
                    .cloned()
                    .unwrap_or_else(|| self.symbols.get(*s).clone());
                manifest.descriptor_slots.insert((symbol, *key), *slot);
            }
        }
        manifest.table_len = table_start + u32::try_from(slots.len()).expect("table");
        // O(R log A) for R retained static references and A allocations.
        // Addresses remain fixed; only unreachable initialization bytes go.
        for at in self
            .data_roots
            .iter()
            .chain(self.funcs.iter().flatten().flat_map(|f| &f.data_refs))
        {
            // A session extension's root of data it left out
            // (`static_data::reached`) marks nothing.
            if let Some(at) = layout.placed(*at) {
                crate::static_data::mark(&mut layout.chunks, at);
            }
        }
        crate::static_data::mark_pointed(&mut layout.chunks, &layout.bytes, &layout.pointers);
        let data = if session {
            let mut data = DataSection::new();
            if !layout.bytes.is_empty() {
                data.active(
                    HEAP,
                    &if previous.is_some() {
                        ConstExpr::global_get(gindex[&Global::SessionData])
                    } else {
                        crate::static_data::heap_offset(self.target, STATIC_BASE)
                    },
                    layout.bytes.iter().copied(),
                );
            }
            data
        } else if self.threads {
            let ranges = crate::static_data::segments(&layout.bytes, &layout.chunks, &mut || {});
            funcs.function(ty(&[], &[], &mut types));
            code.function(&heap_start(&ranges, heap_pages, self.target));
            own.push((heap_init, "rt:heap_init".to_owned()));
            crate::static_data::write(&layout.bytes, &ranges, true, self.target)
        } else {
            crate::static_data::section(&layout.bytes, &layout.chunks, &mut || {}, self.target)
        };
        let mut module = wasm_encoder::Module::new();
        module.section(&wasm_encoder::CustomSection {
            name: hd_host_abi::schema::BUILD_SECTION.into(),
            data: std::borrow::Cow::Borrowed(if self.optimized() { &[1, 1] } else { &[1, 0] }),
        });
        if self.threads && self.target.memory64() {
            module.section(&wasm_encoder::CustomSection {
                name: MEMORY64_SECTION.into(),
                data: std::borrow::Cow::Borrowed(&[]),
            });
        }
        for (name, data) in self.package_sections()? {
            module.section(&wasm_encoder::CustomSection {
                name: name.into(),
                data: data.into(),
            });
        }
        if session {
            let mut metadata = Vec::new();
            for value in [
                1,
                module_number,
                // ruled out: static data stays below `PENDING`
                // (`static_data::lay_out`).
                u32::try_from(layout.bytes.len()).expect("session data"),
                manifest.table_len,
                u32::try_from(data_relocations.len()).expect("data relocations"),
            ] {
                metadata.extend_from_slice(&value.to_le_bytes());
            }
            for offset in data_relocations {
                metadata.extend_from_slice(&offset.to_le_bytes());
            }
            module.section(&wasm_encoder::CustomSection {
                name: "hd.session".into(),
                data: metadata.into(),
            });
        }
        module.section(&types);
        if !imports.is_empty() || previous.is_some() || self.threads {
            module.section(&import_sec);
        }
        module.section(&funcs);
        if table && previous.is_none() {
            module.section(&tables);
        }
        if previous.is_none() {
            module.section(&memories);
        }
        if globals.iter().any(|g| !imported_global(g)) {
            module.section(&global_sec);
        }
        module.section(&exports);
        if self.threads {
            module.section(&wasm_encoder::StartSection {
                function_index: heap_init,
            });
        }
        if !slots.is_empty() {
            module.section(&elements);
        }
        if self.threads {
            module.section(&wasm_encoder::DataCountSection { count: data.len() });
        }
        module.section(&code);
        if !data.is_empty() {
            module.section(&data);
        }
        if !lines.is_empty() {
            module.section(&line_table(&lines));
        }
        if self.release() {
            module.section(&compact_names(&own));
        } else {
            for (f, name) in &own {
                names.append(*f, name);
            }
            let mut name_sec = NameSection::new();
            name_sec.functions(&names);
            module.section(&name_sec);
        }
        #[cfg(feature = "checked-report")]
        if self.runtime.report().is_some() {
            let mut data = vec![1];
            let mut descriptors: Vec<_> = descriptors.iter().collect();
            descriptors.sort_stable_by(|((a, ka), _), ((b, kb), _)| {
                self.symbols.cmp(*a, *b).then_with(|| ka.cmp(kb))
            });
            for descriptor in descriptors
                .into_iter()
                .map(|((_, key), slot)| (slot + 1, key.kind))
            {
                if !manifest.descriptors.contains(&descriptor) {
                    manifest.descriptors.push(descriptor);
                }
            }
            // Counts survive across epochs. Every new module's catalog
            // therefore includes descriptors from the initialized prefix.
            for (id, kind) in &manifest.descriptors {
                data.extend_from_slice(&id.to_le_bytes());
                data.push(*kind);
            }
            module.section(&wasm_encoder::CustomSection {
                name: "hd.cycles".into(),
                data: data.into(),
            });
        }
        #[cfg(feature = "checked-report")]
        if !count_sites.bytes.is_empty() {
            module.section(&wasm_encoder::CustomSection {
                name: "hd.count.anchors".into(),
                data: count_sites.bytes.into(),
            });
        }
        // Last, so that `hd build`, which resolves the frames into
        // `hd.positions`, can cut it off.
        if !paths.list.is_empty() {
            module.section(&inlined_frames(&frames, &paths.list));
        }
        Ok((
            crate::MappedModule {
                wasm: module.finish(),
                functions: mapped_functions,
            },
            manifest,
        ))
    }
}

#[inline(never)]
/// A session extension's static address `at`: its segment's base, global
/// `base`, plus its offset in the segment.
fn session_address(
    target: hd_base::WasmTarget,
    base: u32,
    at: u32,
) -> Vec<WasmInstruction<'static>> {
    let add = match target {
        hd_base::WasmTarget::Wasm32 => WasmInstruction::I32Add,
        hd_base::WasmTarget::Wasm64 => WasmInstruction::I64Add,
    };
    vec![
        WasmInstruction::GlobalGet(base),
        address_const(target, at - STATIC_BASE),
        add,
    ]
}

/// A static address, or an offset from one, as the target's address
/// class: `i64.const` on Wasm64, whose heap is a 64-bit memory.
fn address_const(target: hd_base::WasmTarget, at: u32) -> WasmInstruction<'static> {
    match target {
        hd_base::WasmTarget::Wasm32 => WasmInstruction::I32Const(at.cast_signed()),
        hd_base::WasmTarget::Wasm64 => WasmInstruction::I64Const(i64::from(at)),
    }
}

fn function_origin(
    module: &Module,
    f: &Func,
    functions: &Numbers,
    globals: &BTreeMap<Global, u32>,
    (layout, vtable_at): (&crate::static_data::Layout, &[u32]),
    out: &mut crate::FunctionOrigins,
) -> StageResult<()> {
    let undefined = |s: &SymId| {
        hd_base::NotImplemented::new(
            Stage::Link,
            format!(
                "the linear backend names an undefined function {:?}",
                *module.symbols.get(*s)
            ),
        )
    };
    let names = f.local_names.as_ref();
    let locals = (0..=u32::MAX)
        .take(f.params.len() + f.locals.len())
        .map(|l| names.and_then(|n| n.get(&l).cloned()))
        .collect();
    let mut statics: BTreeMap<u32, crate::StaticData> = BTreeMap::new();
    for at in f.statics.iter().flatten() {
        // Data that starts where the empty buffer is names the address.
        match (layout.resolve(*at), module.static_labels.get(at)) {
            (at, Some(l)) => _ = statics.insert(at, l.clone()),
            (EMPTY, None) => {
                statics
                    .entry(EMPTY)
                    .or_insert_with(|| crate::StaticData::Named("\"\"".to_owned()));
            }
            (_, None) => {}
        }
    }
    let mut globals_named: BTreeMap<u32, String> = BTreeMap::new();
    for i in &f.body {
        match i {
            Ins::VTable(k) => {
                let v = &module.vtables[*k];
                let slots =
                    v.0.iter()
                        .chain(&v.2)
                        .map(|s| functions.get(*s).copied().ok_or_else(|| undefined(s)))
                        .collect::<StageResult<_>>()?;
                statics.insert(vtable_at[*k], crate::StaticData::VTable(slots));
            }
            Ins::GlobalGet(g) | Ins::GlobalSet(g) => {
                globals_named.insert(
                    globals[&module.symbols.global(*g)],
                    global_name(&module.symbols.global(*g), &module.storage_names),
                );
            }
            // A session's static address reads its segment's base.
            Ins::Static(_) | Ins::Static64(_)
                if let Some(&k) = globals.get(&Global::SessionData) =>
            {
                globals_named.insert(k, global_name(&Global::SessionData, &module.storage_names));
            }
            Ins::Op(_)
            | Ins::Static(_)
            | Ins::Static64(_)
            | Ins::Call(..)
            | Ins::Count(..)
            | Ins::TableSlot(_)
            | Ins::Glue(_)
            | Ins::DrainGlue(_)
            | Ins::Descriptor(..)
            | Ins::CallIndirect(..)
            | Ins::LoadAll
            | Ins::SpillBase => {}
        }
    }
    out.locals = locals;
    out.statics = statics.into_iter().collect();
    out.globals = globals_named.into_iter().collect();
    Ok(())
}

/// [`Module::const_inits`]: per binding's path hash, its global's type,
/// the bits it starts with, and whether the teardown gives them back.
pub type ConstInits = BTreeMap<Hash128, (Val, u64, bool)>;

/// The initializer of a global of type `v` that starts with `bits`, a
/// constant-initialized binding's (`module.init.constant`): an `i32` its
/// low word. Only an integer, a `bool` or a `char` is one, so `v` is an
/// integer type.
fn const_value(v: Val, bits: u64) -> ConstExpr {
    if v == Val::I64 {
        ConstExpr::i64_const(bits.cast_signed())
    } else {
        ConstExpr::i32_const(crate::emit::low_u32(bits).cast_signed())
    }
}

/// A global's name for development tools: a top-level binding's or
/// once-cell's path, with the value's index after the first, or the
/// runtime global's own name in snake case (`heap_top`).
fn global_name(g: &Global, storage: &hd_base::HashMap<Hash128, String>) -> String {
    if let Global::Binding(h) = g
        && let Some(path) = storage.get(h)
    {
        return path.clone();
    }
    if let Global::Storage(h, k, _) = g {
        let path = storage.get(h).map_or("binding", String::as_str);
        return if *k == 0 {
            path.to_owned()
        } else {
            format!("{path}.{k}")
        };
    }
    let mut out = String::new();
    for (k, c) in format!("{g:?}").chars().enumerate() {
        if c.is_ascii_uppercase() && k > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// The `hd.lines` section (`crates/hd_wasm/DESIGN.md` §15.9), as the Wasm
/// GC backend writes it: per function with anchored calls, by function
/// index, its rows as (offset from the previous row's, anchor).
fn line_table(functions: &[(u32, Vec<(u32, u32)>)]) -> wasm_encoder::CustomSection<'static> {
    use wasm_encoder::Encode;
    let mut sorted: Vec<&(u32, Vec<(u32, u32)>)> = functions.iter().collect();
    sorted.sort_stable_by_key(|(f, _)| *f);
    let mut data = Vec::new();
    u32::try_from(sorted.len()).expect("rows").encode(&mut data);
    for (f, rows) in sorted {
        f.encode(&mut data);
        u32::try_from(rows.len()).expect("rows").encode(&mut data);
        let mut last = 0;
        for &(off, at) in rows {
            (off - last).encode(&mut data);
            at.encode(&mut data);
            last = off;
        }
    }
    wasm_encoder::CustomSection {
        name: "hd.lines".into(),
        data: data.into(),
    }
}

/// The `hd.inlined` section: the callees' paths, then per function by
/// index the inlined frames its `hd.lines` rows reach, each as a path's
/// index, the callee's instruction and the anchor of its call
/// ([`Func::inlined`]).
fn inlined_frames(
    frames: &[(u32, Vec<[u32; 3]>)],
    paths: &[String],
) -> wasm_encoder::CustomSection<'static> {
    use wasm_encoder::Encode;
    let mut data = Vec::new();
    u32::try_from(paths.len()).expect("paths").encode(&mut data);
    for p in paths {
        p.as_str().encode(&mut data);
    }
    u32::try_from(frames.len())
        .expect("frames")
        .encode(&mut data);
    let mut sorted: Vec<_> = frames.iter().collect();
    sorted.sort_stable_by_key(|(f, _)| *f);
    for (f, entries) in sorted {
        f.encode(&mut data);
        u32::try_from(entries.len())
            .expect("frames")
            .encode(&mut data);
        for w in entries.iter().flatten() {
            w.encode(&mut data);
        }
    }
    wasm_encoder::CustomSection {
        name: "hd.inlined".into(),
        data: data.into(),
    }
}

/// Inlined anchor `a` of a function whose frames are `all`, renumbered
/// into `kept`, the frames its rows reach with their parents, as
/// (path index in `paths`, instruction, parent); `map` holds each frame's
/// new number. Any other anchor is itself.
fn reach(
    a: u32,
    all: &[(String, u32, u32)],
    map: &mut [Option<u32>],
    kept: &mut Vec<[u32; 3]>,
    paths: &mut Paths,
) -> u32 {
    let k = (a & !hd_tir::ir::INLINED) as usize;
    if a & hd_tir::ir::INLINED == 0 {
        return a;
    } else if let Some(n) = map[k] {
        return hd_tir::ir::INLINED | n;
    }
    let (path, inst, parent) = &all[k];
    let parent = reach(*parent, all, map, kept, paths);
    let p = paths.index(path);
    kept.push([p, *inst, parent]);
    let n = u32::try_from(kept.len() - 1).expect("frames");
    map[k] = Some(n);
    hd_tir::ir::INLINED | n
}

/// The `hd.inlined` section's callee paths, each once, with each one's
/// index (#1553): a frame finds its path by hash, not by a scan of every
/// path so far.
#[derive(Default)]
struct Paths {
    list: Vec<String>,
    at: hd_base::HashMap<String, u32>,
}

impl Paths {
    fn index(&mut self, path: &str) -> u32 {
        if let Some(&p) = self.at.get(path) {
            return p;
        }
        // ruled out: 2^32 callee paths. Each is a distinct inlined item's
        // path, and a Wasm module holds fewer than 2^32 functions.
        let p = u32::try_from(self.list.len())
            .expect("ruled out: fewer inlined callee paths than a module has functions");
        self.list.push(path.to_owned());
        self.at.insert(path.to_owned(), p);
        p
    }
}

/// The `hd.names` section of a release build (`crates/hd_wasm/DESIGN.md`
/// §15.5), which writes no `name` section: each defined function's index
/// and the name `name` would give it.
fn compact_names(own: &[(u32, String)]) -> wasm_encoder::CustomSection<'static> {
    use wasm_encoder::Encode;
    let mut data = Vec::new();
    u32::try_from(own.len())
        .expect("functions")
        .encode(&mut data);
    for (f, name) in own {
        f.encode(&mut data);
        name.as_str().encode(&mut data);
    }
    wasm_encoder::CustomSection {
        name: "hd.names".into(),
        data: data.into(),
    }
}

pub fn descriptor_slot(
    s: SymId,
    key: DescriptorKey,
    table_start: u32,
    index: &Numbers,
    slots: &mut Vec<u32>,
    ids: &mut BTreeMap<(SymId, DescriptorKey), u32>,
) -> StageResult<u32> {
    let pair = (s, key);
    if let Some(k) = ids.get(&pair) {
        return Ok(*k);
    }
    let f = *index
        .get(s)
        .ok_or_else(|| NotImplemented::bug(Stage::Link, "undefined descriptor glue"))?;
    let k = table_start + u32::try_from(slots.len()).expect("descriptor table");
    slots.push(f);
    ids.insert(pair, k);
    Ok(k)
}

/// What a link phase reads besides its function ([`link_step`]).
struct LinkCx<'a> {
    arity: &'a crate::opt::Arity,
    static_bytes: &'a (dyn Fn(DataAddr, u32) -> Option<crate::static_data::Read<'a>> + Sync),
    results: &'a (dyn Fn(&Ins) -> Option<Vec<Val>> + Sync),
}

impl<'a> LinkCx<'a> {
    /// A context of `arity`, which reads no static data and knows no
    /// callee's results.
    fn new(arity: &'a crate::opt::Arity) -> Self {
        Self {
            arity,
            static_bytes: &|_, _| None,
            results: &|_| None,
        }
    }
}

/// One step of the link's own phase `phase` on function `k`, `f`
/// (`hd_opt::steps::phases`).
fn link_step(phase: Phase, k: usize, f: &mut Func, cx: &LinkCx<'_>) {
    match phase {
        Phase::ShareLocals => {
            if !f.coalesced {
                crate::opt::coalesce(f);
            }
        }
        Phase::BulkLower | Phase::BulkLowerFill => {
            crate::bulk::lower(f, cx.static_bytes);
        }
        Phase::LoopBases => {
            crate::opt::loop_bases(f, cx.arity);
        }
        Phase::FinalBlocks => {
            crate::opt::final_blocks_with(f, cx.arity, || {});
        }
        Phase::Fill => {
            crate::opt::fill::run(f, &mut || {});
        }
        Phase::Rotate => {
            crate::opt::rotate::run(f, &mut || {});
        }
        Phase::MinMax => {
            crate::opt::minmax::run(f, &mut || {});
        }
        Phase::TailCalls => {
            let me = SymId(u32::try_from(k).unwrap_or(u32::MAX));
            crate::tail::lower(f, me, cx.results);
        }
        // The segments' own (`memo::Pipeline::step`), and wide lowering,
        // which is the module's (`crate::wide::lower`).
        Phase::FoldLocals
        | Phase::Locals
        | Phase::StaticCounts
        | Phase::DropQuietCalls
        | Phase::InlineCounts
        | Phase::CountTests
        | Phase::Blocks
        | Phase::FoldStatic
        | Phase::DeleteEmptyLoops
        | Phase::ByteSearches
        | Phase::ShrinkFrame
        | Phase::Coalesce
        | Phase::VersionBounds
        | Phase::BuriedDrops
        | Phase::Tables
        | Phase::Callees
        | Phase::WideLower => {}
    }
}
