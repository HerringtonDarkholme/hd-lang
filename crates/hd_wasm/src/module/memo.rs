//! The finish memo (#2826): a release link's per-function optimization
//! ([`Module::optimize`]) reused across links, as LLVM `ThinLTO`'s cache
//! reuses a module's backend and rustc reuses a query whose recorded
//! reads still give their answers.
//!
//! The per-function work splits into segments ([`Seg`]) at the
//! whole-program steps between them:
//! - `Locals`, the local folds and rules; then `static_values` reads each
//!   function's [`Values`];
//! - `Counts`, the static counts under the function's proved parameters;
//!   then `quiet_functions` reads each function's [`Quiet`];
//! - `Quiet`, the calls of quiet functions go and the known counts inline;
//!   then, when any inlined, the link reaches again over the bodies' edges;
//! - `Tests`, the count tests; then the link reaches again;
//! - `Rules`, the block, constant, loop and drop rules, then the lookup
//!   tables, one function after another in symbol order.
//!
//! A function's entry is keyed by its input ([`Idents::key`]): its code,
//! with each symbol, global, signature, data symbol and vtable named by
//! content, the arities of the symbols it names, and the link's settings.
//! It holds what each segment left ([`Summary`]): the summary the next
//! whole-program step reads, the answers the segment read (its proved
//! parameters, its callees' quietness, whether any function inlined
//! counts) and the symbols it named new; then the lookup tables it made
//! and the finished function. So segment `i`'s key is the input's key and
//! the answers up to `i`, as the design chains them, and one entry holds
//! the chain: a link reads one entry per function. A warm link runs each
//! whole-program step over the summaries. A function runs its segments
//! only when it has no entry or an answer it read changed, and then from
//! its input with the answers known, as a missed `ThinLTO` backend runs on
//! its module with the thin link's resolutions.
//!
//! An entry names symbols, globals and signatures in tables of its own,
//! as a stored unit does (`Symbols::unit`), and data symbols and vtables
//! by content ([`Idents`]); decoding numbers them as this link does, as
//! wasm-ld resolves an object's symbols. Where hd differs from `ThinLTO`:
//! the whole-program steps read the segments' output, not the input's
//! summary, so each segment stores the summary the next step reads; and a
//! reused function interns the symbols a segment named new where the
//! segment would have, so a warm link numbers symbols as a cold one does.

use std::collections::BTreeSet;

use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap, StableHasher};
use hd_layout::Val;

use super::wire::{In, Out, Wire, get_func, put_func};
use super::{
    DataAddr, DataId, Edge, Func, Global, GlobalId, Ins, LOCAL, Module, PENDING, Remap, SigId, Sym,
    SymId, Symbols,
};
use crate::opt::{Arity, Quiet, Values};
use crate::static_data::DataRank;
use hd_opt::steps::Gates;
use hd_opt::steps::phases::{Phase, Segment};

/// The version of an entry's form: an entry of another is a miss.
const VERSION: u32 = 4;

/// The segments of a function's optimization, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seg {
    Locals,
    Counts,
    Quiet,
    Tests,
    Rules,
}

impl Seg {
    const ALL: [Self; 5] = [
        Self::Locals,
        Self::Counts,
        Self::Quiet,
        Self::Tests,
        Self::Rules,
    ];

    /// Its phases' segment in the table (`hd_opt::steps::phases`).
    const fn segment(self) -> Segment {
        match self {
            Self::Locals => Segment::Locals,
            Self::Counts => Segment::Counts,
            Self::Quiet => Segment::Quiet,
            Self::Tests => Segment::Tests,
            Self::Rules => Segment::Rules,
        }
    }
}

/// A step's answer: which of its row's `then` run after it, one bit
/// each; any bit means it changed the function.
fn all(changed: bool) -> u8 {
    if changed { u8::MAX } else { 0 }
}

/// The pipeline's settings and the whole-program answers known so far.
pub(super) struct Pipeline<'a> {
    pub(super) gates: Gates,
    /// The verifier, which runs after each phase ([`crate::verify`]).
    pub(super) check: &'a crate::verify::Check,
    pub(super) arity: &'a Arity,
    pub(super) counts: crate::count_tests::Counts,
    /// Whether the known counts inline (`opt::inline_counts`).
    pub(super) inline: bool,
    /// Whether a float times 2.0 is an add (`constant::double`).
    pub(super) double: bool,
    pub(super) params: Vec<Vec<bool>>,
    pub(super) free: Vec<Option<usize>>,
    pub(super) any_inlined: bool,
}

impl Pipeline<'_> {
    /// What the memo's keys hold of the link.
    fn settings(&self, fingerprint: Hash128) -> Hash128 {
        let c = self.counts;
        let mut h = StableHasher::new("finish-memo");
        h.u32(VERSION);
        h.hash(fingerprint);
        h.u8(u8::from(c.acyclic));
        h.u8(u8::from(c.known_inlined));
        h.hash(c.skipped.unwrap_or_default());
        h.u8(u8::from(c.skipped.is_some()));
        h.u8(u8::from(self.inline));
        h.u8(u8::from(self.double));
        h.finish()
    }

    /// Runs segment `seg` of function `id`, its phases in the table's
    /// order; gives whether it inlined counts (`Quiet`).
    fn run(&self, seg: Seg, id: SymId, f: &mut Func, vtables: &[super::VTable]) -> bool {
        let mut inlined = false;
        for phase in Phase::of(seg.segment()) {
            if self.gates.runs_phase(phase) {
                let changed = self.apply(phase, f, &mut |p, f| self.step(p, id, f, vtables));
                inlined |= phase == Phase::InlineCounts && changed;
            }
        }
        // The one step that lowers counts (#3301): after the last pass
        // that reads them, each is a call.
        if seg == Seg::Rules {
            f.lower_counts();
        }
        inlined
    }

    /// Runs `phase` by `step`: while it changes the function, up to its
    /// rounds, the `then` it names; then verifies the function. Gives
    /// whether it changed the function.
    pub(super) fn apply(
        &self,
        phase: Phase,
        f: &mut Func,
        step: &mut dyn FnMut(Phase, &mut Func) -> u8,
    ) -> bool {
        let row = phase.info();
        let mut changed = false;
        for _ in 0..row.rounds {
            let then = step(phase, f);
            if then == 0 {
                break;
            }
            changed = true;
            for (k, &next) in row.then.iter().enumerate() {
                if then & 1 << k != 0 {
                    step(next, f);
                }
            }
        }
        self.check.after(phase, f, self.arity);
        changed
    }

    /// One step of `phase` on function `id`: its row's `then` to run
    /// after it, one bit each ([`all`]).
    fn step(&self, phase: Phase, id: SymId, f: &mut Func, vtables: &[super::VTable]) -> u8 {
        let arity = self.arity;
        let plain = plain_counts(f, id);
        match phase {
            Phase::FoldLocals => all(crate::opt::fold_local_constants(
                f,
                &|_, _| None,
                self.double,
            )),
            Phase::Locals => {
                crate::opt::locals(f, arity);
                0
            }
            Phase::StaticCounts => {
                let params = self.params.get(id.idx()).map_or(&[][..], Vec::as_slice);
                // Before the count tests: a pair that cancels takes no
                // test and no inlined count. Its two drops and the static
                // counts' share one run of the local rules.
                let paired = !plain && crate::opt::count_pairs::run(f, arity);
                all(crate::opt::static_counts(f, arity, params) | paired)
            }
            Phase::DropQuietCalls => {
                let free = |s: SymId| self.free.get(s.idx()).copied().flatten();
                all(crate::opt::drop_quiet_calls(f, &free))
            }
            Phase::InlineCounts => {
                all(self.inline && crate::opt::inline_counts(f, self.counts.acyclic))
            }
            Phase::CountTests => {
                if self.any_inlined {
                    f.rebuild_callees();
                }
                // The runtime's count functions test null and static
                // data. With the heap floor already interned, a lowering
                // interns at most one new symbol (the checked build's
                // `skipped`) and one new global (`Global::Tracing`), so
                // each table's ids end the same at any thread count.
                all(crate::count_tests::lower(f, self.counts, !plain))
            }
            Phase::Blocks => all(crate::opt::blocks(f, arity)),
            Phase::FoldStatic => {
                let words = |k: usize, offset: u64| super::static_word(vtables.get(k)?, offset);
                all(crate::opt::fold_local_constants(f, &words, self.double))
            }
            Phase::DeleteEmptyLoops => all(crate::opt::delete_empty_loops(f)),
            Phase::ByteSearches => all(crate::opt::byte_searches(f)),
            Phase::ShrinkFrame => all(crate::opt::shrink_frame(f, arity)),
            Phase::Coalesce => {
                crate::opt::coalesce(f);
                0
            }
            Phase::VersionBounds => {
                // Its `then`: the local rules and coalescing after either,
                // the block rules only after a peel.
                let (versioned, peeled) = crate::opt::version_loop_bounds(f, arity, &mut || {});
                (u8::from(versioned || peeled) * 0b101) | (u8::from(peeled) << 1)
            }
            Phase::BuriedDrops => {
                // Coalescing has shared locals by then, so a shared local
                // whose reads remain is left to the cleanup's liveness.
                let buried = crate::opt::buried_drops(f, arity);
                all(crate::opt::drops(f) || buried)
            }
            Phase::Callees => {
                f.rebuild_callees();
                0
            }
            // The link runs these itself ([`Module::finish_link`]).
            Phase::Tables
            | Phase::ShareLocals
            | Phase::BulkLower
            | Phase::WideLower
            | Phase::BulkLowerFill
            | Phase::LoopBases
            | Phase::FinalBlocks
            | Phase::Fill
            | Phase::Rotate
            | Phase::MinMax
            | Phase::TailCalls => 0,
        }
    }
}

/// Whether function `id` keeps its counts plain calls and keeps its
/// pairs: glue, a helper, a count shim or a cell's release glue. Under
/// the collector's trace a release there hands its reference to `visit`,
/// and a helper walks the fields of an object it holds, whose counts a
/// test would not skip (`count_tests`).
fn plain_counts(f: &Func, id: SymId) -> bool {
    matches!(
        &*f.symbol(id),
        Sym::Helper(_) | Sym::Shim(..) | Sym::CellDrop(_)
    )
}

/// The symbols a body names.
fn named(f: &Func) -> BTreeSet<SymId> {
    (f.body.iter())
        .filter_map(|ins| match *ins {
            Ins::Call(s, _)
            | Ins::Count(super::Count { to: s, .. }, _)
            | Ins::TableSlot(s)
            | Ins::Glue(s)
            | Ins::DrainGlue(s)
            | Ins::Descriptor(s, _) => Some(s),
            _ => None,
        })
        .collect()
}

/// A local number's index in its table.
const fn local(id: u32) -> usize {
    (id & !LOCAL) as usize
}

fn sym_id(k: usize) -> SymId {
    // ruled out: every function was registered under a u32 SymId.
    SymId(u32::try_from(k).unwrap_or(u32::MAX))
}

/// A lookup table's static record ([`crate::tables::lower`]).
type Record = (Vec<u8>, u32, Vec<(u32, DataAddr)>);

/// What a function's segments left: each one's summary for the next
/// whole-program step, the answers it read, the symbols it named new, and
/// the lookup tables the function made.
#[derive(Default)]
pub(super) struct Summary {
    /// After `Locals`, for `static_values`.
    pub(super) values: Values,
    /// `Counts`' answer: the proved parameters.
    pub(super) params: Vec<bool>,
    /// After `Counts`, for `quiet_functions`.
    pub(super) quiet: Quiet,
    /// `Quiet`'s answer: each of `quiet.calls`' parameter count when quiet.
    pub(super) free: Vec<Option<usize>>,
    /// Whether `Quiet` inlined counts, and the body's edges after it.
    pub(super) inlined: bool,
    pub(super) body: Vec<Edge>,
    /// `Tests`' answer, and the callees after it.
    pub(super) any_inlined: bool,
    pub(super) callees: Vec<Edge>,
    pub(super) records: Vec<Record>,
    pub(super) added: [Vec<SymId>; 5],
}

impl Summary {
    /// What segment `seg` of function `id` left, which named `before`.
    fn capture(
        &mut self,
        seg: Seg,
        id: SymId,
        f: &Func,
        p: &Pipeline<'_>,
        inlined: bool,
        before: &BTreeSet<SymId>,
    ) {
        self.added[seg as usize] = named(f).difference(before).copied().collect();
        match seg {
            Seg::Locals => self.values = crate::opt::values(f, p.arity),
            Seg::Counts => {
                self.params = p.params.get(id.idx()).cloned().unwrap_or_default();
                self.quiet = crate::opt::quiet(&f.symbol(id), f);
            }
            Seg::Quiet => {
                self.free = (self.quiet.calls.iter())
                    .map(|s| p.free.get(s.idx()).copied().flatten())
                    .collect();
                self.inlined = inlined;
                self.body = f.body.iter().copied().filter_map(Func::edge).collect();
            }
            Seg::Tests => {
                self.any_inlined = p.any_inlined;
                self.callees.clone_from(&f.callees);
            }
            Seg::Rules => {}
        }
    }

    /// Whether `seg`'s answer in `p` is the one this summary read, where
    /// `sym` numbers its symbols as the link does.
    fn agrees(
        &self,
        seg: Seg,
        id: usize,
        p: &Pipeline<'_>,
        sym: impl Fn(SymId) -> Option<SymId>,
    ) -> bool {
        match seg {
            Seg::Locals | Seg::Rules => true,
            Seg::Counts => p.params.get(id).is_some_and(|ps| *ps == self.params),
            Seg::Quiet => {
                self.quiet.calls.len() == self.free.len()
                    && (self.quiet.calls.iter().zip(&self.free)).all(|(s, want)| {
                        sym(*s).is_some_and(|s| p.free.get(s.idx()).copied().flatten() == *want)
                    })
            }
            Seg::Tests => self.any_inlined == p.any_inlined,
        }
    }
}

/// A running function's key and what its segments left so far.
pub(super) struct Run {
    key: Hash128,
    s: Summary,
}

/// A stored function: its tables, what its segments left, by its local
/// numbers, and the finished function.
pub(super) struct Entry {
    key: Hash128,
    syms: Vec<Sym>,
    /// This link's id of each of `syms`, once the link has it.
    ids: Vec<Option<SymId>>,
    globals: Vec<Global>,
    signatures: Vec<(Vec<Val>, Vec<Val>)>,
    data: Vec<Hash128>,
    vtables: Vec<usize>,
    s: Summary,
    finished: Func,
    finished_callees: Vec<Edge>,
    /// The input's callees, which a reach replaces with the summary's.
    input_callees: Vec<Edge>,
}

/// A function's place in the memo.
pub(super) enum Slot {
    /// Runs its segments, and is stored when it has a [`Run`].
    Live(Option<Box<Run>>),
    /// Reused through every segment so far.
    Reused(Box<Entry>),
}

/// Each data symbol's and vtable's content, by which an entry names it.
pub(super) struct Idents {
    data: Vec<Hash128>,
    by_data: HashMap<Hash128, DataId>,
    /// How many data symbols so far have each content.
    seen: HashMap<Hash128, u32>,
    /// `None` for a vtable whose content names a type.
    vtables: Vec<Option<Hash128>>,
    by_vtable: HashMap<Hash128, usize>,
}

/// `h`, made distinct from the earlier equal ones that `seen` counts: an
/// entry names two equal slots apart, as the code that reads them does.
fn nth(seen: &mut HashMap<Hash128, u32>, h: Hash128) -> Hash128 {
    let n = seen.entry(h).or_default();
    let mut k = StableHasher::new("nth");
    k.hash(h);
    k.u32(*n);
    *n += 1;
    k.finish()
}

/// Symbol `s`'s content, which a type never takes part in.
pub(super) fn sym_content(s: &Sym) -> Option<Hash128> {
    let mut o = Out::default();
    s.put(&mut o);
    let mut h = StableHasher::new("sym");
    h.bytes(&o.w.bytes);
    o.tys.is_empty().then(|| h.finish())
}

impl Idents {
    pub(super) fn new(m: &Module) -> Self {
        let mut me = Self {
            data: Vec::new(),
            by_data: HashMap::default(),
            seen: HashMap::default(),
            vtables: Vec::new(),
            by_vtable: HashMap::default(),
        };
        me.add_data(m);
        let content = Self::vtable_contents(m);
        let mut seen = HashMap::default();
        for (k, h) in content.into_iter().enumerate() {
            let h = h.map(|h| nth(&mut seen, h));
            if let Some(h) = h {
                me.by_vtable.insert(h, k);
            }
            me.vtables.push(h);
        }
        me
    }

    /// Each vtable's content: its slots, its parents' contents and its
    /// drives, and whether it is a static closure object; `None` for one
    /// that names a type, or whose parent chain does not end. A parent
    /// comes before its child but for a reserved vtable, so this takes
    /// one pass and then one per reserved level.
    fn vtable_contents(m: &Module) -> Vec<Option<Hash128>> {
        let n = m.vtables.len();
        let mut content = vec![None; n];
        let mut done = vec![false; n];
        let mut grew = true;
        while grew {
            grew = false;
            for k in 0..n {
                let (slots, parents, drives) = &m.vtables[k];
                if done[k] || parents.iter().any(|&p| p < n && !done[p]) {
                    continue;
                }
                (done[k], grew) = (true, true);
                let mut h = StableHasher::new("vtable");
                h.u8(u8::from(m.fn_objects.contains(&k)));
                let named = [slots, drives].into_iter().all(|part| {
                    h.u64(part.len() as u64);
                    (part.iter())
                        .all(|s| sym_content(&m.symbols.get(*s)).map(|c| h.hash(c)).is_some())
                });
                h.u64(parents.len() as u64);
                let parented = (parents.iter()).all(|&p| {
                    content
                        .get(p)
                        .copied()
                        .flatten()
                        .map(|c| h.hash(c))
                        .is_some()
                });
                content[k] = (named && parented).then(|| h.finish());
            }
        }
        content
    }

    /// Names the data symbols the module made since the last call. A
    /// datum's content is fixed once made, so an earlier one's stays.
    fn add_data(&mut self, m: &Module) {
        for (k, d) in m.data.iter().enumerate().skip(self.data.len()) {
            let h = crate::static_data::content(d, |at| (Self::addr_in(&self.data, at), at.offset));
            let h = nth(&mut self.seen, h);
            // ruled out: static data stays below `PENDING`.
            self.by_data
                .insert(h, DataId(u32::try_from(k).unwrap_or(u32::MAX)));
            self.data.push(h);
        }
    }

    /// Address `at`'s data symbol's name, or its number for one without
    /// content ([`Self::addr_in`]).
    pub(super) fn addr_name(&self, at: DataAddr) -> Hash128 {
        Self::addr_in(&self.data, at)
    }

    /// The data symbol named `h` ([`Self::addr_name`]).
    pub(super) fn data_named(&self, h: Hash128) -> Option<DataId> {
        self.by_data.get(&h).copied()
    }

    /// Vtable `k`'s name, `None` for one whose content names a type.
    pub(super) fn vtable_name(&self, k: usize) -> Option<Hash128> {
        self.vtables.get(k).copied().flatten()
    }

    /// The vtable named `h` ([`Self::vtable_name`]).
    pub(super) fn vtable_named(&self, h: Hash128) -> Option<usize> {
        self.by_vtable.get(&h).copied()
    }

    /// Data symbol `at`'s content, where `data` holds the earlier ones'.
    /// The absolute symbol, a binding literal not yet placed and a later
    /// symbol are named by number.
    fn addr_in(data: &[Hash128], at: DataAddr) -> Hash128 {
        let k = at.data.0;
        data.get(k as usize)
            .copied()
            .unwrap_or(Hash128(u128::from(k) | 1 << 64))
    }

    /// Function `id`'s key: `settings`, its symbol, and its stored form
    /// with its tables by content and its symbols' arities; `None` when it
    /// cannot be stored.
    fn key(
        &self,
        symbols: &Symbols,
        settings: Hash128,
        id: SymId,
        f: &Func,
        arity: &Arity,
    ) -> Option<Hash128> {
        let mut l = Local::default();
        let g = l.func(f);
        let mut o = Out::default();
        o.w.hash(settings);
        o.w.hash(sym_content(&symbols.get(id))?);
        put_func(&g, &mut o);
        g.callees.put(&mut o);
        for s in &l.syms {
            o.w.hash(sym_content(&symbols.get(*s))?);
            arity.get(s.idx()).copied().flatten().put(&mut o);
        }
        l.tables(symbols, self, &mut o)?;
        let mut h = StableHasher::new("finish-key");
        h.bytes(&o.w.bytes);
        (!o.unstorable && !l.unstorable && o.tys.is_empty()).then(|| h.finish())
    }
}

/// A stored function's own tables while it is written: each link id it
/// names, by its local number (with [`LOCAL`] set).
#[derive(Default)]
pub(super) struct Local {
    syms: Vec<SymId>,
    sym_at: HashMap<SymId, u32>,
    globals: Vec<GlobalId>,
    global_at: HashMap<GlobalId, u32>,
    signatures: Vec<SigId>,
    data: Vec<DataId>,
    data_at: HashMap<DataId, u32>,
    vtables: Vec<usize>,
    vtable_at: HashMap<usize, u32>,
    /// It names a binding literal not yet placed, which only this link
    /// numbers ([`PENDING`]), so the function has no entry.
    unstorable: bool,
}

fn local_of<T: Copy + Eq + std::hash::Hash>(
    all: &mut Vec<T>,
    at: &mut HashMap<T, u32>,
    id: T,
) -> u32 {
    *at.entry(id).or_insert_with(|| {
        all.push(id);
        super::next_index(all.len() - 1, LOCAL)
    })
}

impl Local {
    /// The link's symbols it names, by local number.
    pub(super) fn syms(&self) -> &[SymId] {
        &self.syms
    }

    /// Whether it names a binding literal not yet placed.
    pub(super) const fn unstorable(&self) -> bool {
        self.unstorable
    }

    /// Relocation `k` in local numbers.
    pub(super) fn reloc(&mut self, k: super::object::Kind) -> super::object::Kind {
        use super::object::Kind;
        match k {
            Kind::Call { to, count, site } => Kind::Call {
                to: self.sym(to),
                count,
                site,
            },
            Kind::GlobalGet(g) | Kind::GlobalSet(g) => {
                let g = GlobalId(local_of(&mut self.globals, &mut self.global_at, g));
                if matches!(k, Kind::GlobalGet(_)) {
                    Kind::GlobalGet(g)
                } else {
                    Kind::GlobalSet(g)
                }
            }
            Kind::Glue { to, plus } => Kind::Glue {
                to: self.sym(to),
                plus,
            },
            Kind::TableSlot { to, plus } => Kind::TableSlot {
                to: self.sym(to),
                plus,
            },
            Kind::Descriptor { to, key, plus } => Kind::Descriptor {
                to: self.sym(to),
                key,
                plus,
            },
            Kind::Static(at) => Kind::Static(self.addr(at)),
            Kind::Static64(words) => Kind::Static64(words.map(|at| self.addr(at))),
            Kind::Indirect { sig, site } => {
                self.signatures.push(sig);
                Kind::Indirect {
                    sig: SigId(super::next_index(self.signatures.len() - 1, LOCAL)),
                    site,
                }
            }
            Kind::VTable(k) => Kind::VTable(self.vtable(k)),
        }
    }

    pub(super) fn sym(&mut self, s: SymId) -> SymId {
        SymId(local_of(&mut self.syms, &mut self.sym_at, s))
    }
    fn vtable(&mut self, k: usize) -> usize {
        local_of(&mut self.vtables, &mut self.vtable_at, k) as usize
    }
    /// Address `at` in local numbers. The absolute symbol is every
    /// link's; a binding literal not yet placed is this link's alone.
    pub(super) fn addr(&mut self, at: DataAddr) -> DataAddr {
        if at.data == DataId::ABS {
            return at;
        }
        if at.data.0 & PENDING != 0 {
            self.unstorable = true;
            return at;
        }
        DataAddr {
            data: DataId(local_of(&mut self.data, &mut self.data_at, at.data)),
            ..at
        }
    }
    fn edge(&mut self, e: Edge) -> Edge {
        match e {
            Edge::Function(s) => Edge::Function(self.sym(s)),
            Edge::VTable(k) => Edge::VTable(self.vtable(k)),
        }
    }
    pub(super) fn ins(&mut self, ins: &mut Ins) {
        match ins {
            Ins::Call(s, _)
            | Ins::TableSlot(s)
            | Ins::Glue(s)
            | Ins::DrainGlue(s)
            | Ins::Descriptor(s, _) => *s = self.sym(*s),
            Ins::Count(c, _) => c.to = self.sym(c.to),
            Ins::GlobalGet(g) | Ins::GlobalSet(g) => {
                *g = GlobalId(local_of(&mut self.globals, &mut self.global_at, *g));
            }
            Ins::CallIndirect(sig, _) => {
                self.signatures.push(*sig);
                *sig = SigId(super::next_index(self.signatures.len() - 1, LOCAL));
            }
            Ins::Static(at) => *at = self.addr(*at),
            Ins::Static64(words) => *words = words.map(|at| self.addr(at)),
            Ins::VTable(k) => *k = self.vtable(*k),
            Ins::Op(_) | Ins::LoadAll | Ins::SpillBase => {}
        }
    }

    /// `f` in local numbers, its callees too.
    pub(super) fn func(&mut self, f: &Func) -> Func {
        let mut g = f.clone();
        g.body.iter_mut().for_each(|ins| self.ins(ins));
        g.data_refs = g.data_refs.iter().map(|at| self.addr(*at)).collect();
        if let Some(statics) = &g.statics {
            g.statics = Some(statics.iter().map(|at| self.addr(*at)).collect());
        }
        g.callees = f.callees.iter().map(|e| self.edge(*e)).collect();
        g
    }

    /// `s` in local numbers.
    fn summary(&mut self, s: &Summary) -> Option<Summary> {
        let edges = |l: &mut Self, es: &[Edge]| es.iter().map(|e| l.edge(*e)).collect();
        Some(Summary {
            values: s.values.map_syms(&mut |x| Some(self.sym(x)))?,
            params: s.params.clone(),
            quiet: s.quiet.map_syms(&mut |x| Some(self.sym(x)))?,
            free: s.free.clone(),
            inlined: s.inlined,
            body: edges(self, &s.body),
            any_inlined: s.any_inlined,
            callees: edges(self, &s.callees),
            records: (s.records.iter())
                .map(|(b, a, ps)| {
                    (
                        b.clone(),
                        *a,
                        ps.iter().map(|&(at, to)| (at, self.addr(to))).collect(),
                    )
                })
                .collect(),
            added: s
                .added
                .clone()
                .map(|a| a.into_iter().map(|x| self.sym(x)).collect()),
        })
    }

    /// The globals, signatures, data symbols and vtables, by content.
    pub(super) fn tables(&self, symbols: &Symbols, idents: &Idents, o: &mut Out) -> Option<()> {
        let globals: Vec<Global> = self.globals.iter().map(|g| symbols.global(*g)).collect();
        globals.put(o);
        let sigs: Vec<(Vec<Val>, Vec<Val>)> = self
            .signatures
            .iter()
            .map(|s| symbols.signature(*s).clone())
            .collect();
        sigs.put(o);
        let data: Vec<Hash128> = (self.data.iter())
            .map(|d| idents.data.get(d.0 as usize).copied())
            .collect::<Option<_>>()?;
        data.put(o);
        let vtables: Vec<Hash128> = (self.vtables.iter())
            .map(|k| idents.vtables.get(*k).copied().flatten())
            .collect::<Option<_>>()?;
        vtables.put(o);
        Some(())
    }
}

/// The memo of one link's optimization.
pub(super) struct Memo<'a> {
    store: Option<&'a dyn crate::UnitStore>,
    idents: Option<Idents>,
    slots: Vec<Slot>,
}

impl<'a> Memo<'a> {
    /// The memo over `m`'s functions: each one's entry, when `store` has
    /// one for its key whose recorded arities still hold.
    pub(super) fn start(
        m: &Module,
        p: &Pipeline<'_>,
        store: Option<&'a dyn crate::UnitStore>,
    ) -> Self {
        let Some(store) = store else {
            return Self {
                store,
                idents: None,
                slots: m.funcs.iter().map(|_| Slot::Live(None)).collect(),
            };
        };
        let settings = p.settings(store.fingerprint());
        let idents = Idents::new(m);
        let ids: Vec<SymId> = (0..m.funcs.len()).map(sym_id).collect();
        let (symbols, funcs) = (&m.symbols, &m.funcs);
        let slots = hd_sched::par_map(&ids, |&id| {
            let Some(f) = funcs[id.idx()].as_ref() else {
                return Slot::Live(None);
            };
            let Some(key) = idents.key(symbols, settings, id, f, p.arity) else {
                return Slot::Live(None);
            };
            match (store.finished(key))
                .and_then(|bytes| Entry::read(key, &bytes, symbols, &idents, p.arity))
            {
                Some(mut entry) => {
                    entry.input_callees.clone_from(&f.callees);
                    Slot::Reused(Box::new(entry))
                }
                None => Slot::Live(Some(Box::new(Run {
                    key,
                    s: Summary::default(),
                }))),
            }
        });
        Self {
            store: Some(store),
            idents: Some(idents),
            slots,
        }
    }

    /// Makes room for functions a reach defined, which run from here on,
    /// and forgets those it dropped.
    fn sync(&mut self, m: &Module) {
        self.slots.resize_with(m.funcs.len(), || Slot::Live(None));
        for (slot, f) in self.slots.iter_mut().zip(&m.funcs) {
            if f.is_none() {
                *slot = Slot::Live(None);
            }
        }
    }

    /// Before segment `seg`: each reused function whose answer for `seg`
    /// changed runs its earlier segments from its input with the answers
    /// known, and runs on from here; then each still reused one interns
    /// the symbols the segment named new, in symbol order, where the
    /// segment would have.
    pub(super) fn enter(&mut self, m: &mut Module, p: &Pipeline<'_>, seg: Seg) {
        self.sync(m);
        for id in 0..self.slots.len() {
            if let Slot::Reused(e) = &self.slots[id]
                && !e.s.agrees(seg, id, p, |s| e.id(s))
            {
                self.replay(m, p, id, seg as usize);
            }
        }
        for slot in &mut self.slots {
            if let Slot::Reused(e) = slot {
                for k in 0..e.s.added[seg as usize].len() {
                    e.intern(&m.symbols, local(e.s.added[seg as usize][k].0));
                }
            }
        }
    }

    /// Function `id`, reused so far, runs its first `n` segments from its
    /// input, as the answers it recorded give them.
    fn replay(&mut self, m: &mut Module, p: &Pipeline<'_>, id: usize, n: usize) {
        let Slot::Reused(e) = std::mem::replace(&mut self.slots[id], Slot::Live(None)) else {
            return;
        };
        let Some(f) = m.funcs[id].as_mut() else {
            return;
        };
        f.callees = e.input_callees;
        let mut run = Run {
            key: e.key,
            s: Summary::default(),
        };
        for s in Seg::ALL.into_iter().take(n) {
            let before = named(f);
            let inlined = p.run(s, sym_id(id), f, &m.vtables);
            run.s.capture(s, sym_id(id), f, p, inlined, &before);
        }
        self.slots[id] = Slot::Live(Some(Box::new(run)));
    }

    /// Runs segment `seg` of each running function, on the task's threads;
    /// gives whether any function inlined counts (`Quiet`).
    pub(super) fn run(&mut self, m: &mut Module, p: &Pipeline<'_>, seg: Seg) -> bool {
        let vtables = &m.vtables;
        let mut work: Vec<(&mut Option<Func>, &mut Slot)> =
            m.funcs.iter_mut().zip(&mut self.slots).collect();
        let inlined = std::sync::atomic::AtomicBool::new(false);
        hd_sched::par_each_mut(&mut work, |k, (f, slot)| {
            let (Some(f), Slot::Live(run)) = (f.as_mut(), slot) else {
                return;
            };
            let before = run.as_ref().map(|_| named(f));
            let did = p.run(seg, sym_id(k), f, vtables);
            if did {
                inlined.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if let (Some(run), Some(before)) = (run, before) {
                run.s.capture(seg, sym_id(k), f, p, did, &before);
            }
        });
        let reused = (self.slots.iter()).any(|s| matches!(s, Slot::Reused(e) if e.s.inlined));
        inlined.into_inner() || (seg == Seg::Quiet && reused)
    }

    /// Each function's [`Values`], for `static_values`.
    pub(super) fn values(&self, m: &Module, arity: &Arity) -> Vec<Option<Values>> {
        let ids: Vec<usize> = (0..m.funcs.len()).collect();
        let funcs = &m.funcs;
        hd_sched::par_map(&ids, |&k| match &self.slots[k] {
            // ruled out: `enter` gave each symbol an entry's summary names
            // the link's number.
            Slot::Reused(e) => e.s.values.map_syms(&mut |s| e.id(s)),
            Slot::Live(Some(run)) => Some(run.s.values.clone()),
            Slot::Live(None) => funcs[k].as_ref().map(|f| crate::opt::values(f, arity)),
        })
    }

    /// Each function's [`Quiet`], for `quiet_functions`.
    pub(super) fn quiet(&self, m: &Module) -> Vec<Option<Quiet>> {
        (self.slots.iter().zip(&m.funcs).enumerate())
            .map(|(k, (slot, f))| match slot {
                Slot::Reused(e) => e.s.quiet.map_syms(&mut |s| e.id(s)),
                Slot::Live(Some(run)) => Some(run.s.quiet.clone()),
                Slot::Live(None) => Some(crate::opt::quiet(&m.symbols.get(sym_id(k)), f.as_ref()?)),
            })
            .collect()
    }

    /// Gives each reused function the callees its summary holds for the
    /// reach after `seg`: its body's after `Quiet`, its own after `Tests`.
    pub(super) fn callees(&mut self, m: &mut Module, seg: Seg) {
        for (slot, f) in self.slots.iter_mut().zip(&mut m.funcs) {
            let (Slot::Reused(e), Some(f)) = (slot, f) else {
                continue;
            };
            let edges = if seg == Seg::Quiet {
                &e.s.body
            } else {
                &e.s.callees
            };
            f.callees = (edges.clone().into_iter())
                .map(|edge| e.edge(&m.symbols, edge))
                .collect();
        }
    }

    /// The lookup tables, one function after another in symbol order: a
    /// running function makes its own, and a reused one requests its
    /// records again, so the data is a cold link's. Then each reused
    /// function takes its finished form, and each new entry is stored.
    pub(super) fn finish(mut self, m: &mut Module, p: &Pipeline<'_>, tables: bool) {
        self.sync(m);
        for id in (0..m.funcs.len()).filter(|_| tables) {
            if m.funcs[id].is_none() || self.requested(m, id) {
                continue;
            }
            if matches!(self.slots[id], Slot::Reused(_)) {
                self.replay(m, p, id, Seg::ALL.len());
            }
            let Some(mut f) = m.funcs[id].take() else {
                continue;
            };
            let mut made = Vec::new();
            lookup_tables(m, p, sym_id(id), &mut f, &mut |bytes, align, pointers| {
                made.push((bytes.to_vec(), align, pointers.to_vec()));
            });
            if let Slot::Live(Some(run)) = &mut self.slots[id] {
                run.s.records = made;
            }
            m.funcs[id] = Some(f);
        }
        if let Some(idents) = &mut self.idents {
            idents.add_data(m);
        }
        self.take_finished(m, p, tables);
        self.store_runs(m, p.arity);
    }

    /// Whether function `id` is reused and requested its lookup tables
    /// again, each as its stored record names its targets, so the data is
    /// a cold link's. A record names data made before it, the link's or
    /// its own earlier ones'; were one missing, the function runs.
    fn requested(&mut self, m: &mut Module, id: usize) -> bool {
        let (Slot::Reused(e), Some(idents)) = (&self.slots[id], &mut self.idents) else {
            return false;
        };
        let rank = m.funcs[id]
            .as_ref()
            .map_or(DataRank::Toolchain, |f| f.data_rank);
        for (bytes, align, pointers) in &e.s.records {
            idents.add_data(m);
            let Some(pointers) = (pointers.iter())
                .map(|&(at, to)| Some((at, e.addr(to, idents)?)))
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };
            m.data_rank = rank;
            m.static_record(bytes, *align, &pointers);
            m.data_rank = DataRank::Toolchain;
        }
        true
    }

    /// Each reused function's finished form, in the link's numbers. A
    /// verifying store has each run again from its input and compared.
    fn take_finished(&mut self, m: &mut Module, p: &Pipeline<'_>, tables: bool) {
        let Self {
            store,
            idents,
            slots,
        } = self;
        let Some(idents) = idents else { return };
        let verify = store.is_some_and(crate::UnitStore::verify);
        for (id, slot) in slots.iter_mut().enumerate() {
            let Slot::Reused(e) = slot else { continue };
            let Some(input) = m.funcs[id].take() else {
                continue;
            };
            let Some(remap) = e.remap(&m.symbols, idents) else {
                // An entry that names data the link lacks runs from its
                // input.
                let mut f = input;
                f.callees.clone_from(&e.input_callees);
                run_all(m, p, sym_id(id), &mut f, tables);
                m.funcs[id] = Some(f);
                *slot = Slot::Live(None);
                continue;
            };
            let mut f = std::mem::take(&mut e.finished);
            f.remap(&remap, &m.symbols);
            f.callees = (e.finished_callees.clone().into_iter())
                .map(|edge| e.edge(&m.symbols, edge))
                .collect();
            f.data_rank = input.data_rank;
            if verify {
                let mut again = input;
                again.callees.clone_from(&e.input_callees);
                run_all(m, p, sym_id(id), &mut again, tables);
                let key =
                    |g: &Func| idents.key(&m.symbols, Hash128::default(), sym_id(id), g, p.arity);
                assert!(
                    key(&again) == key(&f),
                    "the stored finish of {} differs from its finish again",
                    f.name
                );
            }
            m.funcs[id] = Some(f);
        }
    }

    /// Stores each running function's entry, and reports what ran.
    fn store_runs(&mut self, m: &Module, arity: &Arity) {
        let (Some(store), Some(idents)) = (self.store, &self.idents) else {
            return;
        };
        let mut reused = 0;
        let mut ran = Vec::new();
        let mut work = Vec::new();
        for (slot, f) in self.slots.iter().zip(&m.funcs) {
            let Some(f) = f else { continue };
            match slot {
                Slot::Reused(_) => reused += 1,
                Slot::Live(run) => {
                    ran.push(f.name.clone());
                    work.extend(run.as_deref().map(|run| (run, f)));
                }
            }
        }
        let symbols = &m.symbols;
        let entries = hd_sched::par_map(&work, |&(run, f)| {
            Some((run.key, run.write(symbols, idents, f, arity)?))
        });
        for (key, bytes) in entries.into_iter().flatten() {
            store.put_finished(key, &bytes);
        }
        drop(hd_base::trace::span("phase", || {
            format!("link: finish ran {}, reused {reused}", ran.len())
        }));
        store.report_finished(ran, reused);
    }
}

/// Every segment of function `id`, and its lookup tables, over the data
/// the link has made.
fn run_all(m: &mut Module, p: &Pipeline<'_>, id: SymId, f: &mut Func, lookup: bool) {
    for s in Seg::ALL {
        p.run(s, id, f, &m.vtables);
    }
    if lookup {
        lookup_tables(m, p, id, f, &mut |_, _, _| {});
    }
}

/// Takes each lookup-table record a function makes: its bytes, alignment
/// and pointers.
type Made<'a> = dyn FnMut(&[u8], u32, &[(u32, DataAddr)]) + 'a;

/// The lookup tables of function `id` ([`Phase::Tables`]), each record
/// it makes also given to `made`.
fn lookup_tables(m: &mut Module, p: &Pipeline<'_>, id: SymId, f: &mut Func, made: &mut Made<'_>) {
    for phase in Phase::of(Segment::Tables) {
        if !p.gates.runs_phase(phase) {
            continue;
        }
        m.data_rank = f.data_rank;
        p.apply(phase, f, &mut |q, f| {
            if q == Phase::Tables {
                all(crate::tables::lower(f, |bytes, align, pointers| {
                    made(bytes, align, pointers);
                    m.static_record(bytes, align, pointers)
                }))
            } else {
                p.step(q, id, f, &m.vtables)
            }
        });
        m.data_rank = DataRank::Toolchain;
    }
}

impl Run {
    /// The entry of finished function `f`: its tables, with each symbol's
    /// arity, which the segments read, what its segments left, and the
    /// function.
    fn write(
        &self,
        symbols: &Symbols,
        idents: &Idents,
        f: &Func,
        arity: &Arity,
    ) -> Option<Vec<u8>> {
        let mut l = Local::default();
        let mut o = Out::default();
        l.summary(&self.s)?.put(&mut o);
        let g = l.func(f);
        put_func(&g, &mut o);
        g.callees.put(&mut o);
        // The tables, then the parts, which name them by local number.
        let mut t = Out::default();
        t.w.u32(VERSION);
        let syms: Vec<Sym> = l.syms.iter().map(|s| symbols.get(*s).clone()).collect();
        syms.put(&mut t);
        let arities: Vec<Option<(usize, usize)>> = l
            .syms
            .iter()
            .map(|s| arity.get(s.idx()).copied().flatten())
            .collect();
        arities.put(&mut t);
        l.tables(symbols, idents, &mut t)?;
        if l.unstorable || o.unstorable || t.unstorable || !o.tys.is_empty() || !t.tys.is_empty() {
            return None;
        }
        let mut bytes = t.w.bytes;
        bytes.extend_from_slice(&o.w.bytes);
        Some(bytes)
    }
}

impl Entry {
    /// The entry stored as `bytes` under `key`, when it is one of this
    /// version whose vtables the link has, each of whose symbols the link
    /// has or a segment named new, with the arity it had.
    fn read(
        key: Hash128,
        bytes: &[u8],
        symbols: &Symbols,
        idents: &Idents,
        arity: &Arity,
    ) -> Option<Self> {
        let i = &mut In {
            r: Reader::new(bytes),
            tys: &[],
        };
        if i.r.u32() != VERSION {
            return None;
        }
        let syms: Vec<Sym> = Wire::get(i)?;
        let arities: Vec<Option<(usize, usize)>> = Wire::get(i)?;
        let globals = Wire::get(i)?;
        let signatures = Wire::get(i)?;
        let data = Wire::get(i)?;
        let vtables: Vec<Hash128> = Wire::get(i)?;
        let vtables = (vtables.iter())
            .map(|h| idents.by_vtable.get(h).copied())
            .collect::<Option<_>>()?;
        let s: Summary = Wire::get(i)?;
        let finished = get_func(i, symbols)?;
        let finished_callees = Wire::get(i)?;
        if !i.r.ok() || !i.r.at_end() {
            return None;
        }
        let ids: Vec<Option<SymId>> = syms.iter().map(|x| symbols.find(x)).collect();
        let arities_hold = (ids.iter().zip(&arities))
            .all(|(id, want)| id.and_then(|id| arity.get(id.idx()).copied().flatten()) == *want);
        // Each symbol a summary names is the link's or one its segment or
        // an earlier one named new, which `Memo::enter` interns first.
        let by = |seg: Seg| {
            let ids = &ids;
            let added = &s.added[..=seg as usize];
            move |x: SymId| {
                let known = ids.get(local(x.0)).is_some_and(Option::is_some);
                (known || added.iter().flatten().any(|a| *a == x)).then_some(x)
            }
        };
        let named = s.values.map_syms(&mut by(Seg::Locals)).is_some()
            && s.quiet.map_syms(&mut by(Seg::Counts)).is_some()
            && (s.added.iter().flatten()).all(|x| local(x.0) < syms.len());
        (arities_hold && named && arities.len() == ids.len()).then_some(Self {
            key,
            syms,
            ids,
            globals,
            signatures,
            data,
            vtables,
            s,
            finished,
            finished_callees,
            input_callees: Vec::new(),
        })
    }

    /// The link's id of local symbol `s`, once it has one.
    fn id(&self, s: SymId) -> Option<SymId> {
        *self.ids.get(local(s.0))?
    }

    /// The link's id of local symbol `s`, interning it.
    fn intern(&mut self, symbols: &Symbols, k: usize) -> SymId {
        *self.ids[k].get_or_insert_with(|| symbols.intern(self.syms[k].clone()))
    }

    fn edge(&mut self, symbols: &Symbols, e: Edge) -> Edge {
        match e {
            Edge::Function(s) => Edge::Function(self.intern(symbols, local(s.0))),
            Edge::VTable(k) => Edge::VTable(self.vtables[k & !(LOCAL as usize)]),
        }
    }

    /// Address `at`, in the entry's numbers, in the link's data: an
    /// entry's own symbol ([`LOCAL`] set) by its content, the absolute
    /// symbol as it is.
    fn addr(&self, at: DataAddr, idents: &Idents) -> Option<DataAddr> {
        if at.data.0 & LOCAL == 0 {
            return Some(at);
        }
        let h = self.data.get(local(at.data.0))?;
        Some(DataAddr {
            data: *idents.by_data.get(h)?,
            ..at
        })
    }

    /// The finished function's numbering in the link's, interning its
    /// symbols, globals and signatures; `None` when the link lacks a data
    /// symbol it names.
    fn remap(&mut self, symbols: &Symbols, idents: &Idents) -> Option<Remap> {
        let data = (self.data.iter())
            .map(|h| idents.by_data.get(h).copied())
            .collect::<Option<_>>()?;
        Some(Remap {
            syms: (0..self.syms.len())
                .map(|k| self.intern(symbols, k))
                .collect(),
            globals: self
                .globals
                .iter()
                .map(|g| symbols.intern_global(*g))
                .collect(),
            signatures: (self.signatures.iter())
                .map(|(p, r)| symbols.intern_signature(p.clone(), r.clone()))
                .collect(),
            data,
            vtables: self.vtables.clone(),
        })
    }
}
