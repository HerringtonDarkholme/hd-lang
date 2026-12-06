//! The finish memo (#2826): a release link's per-function optimization
//! ([`Module::optimize`]), stored so a later link can reuse it, as LLVM
//! `ThinLTO`'s cache stores a module's backend output and rustc a query's
//! result with the reads it recorded.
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
//! the chain.
//!
//! An entry names symbols, globals and signatures in tables of its own,
//! as a stored unit does (`Symbols::unit`), and data symbols and vtables
//! by content ([`Idents`]), as an object names its symbols for wasm-ld.
//! Where hd differs from `ThinLTO`: the whole-program steps read the
//! segments' output, not the input's summary, so each segment stores the
//! summary the next step reads.

use std::collections::BTreeSet;

use hd_base::{Hash128, HashMap, StableHasher};
use hd_layout::Val;

use super::wire::{Out, Wire, put_func};
use super::{
    DataAddr, DataId, Edge, Func, Global, GlobalId, Ins, LOCAL, Module, SigId, Sym, SymId, Symbols,
};
use crate::opt::{Arity, Quiet, Values};
use crate::static_data::DataRank;

/// The version of an entry's form: an entry of another is a miss.
const VERSION: u32 = 1;

/// The segments of a function's optimization, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seg {
    Locals,
    Counts,
    Quiet,
    Tests,
    Rules,
}

/// The pipeline's settings and the whole-program answers known so far.
pub(super) struct Pipeline<'a> {
    pub(super) arity: &'a Arity,
    pub(super) counts: crate::count_tests::Counts,
    /// Whether the known counts inline (`opt::inline_counts`).
    pub(super) inline: bool,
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
        h.hash(c.retain);
        h.u8(u8::from(c.acyclic));
        h.u8(u8::from(c.known_inlined));
        h.hash(c.skipped.unwrap_or_default());
        h.u8(u8::from(c.skipped.is_some()));
        h.u8(u8::from(self.inline));
        h.finish()
    }

    /// Runs segment `seg` of function `id`; gives whether it inlined
    /// counts (`Quiet`).
    fn run(&self, seg: Seg, id: SymId, f: &mut Func, vtables: &[super::VTable]) -> bool {
        let arity = self.arity;
        match seg {
            Seg::Locals => {
                crate::opt::fold_local_constants(f, &|_, _| None);
                crate::opt::locals(f, arity);
            }
            Seg::Counts => {
                let params = self.params.get(id.idx()).map_or(&[][..], Vec::as_slice);
                if crate::opt::static_counts(f, self.counts.retain, arity, params) {
                    crate::opt::locals(f, arity);
                }
            }
            Seg::Quiet => {
                let free = |s: SymId| self.free.get(s.idx()).copied().flatten();
                if crate::opt::drop_quiet_calls(f, &free) {
                    crate::opt::locals(f, arity);
                }
                if self.inline && crate::opt::inline_counts(f, self.counts.acyclic) {
                    crate::opt::locals(f, arity);
                    return true;
                }
            }
            Seg::Tests => {
                if self.any_inlined {
                    f.rebuild_callees();
                }
                // Glue, a helper, a count shim or a cell's release glue,
                // keeps its counts plain calls: the runtime's count
                // functions test null and static data, and a collection's
                // trace hands each release to `visit` there. A lowering
                // interns at most one new symbol (the checked build's
                // `skipped`) and one new global (`Global::Tracing`), so
                // each table's ids end the same at any thread count.
                let glue = matches!(
                    &*f.symbol(id),
                    Sym::Helper(_) | Sym::Shim(..) | Sym::CellDrop(_)
                );
                if !glue && crate::count_tests::lower(f, self.counts) {
                    crate::opt::locals(f, arity);
                    f.rebuild_callees();
                }
            }
            Seg::Rules => {
                let words = |k: usize, offset: u64| super::static_word(vtables.get(k)?, offset);
                // Branches and labels that only fall through split the
                // straight-line runs the local rules read.
                if crate::opt::blocks(f, arity) {
                    crate::opt::locals(f, arity);
                }
                if crate::opt::fold_local_constants(f, &words) {
                    crate::opt::locals(f, arity);
                    crate::opt::blocks(f, arity);
                    f.rebuild_callees();
                }
                if crate::opt::delete_empty_loops(f) {
                    crate::opt::locals(f, arity);
                    crate::opt::blocks(f, arity);
                }
                crate::opt::coalesce(f);
                if crate::opt::version_loop_bounds(f) {
                    crate::opt::locals(f, arity);
                    crate::opt::coalesce(f);
                }
                if crate::opt::drops(f) {
                    crate::opt::locals(f, arity);
                }
            }
        }
        false
    }
}

/// The symbols a body names.
fn named(f: &Func) -> BTreeSet<SymId> {
    (f.body.iter())
        .filter_map(|ins| match *ins {
            Ins::Call(s, _)
            | Ins::TableSlot(s)
            | Ins::Glue(s)
            | Ins::DrainGlue(s)
            | Ins::Descriptor(s, _) => Some(s),
            _ => None,
        })
        .collect()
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
}

/// A running function's key and what its segments left so far.
pub(super) struct Run {
    key: Hash128,
    s: Summary,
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
fn sym_content(s: &Sym) -> Option<Hash128> {
    let mut o = Out::default();
    s.put(&mut o);
    let mut h = StableHasher::new("sym");
    h.bytes(&o.w.bytes);
    o.tys.is_empty().then(|| h.finish())
}

impl Idents {
    fn new(m: &Module) -> Self {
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
        (!o.unstorable && o.tys.is_empty()).then(|| h.finish())
    }
}

/// A stored function's own tables while it is written: each link id it
/// names, by its local number (with [`LOCAL`] set).
#[derive(Default)]
struct Local {
    syms: Vec<SymId>,
    sym_at: HashMap<SymId, u32>,
    globals: Vec<GlobalId>,
    global_at: HashMap<GlobalId, u32>,
    signatures: Vec<SigId>,
    data: Vec<DataId>,
    data_at: HashMap<DataId, u32>,
    vtables: Vec<usize>,
    vtable_at: HashMap<usize, u32>,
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
    fn sym(&mut self, s: SymId) -> SymId {
        SymId(local_of(&mut self.syms, &mut self.sym_at, s))
    }
    fn vtable(&mut self, k: usize) -> usize {
        local_of(&mut self.vtables, &mut self.vtable_at, k) as usize
    }
    fn addr(&mut self, at: DataAddr) -> DataAddr {
        if at.data.0 >= DataId::ABS.0 {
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
    fn ins(&mut self, ins: &mut Ins) {
        match ins {
            Ins::Call(s, _)
            | Ins::TableSlot(s)
            | Ins::Glue(s)
            | Ins::DrainGlue(s)
            | Ins::Descriptor(s, _) => *s = self.sym(*s),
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
    fn func(&mut self, f: &Func) -> Func {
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
    fn tables(&self, symbols: &Symbols, idents: &Idents, o: &mut Out) -> Option<()> {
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

/// The memo of one link's optimization: each function's [`Run`], when
/// it can be stored.
pub(super) struct Memo<'a> {
    store: Option<&'a dyn crate::UnitStore>,
    idents: Option<Idents>,
    runs: Vec<Option<Box<Run>>>,
}

impl<'a> Memo<'a> {
    /// The memo over `m`'s functions, each keyed by its input.
    pub(super) fn start(
        m: &Module,
        p: &Pipeline<'_>,
        store: Option<&'a dyn crate::UnitStore>,
    ) -> Self {
        let Some(store) = store else {
            return Self {
                store,
                idents: None,
                runs: m.funcs.iter().map(|_| None).collect(),
            };
        };
        let settings = p.settings(store.fingerprint());
        let idents = Idents::new(m);
        let ids: Vec<SymId> = (0..m.funcs.len()).map(sym_id).collect();
        let (symbols, funcs) = (&m.symbols, &m.funcs);
        let runs = hd_sched::par_map(&ids, |&id| {
            let key = idents.key(symbols, settings, id, funcs[id.idx()].as_ref()?, p.arity)?;
            Some(Box::new(Run {
                key,
                s: Summary::default(),
            }))
        });
        Self {
            store: Some(store),
            idents: Some(idents),
            runs,
        }
    }

    /// Makes room for functions a reach defined, which are not stored,
    /// and forgets those it dropped.
    fn sync(&mut self, m: &Module) {
        self.runs.resize_with(m.funcs.len(), || None);
        for (run, f) in self.runs.iter_mut().zip(&m.funcs) {
            if f.is_none() {
                *run = None;
            }
        }
    }

    /// Runs segment `seg` of each function, on the task's threads; gives
    /// whether any function inlined counts (`Quiet`).
    pub(super) fn run(&mut self, m: &mut Module, p: &Pipeline<'_>, seg: Seg) -> bool {
        self.sync(m);
        let vtables = &m.vtables;
        let mut work: Vec<(&mut Option<Func>, &mut Option<Box<Run>>)> =
            m.funcs.iter_mut().zip(&mut self.runs).collect();
        let inlined = std::sync::atomic::AtomicBool::new(false);
        hd_sched::par_each_mut(&mut work, |k, (f, run)| {
            let Some(f) = f.as_mut() else { return };
            let before = run.as_ref().map(|_| named(f));
            let did = p.run(seg, sym_id(k), f, vtables);
            if did {
                inlined.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if let (Some(run), Some(before)) = (run, before) {
                run.s.capture(seg, sym_id(k), f, p, did, &before);
            }
        });
        inlined.into_inner()
    }

    /// Each function's [`Values`], for `static_values`.
    pub(super) fn values(&self, m: &Module, arity: &Arity) -> Vec<Option<Values>> {
        let ids: Vec<usize> = (0..m.funcs.len()).collect();
        let funcs = &m.funcs;
        hd_sched::par_map(&ids, |&k| match &self.runs[k] {
            Some(run) => Some(run.s.values.clone()),
            None => funcs[k].as_ref().map(|f| crate::opt::values(f, arity)),
        })
    }

    /// Each function's [`Quiet`], for `quiet_functions`.
    pub(super) fn quiet(&self, m: &Module) -> Vec<Option<Quiet>> {
        (self.runs.iter().zip(&m.funcs).enumerate())
            .map(|(k, (run, f))| match run {
                Some(run) => Some(run.s.quiet.clone()),
                None => Some(crate::opt::quiet(&m.symbols.get(sym_id(k)), f.as_ref()?)),
            })
            .collect()
    }

    /// The lookup tables, one function after another in symbol order,
    /// each recorded; then each function's entry is stored.
    pub(super) fn finish(mut self, m: &mut Module, p: &Pipeline<'_>, tables: bool) {
        self.sync(m);
        for id in (0..m.funcs.len()).filter(|_| tables) {
            let Some(mut f) = m.funcs[id].take() else {
                continue;
            };
            m.data_rank = f.data_rank;
            let mut made = Vec::new();
            let lowered = crate::tables::lower(&mut f, |bytes, align, pointers| {
                made.push((bytes.to_vec(), align, pointers.to_vec()));
                m.static_record(bytes, align, pointers)
            });
            m.data_rank = DataRank::Toolchain;
            if lowered {
                crate::opt::locals(&mut f, p.arity);
                crate::opt::coalesce(&mut f);
            }
            if let Some(run) = &mut self.runs[id] {
                run.s.records = made;
            }
            m.funcs[id] = Some(f);
        }
        let (Some(store), Some(idents)) = (self.store, &mut self.idents) else {
            return;
        };
        idents.add_data(m);
        let work: Vec<(&Run, &Func)> = (self.runs.iter().zip(&m.funcs))
            .filter_map(|(run, f)| Some((run.as_deref()?, f.as_ref()?)))
            .collect();
        let (symbols, idents) = (&m.symbols, &*idents);
        let entries = hd_sched::par_map(&work, |&(run, f)| {
            Some((run.key, run.write(symbols, idents, f, p.arity)?))
        });
        for (key, bytes) in entries.into_iter().flatten() {
            store.put_finished(key, &bytes);
        }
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
        if o.unstorable || t.unstorable || !o.tys.is_empty() || !t.tys.is_empty() {
            return None;
        }
        let mut bytes = t.w.bytes;
        bytes.extend_from_slice(&o.w.bytes);
        Some(bytes)
    }
}
