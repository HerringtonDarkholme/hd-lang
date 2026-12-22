//! Whole-program pointer-loan decisions, after instance and layout resolution.
//!
//! The checker places each loan as `LoanBegin`/`LoanClose` statements; this
//! link-time pass reads each loan's range from them and keeps the loans an
//! access in range may meet. The context supplies program facts; this pass
//! alone computes source-deduplicated accesses, transitive call effects,
//! trait payload types and kept loan sites.

use crate::ir::{Body, NONE, Place, PlaceRoot, Proj, Root, Tag, loan_word};
use hd_base::{DefId, HashMap, HashSet, InstId, NodeIdx, SliceSort as _};
use hd_types::{Ty, TyList};

mod owners;
use owners::{Owners, Positions};

/// An instruction's instance, its loan origin, and the crossed dereference.
/// `u32::MAX` denotes a whole pointer; `u32::MAX - 1` a result's inner object.
pub type LoanSite = (InstId, u32, u32);
type Source = (DefId, TyList, u16, NodeIdx, u32);

/// Resolved reference layout, with the declaration's mutability.
#[derive(Clone, Copy)]
pub struct Reference {
    pub target: Ty,
    pub whole: bool,
    pub fat: bool,
    pub mutable: bool,
}

/// Resolved call edges. A missing edge has no ordinary TIR body.
pub struct Call {
    pub default: bool,
    pub callees: Option<Vec<Option<InstId>>>,
}

/// One reachable trait conversion and its vtable's trait/supertrait order.
pub struct Conversion {
    pub from: Ty,
    pub traits: Vec<DefId>,
}

/// Read-only whole-program facts. None of the four answer tables is an input.
pub trait Context {
    fn order(&self) -> &[InstId];
    fn body(&self, id: InstId) -> Option<&Body>;
    /// Original-order instructions belonging to this instance's sub-body.
    fn instructions(&self, id: InstId) -> &[usize];
    fn source(&self, id: InstId) -> Option<(DefId, TyList, u16)>;
    fn reference(&self, ty: Ty) -> Option<Reference>;
    fn strip(&self, ty: Ty) -> Ty;
    /// Whether top-level binding `def` is an object a place can cross at
    /// its root.
    fn object(&self, def: DefId) -> bool;
    /// Counts one census of a body's shared locals (a work counter).
    fn shared_census(&self) {}
    fn type_crossings(&self, root: Ty, steps: &[Proj]) -> Vec<(usize, Ty)>;
    fn call(&self, id: InstId, instruction: u32) -> Option<Call>;
    /// Only a `Call` or `CallValue` has call-loan arguments. Its access
    /// row contains only callee effects, never a direct place access.
    #[allow(clippy::option_option)]
    fn receiver(&self, id: InstId, instruction: u32) -> Option<Option<bool>>;
    fn params(&self, id: InstId, instruction: u32) -> Vec<Ty>;
    fn dyn_receiver(&self, id: InstId, value: usize) -> Option<DefId>;
    fn param_locals(&self, id: InstId) -> Vec<usize>;
    fn conversions(&self) -> Vec<Conversion>;
    /// Instance `id`'s facts: `derive`'s, or those a store kept from an
    /// earlier link while their key and every program-wide answer
    /// `derive` read are unchanged, as the context records them. `types`
    /// are the program's trait payload types, which `derive` reads for
    /// each trait the instance receives through. By default, `derive`'s.
    fn instance_facts(
        &self,
        id: InstId,
        types: &HashMap<DefId, Vec<Ty>>,
        derive: &dyn Fn() -> InstanceFacts,
    ) -> InstanceFacts {
        let _ = (id, types);
        derive()
    }
    /// Maps `items`, the output in item order. A context whose link runs
    /// on several threads maps them there; by default, on this thread.
    fn map<T: Sync, R: Send>(&self, items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
        items.iter().map(f).collect()
    }
}

/// Link-time answers read by the emitter. No loan policy lives in the reader.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Decisions {
    pub kept: HashSet<LoanSite>,
    /// Some live loan leaves its defining function.
    pub returned: bool,
    /// Per instance and access instruction, the objects its place crosses
    /// ([`place_crossings`]), where it crosses any: the accesses the
    /// backend checks, each with the binding its root object is.
    pub crossed: HashMap<(InstId, u32), Crossed>,
    pub lent: HashMap<Ty, bool>,
    pub dyn_types: HashMap<DefId, Vec<Ty>>,
}

/// One instruction's own accesses through a counted pointer: the types
/// it writes and reads, each with the owner label of the place it
/// crosses them at (`owned_w`, `owned_r`, one per type), whether it may
/// access anything (`any`), the instances it calls, and the objects its
/// place crosses.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Access {
    pub w: Vec<Ty>,
    pub r: Vec<Ty>,
    pub any: bool,
    pub callees: Vec<InstId>,
    pub crossed: Crossed,
    pub owned_w: Vec<u32>,
    pub owned_r: Vec<u32>,
}

/// What [`decide`] derives of one instance on its own: the local
/// references that hold only whole `*T` values ([`pointer_locals`]),
/// sorted; each access instruction's [`Access`], in instruction order;
/// and whether it begins a loan. A function of the instance's body and
/// sub-body, its layouts and call targets, and the program-wide facts the
/// context answers: which bindings are objects, the callees, and the
/// payload types of each trait it receives through. A store may keep it
/// from one link to the next ([`Context::instance_facts`]).
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct InstanceFacts {
    pub pointers: Vec<usize>,
    pub accesses: Vec<(u32, Access)>,
    pub borrows: bool,
}

/// The access of instruction `at` in `accesses`, which are in
/// instruction order. Cost: a binary search.
fn access_at(accesses: &[(u32, Access)], at: u32) -> Option<&Access> {
    let k = accesses.binary_search_by_key(&at, |&(i, _)| i).ok()?;
    Some(&accesses[k].1)
}

/// What a range may access through a `*T`.
#[derive(Default, Clone, PartialEq, Eq)]
struct Eff {
    w: HashSet<Ty>,
    r: HashSet<Ty>,
    any: bool,
}

impl Eff {
    fn add(&mut self, other: &Eff) -> bool {
        let before = (self.w.len(), self.r.len(), self.any);
        self.w.extend(other.w.iter().copied());
        self.r.extend(other.r.iter().copied());
        self.any |= other.any;
        before != (self.w.len(), self.r.len(), self.any)
    }

    /// Whether a loan on `t`, exclusive when `excl`, may meet an access.
    fn meets(&self, t: Ty, excl: bool) -> bool {
        self.any || self.w.contains(&t) || (excl && self.r.contains(&t))
    }
}

/// Sorted positions for each direct effect and for infrequent callees.
/// Frequent callees keep one shared summary and one list of call positions,
/// so a wide summary is not copied into every call site.
#[derive(Default)]
struct EffectIndex<'a> {
    writes: HashMap<Ty, Positions>,
    reads: HashMap<Ty, Positions>,
    unknown: Vec<u32>,
    frequent: Vec<(&'a Eff, Vec<u32>)>,
}

impl<'a> EffectIndex<'a> {
    /// The index of an instance's `accesses`, in instruction order.
    fn new(accesses: &[(u32, Access)], summaries: &'a HashMap<InstId, Eff>) -> Self {
        let mut index = Self::default();
        let mut writes: HashMap<Ty, Vec<(u32, u32)>> = HashMap::default();
        let mut reads: HashMap<Ty, Vec<(u32, u32)>> = HashMap::default();
        let mut calls: HashMap<InstId, Vec<u32>> = HashMap::default();
        for &(position, ref acc) in accesses {
            crate::ir::flow::charge(1 + acc.callees.len());
            if acc.any
                || acc
                    .callees
                    .iter()
                    .any(|callee| summaries.get(callee).is_none_or(|effect| effect.any))
            {
                index.unknown.push(position);
                continue;
            }
            for (k, &ty) in acc.w.iter().enumerate() {
                writes
                    .entry(ty)
                    .or_default()
                    .push((position, acc.owned_w.get(k).copied().unwrap_or(0)));
                crate::ir::flow::charge(1);
            }
            for (k, &ty) in acc.r.iter().enumerate() {
                reads
                    .entry(ty)
                    .or_default()
                    .push((position, acc.owned_r.get(k).copied().unwrap_or(0)));
                crate::ir::flow::charge(1);
            }
            for &callee in &acc.callees {
                let sites = calls.entry(callee).or_default();
                if sites.last() != Some(&position) {
                    sites.push(position);
                }
            }
        }
        // At most sqrt(edges) distinct frequent callees per query. For
        // the rest, each summary entry expands into at most sqrt(edges)
        // positions, independent of how many loans are queried.
        let limit = calls.values().map(Vec::len).sum::<usize>().isqrt();
        for (callee, positions) in calls {
            let effect = &summaries[&callee];
            if positions.len() > limit {
                index.frequent.push((effect, positions));
                continue;
            }
            for &ty in &effect.w {
                writes
                    .entry(ty)
                    .or_default()
                    .extend(positions.iter().map(|&p| (p, 0)));
                crate::ir::flow::charge(positions.len());
            }
            for &ty in &effect.r {
                reads
                    .entry(ty)
                    .or_default()
                    .extend(positions.iter().map(|&p| (p, 0)));
                crate::ir::flow::charge(positions.len());
            }
        }
        index.writes = writes
            .into_iter()
            .map(|(ty, rows)| (ty, Positions::new(rows)))
            .collect();
        index.reads = reads
            .into_iter()
            .map(|(ty, rows)| (ty, Positions::new(rows)))
            .collect();
        index
    }

    fn hits(positions: &[u32], from: u32, to: u32, excluded: &[u32]) -> bool {
        let start = positions.partition_point(|&position| {
            crate::ir::flow::charge(1);
            position < from
        });
        for &position in &positions[start..] {
            crate::ir::flow::charge(1);
            if position >= to {
                return false;
            }
            if !excluded.contains(&position) {
                return true;
            }
        }
        false
    }

    fn meets(
        &self,
        from: u32,
        to: u32,
        excluded: &[u32],
        ty: Ty,
        exclusive: bool,
        scope: Option<(u32, u32)>,
    ) -> bool {
        Self::hits(&self.unknown, from, to, excluded)
            || self
                .writes
                .get(&ty)
                .is_some_and(|p| p.foreign(from, to, excluded, scope))
            || exclusive
                && self
                    .reads
                    .get(&ty)
                    .is_some_and(|p| p.foreign(from, to, excluded, scope))
            || self.frequent.iter().any(|(effect, positions)| {
                crate::ir::flow::charge(1);
                effect.meets(ty, exclusive) && Self::hits(positions, from, to, excluded)
            })
    }
}

/// An instance's accesses as [`accesses`] makes them: a row per access
/// instruction, in instruction order, with no table. The instructions
/// come in order, so each one's own parts go to the last row; a lend to
/// an earlier read finds that read's row by binary search. A lend to a
/// read with no row yet waits in `late`, and one to a later read in
/// `early`: each row then takes its parts in the order the walk gives
/// them, as a table's entry did. Cost: O(log rows) per lend, and a sort
/// of the waiting lends, which are rare.
#[derive(Default)]
struct Rows {
    done: Vec<(u32, Access)>,
    /// Lends to an earlier instruction with no row, in lend order.
    late: Vec<(u32, bool, Ty)>,
    /// Lends to a later instruction, by its position, then lend order:
    /// each names its lend in `ahead`.
    early: std::collections::BinaryHeap<std::cmp::Reverse<(u32, usize)>>,
    ahead: Vec<(bool, Ty)>,
}

/// Lends `target` to an access, exclusively when `mutable`, once.
fn lend_into(acc: &mut Access, mutable: bool, target: Ty) {
    let (seen, owned) = if mutable {
        (&mut acc.w, &mut acc.owned_w)
    } else {
        (&mut acc.r, &mut acc.owned_r)
    };
    if !seen.contains(&target) {
        seen.push(target);
        owned.push(0);
    }
}

impl Rows {
    /// Starts instruction `at`: the lends that wait for it go to its row,
    /// and those to a position the walk passed by, which has no row, wait
    /// with the late ones, ahead of every later lend to it.
    fn reach(&mut self, at: u32) {
        while let Some(&std::cmp::Reverse((pos, seq))) = self.early.peek()
            && pos <= at
        {
            self.early.pop();
            let (mutable, target) = self.ahead[seq];
            if pos == at {
                lend_into(self.row(at), mutable, target);
            } else {
                self.late.push((pos, mutable, target));
            }
        }
    }

    /// The row of instruction `at`, the walk's current one.
    fn row(&mut self, at: u32) -> &mut Access {
        if self.done.last().is_none_or(|&(i, _)| i != at) {
            self.done.push((at, Access::default()));
        }
        let last = self.done.len() - 1;
        &mut self.done[last].1
    }

    /// A lend, at instruction `now`, of the read at `v`.
    fn lend(&mut self, now: u32, v: u32, mutable: bool, target: Ty) {
        if v == now {
            lend_into(self.row(now), mutable, target);
            return;
        }
        if v > now {
            self.early.push(std::cmp::Reverse((v, self.ahead.len())));
            self.ahead.push((mutable, target));
            return;
        }
        match self.done.binary_search_by_key(&v, |&(i, _)| i) {
            Ok(k) => lend_into(&mut self.done[k].1, mutable, target),
            Err(_) => self.late.push((v, mutable, target)),
        }
    }

    /// The rows, with the waiting lends merged in at their positions.
    fn finish(mut self) -> Vec<(u32, Access)> {
        while let Some(std::cmp::Reverse((pos, seq))) = self.early.pop() {
            let (mutable, target) = self.ahead[seq];
            self.late.push((pos, mutable, target));
        }
        if self.late.is_empty() {
            return self.done;
        }
        // Stable: one position's lends keep their order.
        self.late.sort_stable_by_key(|&(pos, ..)| pos);
        let mut out = Vec::with_capacity(self.done.len() + self.late.len());
        let mut rows = self.done.into_iter().peekable();
        for (pos, mutable, target) in self.late {
            while let Some(row) = rows.next_if(|&(i, _)| i <= pos) {
                out.push(row);
            }
            if out.last().is_none_or(|&(i, _)| i != pos) {
                out.push((pos, Access::default()));
            }
            let last = out.len() - 1;
            lend_into(&mut out[last].1, mutable, target);
        }
        out.extend(rows);
        out
    }
}

/// The accesses of each instruction, from TIR operations and resolved facts.
fn accesses(
    cx: &impl Context,
    types: &HashMap<DefId, Vec<Ty>>,
    id: InstId,
    b: &Body,
    roots: &Roots,
) -> Vec<(u32, Access)> {
    let mut rows = Rows::default();
    // The sites whose shared loan becomes exclusive at their call.
    let activated: HashSet<u32> = (cx.instructions(id).iter())
        .filter(|&&i| b.tags[i] == Tag::LoanBegin && b.data[i][1] & loan_word::ACTIVATE != 0)
        .map(|&i| b.data[i][0])
        .collect();
    for &i in cx.instructions(id) {
        let iu = crate::ir::u32_of(i);
        rows.reach(iu);
        match b.tags[i] {
            // A call's loan on a `*T` it lends is an access of the whole
            // object at the pointer's read, whether or not the call is
            // still there: an inlined callee whose own accesses fold away
            // (`alias.len()` discarded) still lends, and its check panics
            // `borrow-conflict` (`ref.convert.lend.loan`).
            Tag::LoanBegin if b.data[i][1] & loan_word::ACTIVATE == 0 => {
                let [site, word] = b.data[i];
                let v = site as usize;
                if b.tags.get(v) == Some(&Tag::Read)
                    && let Some(Reference {
                        target,
                        whole: true,
                        fat: false,
                        ..
                    }) = cx.reference(b.ty[v])
                {
                    let mutable = word & loan_word::EXCL != 0 || activated.contains(&site);
                    rows.lend(iu, site, mutable, target);
                }
            }
            Tag::Store | Tag::Ref | Tag::Read => {
                let Some(p) = b.decode_place(b.data[i][0]) else {
                    continue;
                };
                if !matches!(
                    p.root,
                    PlaceRoot::Local(_) | PlaceRoot::Value(_) | PlaceRoot::Global(..)
                ) {
                    continue;
                }
                let crossed = place_crossings(cx, b, roots, &p);
                let write = match b.tags[i] {
                    Tag::Store => true,
                    Tag::Ref => mutable(cx, b.ty[i]),
                    _ => false,
                };
                let erased = if b.tags[i] == Tag::Ref {
                    cx.dyn_receiver(id, i)
                } else {
                    None
                };
                let last = crossed.steps.len().wrapping_sub(1);
                let acc = rows.row(iu);
                if let Some(payloads) = erased.and_then(|tr| types.get(&tr)) {
                    let (seen, owned) = if write {
                        (&mut acc.w, &mut acc.owned_w)
                    } else {
                        (&mut acc.r, &mut acc.owned_r)
                    };
                    seen.extend_from_slice(payloads);
                    owned.resize(seen.len(), 0);
                }
                acc.crossed = crossed.clone();
                for (n, &(step, object)) in crossed.steps.iter().enumerate() {
                    let owner = if step == 0 {
                        roots.owners.label(roots.owners.place(&p))
                    } else {
                        0
                    };
                    if write && n == last && erased.is_none() {
                        acc.w.push(object);
                        acc.owned_w.push(owner);
                    } else {
                        acc.r.push(object);
                        acc.owned_r.push(owner);
                    }
                }
            }
            Tag::Await | Tag::AwaitValue | Tag::AwaitAll => {
                rows.row(iu).any = true;
            }
            _ => {}
        }
        let target = cx.call(id, iu);
        let is_call = matches!(b.tags[i], Tag::Call | Tag::CallValue | Tag::DefaultCall);
        if is_call || target.as_ref().is_some_and(|c| c.default) {
            match target.and_then(|c| c.callees) {
                Some(edges) => {
                    for edge in edges {
                        match edge {
                            Some(c) => rows.row(iu).callees.push(c),
                            None => rows.row(iu).any = true,
                        }
                    }
                }
                None => rows.row(iu).any = true,
            }
        }
        // A pointer lent to a local-reference parameter is accessed at its read.
        if let Some(receiver) = cx.receiver(id, iu) {
            let params = cx.params(id, iu);
            for (k, a) in call_args(b, i).into_iter().enumerate() {
                let Some(v) = b.direct_value(a) else {
                    continue;
                };
                if b.tags[v] != Tag::Read {
                    continue;
                }
                for (mutable, target) in
                    lent_objects(cx, types, id, b, params.get(k), v, k, receiver)
                {
                    rows.lend(iu, crate::ir::u32_of(v), mutable, target);
                }
            }
        }
    }
    rows.finish()
}

/// Compute the complete link-time loan table, preserving content/source order.
///
/// Each instance's facts (its roots and accesses, then its kept loans) are
/// its own, so they are mapped on the context's threads ([`Context::map`])
/// and folded in instance order, as rustc maps its codegen units and then
/// merges them in a fixed order: the table is the same at any thread count.
#[must_use]
pub fn decide(cx: &(impl Context + Sync)) -> Decisions {
    let dyn_types = dyn_types(cx);
    let order = cx.order();
    // Each distinct body's read roots and shared locals, once.
    let mut bodies: Vec<&Body> = Vec::new();
    let mut body_at: HashMap<usize, usize> = HashMap::default();
    for id in order {
        if let (Some(b), Some(_)) = (cx.body(*id), cx.source(*id)) {
            body_at
                .entry(std::ptr::from_ref(b).addr())
                .or_insert_with(|| {
                    bodies.push(b);
                    bodies.len() - 1
                });
        }
    }
    // Made on first use: an instance whose facts a store kept reads its
    // body's only when it lends.
    let prepared: Vec<std::sync::OnceLock<Prepared>> =
        bodies.iter().map(|_| std::sync::OnceLock::new()).collect();
    let prepared_of = |b: &Body| {
        prepared[body_at[&std::ptr::from_ref(b).addr()]]
            .get_or_init(|| prepare(cx, b))
            .clone()
    };
    // Each instance's root facts and accesses.
    let facts = cx.map(order, |id| {
        let b = cx.body(*id)?;
        cx.source(*id)?;
        let derive = || {
            let (storage, shared, owners) = prepared_of(b);
            let r = Roots {
                storage,
                shared,
                owners,
                pointers: pointer_locals(cx, b, cx.instructions(*id)),
            };
            let accesses = accesses(cx, &dyn_types, *id, b, &r);
            let borrows = (cx.instructions(*id).iter()).any(|&i| b.tags[i] == Tag::LoanBegin);
            InstanceFacts {
                pointers: r.pointers,
                accesses,
                borrows,
            }
        };
        Some(cx.instance_facts(*id, &dyn_types, &derive))
    });
    // The instances of each source body: one that is its source's only
    // instance meets no copy of its accesses.
    // One table probe per instance: each instance keeps its source's
    // number, which the fold reads back without a second probe.
    let mut numbers: HashMap<(DefId, TyList, u16), usize> = HashMap::default();
    let mut copies: Vec<u32> = Vec::new();
    let source_of: Vec<usize> = (order.iter())
        .map(|id| {
            let source = cx.body(*id).and(cx.source(*id))?;
            let k = *numbers.entry(source).or_insert_with(|| {
                copies.push(0);
                copies.len() - 1
            });
            copies[k] += 1;
            Some(k)
        })
        .map(|k| k.unwrap_or(usize::MAX))
        .collect();
    let mut out = Decisions {
        dyn_types,
        ..Decisions::default()
    };
    // Each body's accesses, and the program's per-type counts.
    // The row number is also the SCC node. Only call edges need to
    // translate an arbitrary InstId back to a row.
    let mut ids = Vec::with_capacity(order.len());
    let mut accs = Vec::with_capacity(order.len());
    let mut borrowers = Vec::new();
    // An access is counted once per source instruction: the copies of a
    // body (its exclusive copy, #1118) run the same instruction, which
    // counts as the loan's own in each of them, as a recursive run of it
    // does. Its key is the instance's item, type arguments and sub-body,
    // and the instruction's source node with its rank among the body's
    // accesses at that node.
    let mut seen: HashSet<(Ty, bool, Source)> = HashSet::default();
    let mut count_w: HashMap<Ty, u32> = HashMap::default();
    let mut count_r: HashMap<Ty, u32> = HashMap::default();
    for ((id, fact), &number) in order.iter().zip(facts).zip(&source_of) {
        let (Some(b), Some((item, args, sub_body)), Some(fact)) =
            (cx.body(*id), cx.source(*id), fact)
        else {
            continue;
        };
        let only = copies.get(number) == Some(&1);
        let mut rank: HashMap<hd_base::NodeIdx, u32> = HashMap::default();
        for (j, acc) in &fact.accesses {
            let j = *j;
            if !acc.crossed.steps.is_empty() {
                out.crossed.insert((*id, j), acc.crossed.clone());
            }
            if only {
                // Its own instructions are distinct sources: each type
                // counts once per instruction.
                for (k, x) in acc.w.iter().enumerate() {
                    if !acc.w[..k].contains(x) {
                        *count_w.entry(*x).or_default() += 1;
                    }
                }
                for (k, x) in acc.r.iter().enumerate() {
                    if !acc.r[..k].contains(x) {
                        *count_r.entry(*x).or_default() += 1;
                    }
                }
                continue;
            }
            crate::work::loan_source_probes(acc.w.len() + acc.r.len());
            let node = b.syn[j as usize];
            let k = rank.entry(node).or_default();
            let source = (item, args, sub_body, node, *k);
            *k += 1;
            for x in &acc.w {
                if seen.insert((*x, true, source)) {
                    *count_w.entry(*x).or_default() += 1;
                }
            }
            for x in &acc.r {
                if seen.insert((*x, false, source)) {
                    *count_r.entry(*x).or_default() += 1;
                }
            }
        }
        if fact.borrows {
            let (storage, shared, owners) = prepared_of(b);
            let r = Roots {
                storage,
                shared,
                owners,
                pointers: fact.pointers,
            };
            borrowers.push((ids.len(), b, r));
        }
        ids.push(*id);
        accs.push(fact.accesses);
    }
    // Crossings are complete even without loans. Only kept_loans uses
    // transitive summaries, which still include non-borrowing callees.
    if borrowers.is_empty() {
        return out;
    }
    let sums = summaries(&ids, &accs);
    // Closures can share the same body's topology.
    let mut lent: Vec<&Body> = Vec::new();
    let mut lent_at: HashMap<usize, usize> = HashMap::default();
    for &(_, b, _) in &borrowers {
        lent_at
            .entry(std::ptr::from_ref(b).addr())
            .or_insert_with(|| {
                lent.push(b);
                lent.len() - 1
            });
    }
    let topos = cx.map(&lent, |b| crate::ir::Topology::new(b));
    let cx_out = &out;
    let kept = cx.map(&borrowers, |(row, b, roots)| {
        let id = ids[*row];
        let b = *b;
        let topo = &topos[lent_at[&std::ptr::from_ref(b).addr()]];
        let own_accs = &accs[*row];
        kept_loans(
            cx,
            cx_out,
            id,
            b,
            topo,
            roots,
            own_accs,
            &|t, excl, own| program(&count_w, &count_r, t, excl, own),
            &|| EffectIndex::new(own_accs, &sums),
        )
    });
    for (rows, returned) in kept {
        out.returned |= returned;
        for (site, object, excl) in rows {
            out.kept.insert(site);
            *out.lent.entry(object).or_insert(false) |= excl;
        }
    }
    out
}

/// Whether the program accesses `t` through a `*T` beyond `own`'s.
fn program(
    count_w: &HashMap<Ty, u32>,
    count_r: &HashMap<Ty, u32>,
    t: Ty,
    excl: bool,
    own: Option<&Access>,
) -> bool {
    let less = |list: Option<&Vec<Ty>>| usize::from(list.is_some_and(|l| l.contains(&t)));
    let w = count_w.get(&t).copied().unwrap_or(0) as usize - less(own.map(|a| &a.w));
    let r = count_r.get(&t).copied().unwrap_or(0) as usize - less(own.map(|a| &a.r));
    w > 0 || (excl && r > 0)
}

/// Instance `id`'s kept loans, in its instruction order: body `b` with
/// its loop structure `topo` and root facts `r`.
#[allow(clippy::too_many_arguments)]
fn kept_loans<'a>(
    cx: &impl Context,
    out: &Decisions,
    id: InstId,
    b: &Body,
    topo: &crate::ir::Topology,
    r: &Roots,
    accs: &[(u32, Access)],
    program: &dyn Fn(Ty, bool, Option<&Access>) -> bool,
    effects: &dyn Fn() -> EffectIndex<'a>,
) -> (Vec<(LoanSite, Ty, bool)>, bool) {
    let mut returned = false;
    let mut transfers = HashSet::default();
    let mut kept = Vec::new();
    // ruled out: instruction ids are u32 (`Ref`), so a body has fewer than
    // 2^32 instructions.
    let n = u32::try_from(b.tags.len()).expect("insts");
    let index = std::cell::OnceCell::new();
    let meets = |from, to, excluded: &[u32], ty, exclusive| {
        index.get_or_init(effects).meets(
            from,
            to,
            excluded,
            ty,
            exclusive,
            r.owners.scope(excluded[0], from),
        )
    };
    // Each loan's range: from its site, or from the start of a loop
    // whose next round it may outlive (a close past the loop), to its
    // last `LoanClose`, or the body's end with none. Cost: one pass over
    // the instance's instructions, then each begin's loops.
    let mut last_close: HashMap<u32, u32> = HashMap::default();
    // A two-phase site's loan becomes exclusive at its call.
    let mut activated: HashSet<u32> = HashSet::default();
    for &i in cx.instructions(id) {
        if b.tags[i] == Tag::LoanClose {
            if b.data[i][1] == loan_word::TRANSFER {
                transfers.insert(b.data[i][0]);
            }
            let end = last_close.entry(b.data[i][0]).or_insert(0);
            *end = (*end).max(u32::try_from(i).expect("insts") + 1);
        }
        if b.tags[i] == Tag::LoanBegin && b.data[i][1] & loan_word::ACTIVATE != 0 {
            activated.insert(b.data[i][0]);
        }
    }
    for &i in cx.instructions(id) {
        if b.tags[i] != Tag::LoanBegin {
            continue;
        }
        let [v, word] = b.data[i];
        if word & (loan_word::ACTIVATE | loan_word::RESULT) != 0 {
            continue;
        }
        let iu = crate::ir::u32_of(i);
        let escapes = transfers.contains(&iu);
        let hi = last_close.get(&iu).copied().unwrap_or(n);
        let mut lo = v;
        let mut l = topo.loop_of[v as usize];
        while l != NONE {
            if hi > l {
                lo = lo.min(topo.first[l as usize]);
            }
            l = topo.loop_of[l as usize];
        }
        let excl = word & loan_word::EXCL != 0 || activated.contains(&v);
        let own = access_at(accs, v);
        let before = kept.len();
        let mut last = None;
        ref_sites(cx, b, id, v, r, |site, object, x| {
            last = Some((site, object, x));
            if program(object, x, own) && (escapes || meets(lo, hi, &[v], object, x)) {
                kept.push((site, object, x));
            }
        });
        // Activation always acts on the final crossing's reservation.
        // If another crossing still needs protocol, retain that final slot
        // as well; otherwise own-effect filtering could leave it absent.
        let partial =
            before != kept.len() && activated.contains(&v) && r.owners.scope(v, lo).is_some();
        if b.tags[v as usize] == Tag::Ref && partial {
            kept.extend(last);
        }
        if b.tags[v as usize] != Tag::Ref || cx.dyn_receiver(id, v as usize).is_some() {
            // A lent `*T` (read, or forwarded to its value): its whole
            // object, or a `*dyn` receiver's payload types.
            let whole = match cx.reference(b.ty[v as usize]) {
                Some(Reference {
                    target,
                    whole: true,
                    fat: false,
                    ..
                }) => vec![target],
                _ => cx
                    .dyn_receiver(id, v as usize)
                    .and_then(|tr| out.dyn_types.get(&tr).cloned())
                    .unwrap_or_default(),
            };
            for t in whole {
                if partial || (program(t, excl, own) && (escapes || meets(lo, hi, &[v], t, excl))) {
                    kept.push(((id, v, u32::MAX), t, excl));
                }
            }
        }
        returned |= escapes && before != kept.len();
    }
    (kept, returned)
}

/// Each instance's summary: its own accesses with those of every instance
/// it reaches through calls, and `any` when one of them calls an instance
/// with no accesses row. That is a union over reachability, so it is made
/// once per strongly connected component of the call graph, in Tarjan's
/// finishing order (each after the components it calls), as LLVM's
/// interprocedural mod/ref summaries are. Cost: O(instances + call edges)
/// set unions, where a round-robin fixed point re-copied every callee's
/// summary every round, about the call graph's depth in rounds.
fn summaries(ids: &[InstId], accs: &[Vec<(u32, Access)>]) -> HashMap<InstId, Eff> {
    let at: HashMap<InstId, u32> = ids
        .iter()
        .enumerate()
        .map(|(k, id)| (*id, hd_base::scc::node(k)))
        .collect();
    // Each instance's callees with a row, in order, and whether it calls
    // one without.
    let mut unknown = vec![false; ids.len()];
    let succ: Vec<Vec<u32>> = accs
        .iter()
        .enumerate()
        .map(|(k, row)| {
            let mut out = Vec::new();
            for c in row.iter().flat_map(|(_, a)| &a.callees) {
                match at.get(c) {
                    Some(&j) => out.push(j),
                    None => unknown[k] = true,
                }
            }
            out
        })
        .collect();
    let sccs = hd_base::scc::sccs(ids.len(), |v, out| out.extend(&succ[v as usize]));
    let mut comps: Vec<Eff> = Vec::with_capacity(sccs.len());
    for (c, members) in sccs.iter().enumerate() {
        let mut e = Eff::default();
        for &m in members {
            let m = m as usize;
            for (_, acc) in &accs[m] {
                e.w.extend(acc.w.iter().copied());
                e.r.extend(acc.r.iter().copied());
                e.any |= acc.any;
            }
            e.any |= unknown[m];
            for &s in &succ[m] {
                let sc = sccs.comp[s as usize] as usize;
                if sc != c {
                    e.add(&comps[sc]);
                }
            }
        }
        comps.push(e);
    }
    ids.iter()
        .enumerate()
        .map(|(k, id)| (*id, comps[sccs.comp[k] as usize].clone()))
        .collect()
}

fn mutable(cx: &impl Context, ty: Ty) -> bool {
    cx.reference(ty).is_some_and(|r| r.mutable)
}

/// Objects a whole-pointer argument lends as a local reference, including dyn
/// receiver payloads. The trait payload table is computed by this pass.
#[allow(clippy::too_many_arguments)]
fn lent_objects(
    cx: &impl Context,
    types: &HashMap<DefId, Vec<Ty>>,
    id: InstId,
    b: &Body,
    param: Option<&Ty>,
    v: usize,
    k: usize,
    receiver: Option<bool>,
) -> Vec<(bool, Ty)> {
    let value = b.ty[v];
    if let Some(Reference {
        target,
        whole: true,
        fat: false,
        ..
    }) = cx.reference(value)
    {
        if let (0, Some(mutable)) = (k, receiver) {
            return vec![(mutable, target)];
        }
        if let Some(Reference {
            whole: false,
            fat: false,
            mutable,
            ..
        }) = param.and_then(|t| cx.reference(*t))
        {
            return vec![(mutable, target)];
        }
    }
    match (k, receiver, cx.dyn_receiver(id, v)) {
        (0, Some(mutable), Some(tr)) => types
            .get(&tr)
            .into_iter()
            .flatten()
            .map(|&t| (mutable, t))
            .collect(),
        _ => Vec::new(),
    }
}

/// Class-hierarchy payload types, preserving conversion/parent encounter order.
fn dyn_types(cx: &impl Context) -> HashMap<DefId, Vec<Ty>> {
    let mut out: HashMap<DefId, Vec<Ty>> = HashMap::default();
    for conversion in cx.conversions() {
        let object = cx
            .reference(conversion.from)
            .map_or(conversion.from, |r| r.target);
        let object = cx.strip(object);
        for tr in conversion.traits {
            let types = out.entry(tr).or_default();
            if !types.contains(&object) {
                types.push(object);
            }
        }
    }
    out
}

/// A reference's or a lent pointer read's crossed objects. Only a `&mut`
/// reference's last one takes an exclusive loan: a read only reads the
/// pointer slot it crosses last.
fn ref_sites(
    cx: &impl Context,
    b: &Body,
    id: InstId,
    v: u32,
    roots: &Roots,
    mut f: impl FnMut(LoanSite, Ty, bool),
) {
    let Some(p) = b.decode_place(b.data[v as usize][0]) else {
        return;
    };
    let crossed = place_crossings(cx, b, roots, &p);
    let exclusive = b.tags[v as usize] == Tag::Ref
        && mutable(cx, b.ty[v as usize])
        && cx.dyn_receiver(id, v as usize).is_none();
    let last = crossed.steps.len().wrapping_sub(1);
    for (n, (k, object)) in crossed.steps.into_iter().enumerate() {
        f(
            (id, v, u32::try_from(k).expect("steps")),
            object,
            exclusive && n == last,
        );
    }
}

fn call_args(b: &Body, i: usize) -> Vec<u32> {
    b.call_args(i)
        .iter()
        .copied()
        .filter(|&v| v < crate::ir::u32_of(i))
        .collect()
}

/// The objects an access's place crosses ([`place_crossings`]): each
/// crossed step with the type of the object it reaches, and the binding
/// whose object it crosses at its root ([`ROOT`]), when it does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Crossed {
    pub root: Option<PlaceRoot>,
    pub steps: Vec<(usize, Ty)>,
}

/// The step index of a place's root object: a variable a closure shares
/// (its cell) or a top-level binding that is an object, which the place
/// crosses before its first step.
pub const ROOT: usize = u32::MAX as usize - 2;

/// The step index of a dereference on the place of the read a place's
/// root value is ([`root_read`]): `READ + k` for its step `k`.
pub const READ: usize = 1 << 30;

/// The binding place `p` takes its storage from, through its root's chain
/// of reads (`roots`, [`Body::read_roots`], built once per body). Reading
/// a named binding stops there: a stored counted copy does not inherit
/// the original binding's loan identity.
fn binding(roots: &[Root], place: &Place) -> Option<PlaceRoot> {
    let root = match place.root {
        root @ (PlaceRoot::Local(_) | PlaceRoot::Global(..)) => return Some(root),
        PlaceRoot::Value(value) => roots.get(value.as_inst()?.0 as usize)?,
        PlaceRoot::Ptr(_) => return None,
    };
    match *root {
        Root::Local(l) => Some(PlaceRoot::Local(hd_base::LocalId::from_raw(l))),
        Root::Global(def, ty) => Some(PlaceRoot::Global(def, ty)),
        _ => None,
    }
}

/// The top-level binding place `p` starts from, through its Read roots.
#[must_use]
pub fn global_root(roots: &[Root], p: &Place) -> Option<(DefId, Ty)> {
    match binding(roots, p)? {
        PlaceRoot::Global(def, ty) => Some((def, ty)),
        _ => None,
    }
}

/// The read whose value place `p` starts at, and that read's place, as a
/// loop over `&mut p.items` makes: the read's dereferences are crossed
/// too.
#[must_use]
pub fn root_read(b: &Body, p: &Place) -> Option<(u32, Place)> {
    let PlaceRoot::Value(r) = p.root else {
        return None;
    };
    let r = r.as_inst()?.0;
    if b.tags.get(r as usize) != Some(&Tag::Read) {
        return None;
    }
    let q = b.decode_place(b.data[r as usize][0])?;
    matches!(q.root, PlaceRoot::Local(_) | PlaceRoot::Global(..)).then_some((r, q))
}

/// The type of a place's root.
#[must_use]
pub fn root_ty(b: &Body, root: PlaceRoot) -> Option<Ty> {
    match root {
        PlaceRoot::Local(l) => Some(b.local_ty[l.idx()]),
        PlaceRoot::Global(_, t) => Some(t),
        PlaceRoot::Value(r) => r.as_inst().map(|v| b.ty[v.0 as usize]),
        PlaceRoot::Ptr(_) => None,
    }
}

/// An instance's root facts: where each read's value is stored, the
/// locals a closure shares (each in a cell, an object a place crosses at
/// its root), and the local references that hold only whole `*T` values.
struct Roots {
    storage: std::sync::Arc<Vec<Root>>,
    shared: std::sync::Arc<HashSet<usize>>,
    /// Sorted ([`InstanceFacts::pointers`]).
    pointers: Vec<usize>,
    owners: std::sync::Arc<Owners>,
}

/// A body's shared root facts ([`prepare`]).
type Prepared = (
    std::sync::Arc<Vec<Root>>,
    std::sync::Arc<HashSet<usize>>,
    std::sync::Arc<Owners>,
);

/// Each body's shared root facts: its read roots and its shared locals.
/// A body's read roots and the locals its closures share, which every
/// instance of the body reads.
fn prepare(cx: &impl Context, b: &Body) -> Prepared {
    cx.shared_census();
    let recursive = super::RecursiveBindings::new(b);
    let shared = (0..b.len())
        .filter(|&ci| b.tags[ci] == Tag::Closure)
        .flat_map(|ci| super::closure_captures(b, ci, &recursive))
        .filter_map(|(l, shared)| shared.then_some(l.idx()))
        .chain(
            b.inlined
                .shared
                .iter()
                .map(|&(_, c)| b.cap_local[c as usize].idx()),
        )
        .collect();
    (
        std::sync::Arc::new(storage_roots(b)),
        std::sync::Arc::new(shared),
        std::sync::Arc::new(Owners::new(b)),
    )
}

/// Where each read's value is stored, as [`Body::read_roots`] says,
/// except that a moved value is its own: `Read move [$c]` takes the value
/// out of `$c`, which may then be dropped, so a place rooted at the moved
/// value, or at a read of it, crosses none of `$c`'s objects. Cost: one
/// pass over the body.
fn storage_roots(b: &Body) -> Vec<Root> {
    let mut roots = b.read_roots();
    for i in 0..b.len() {
        if b.tags[i] != Tag::Read {
            continue;
        }
        if b.data[i][1] == crate::ir::ReadMode::Move as u32 {
            roots[i] = Root::Other;
        } else if let Root::Value(v) = b.view(b.data[i][0]).root
            && (v as usize) < i
        {
            roots[i] = roots[v as usize];
        }
    }
    roots
}

/// The local references of `b` that hold only whole `*T` values: every
/// whole store of one, among `instructions`, stores a `*T` read, as an
/// inlined callee's `&T` parameter bound to a `*T` argument does. Such a
/// reference is the address of the object, so a place through it
/// crosses that object. Sorted.
fn pointer_locals(cx: &impl Context, b: &Body, instructions: &[usize]) -> Vec<usize> {
    let thin_local = |t: Ty| cx.reference(t).is_some_and(|r| !r.whole && !r.fat);
    let whole_ptr = |t: Ty| cx.reference(t).is_some_and(|r| r.whole && !r.fat);
    let mut ok: HashMap<usize, bool> = HashMap::default();
    for &i in instructions {
        let Some((l, true)) = b.stored_local(i) else {
            continue;
        };
        let l = l.idx();
        if !thin_local(b.local_ty[l]) {
            continue;
        }
        let pointer = b
            .direct_value(b.data[i][1])
            .is_some_and(|v| whole_ptr(b.ty[v]));
        *ok.entry(l).or_insert(true) &= pointer;
    }
    let mut out: Vec<usize> = ok.into_iter().filter(|(_, y)| *y).map(|(l, _)| l).collect();
    out.sort_stable();
    out
}

/// The objects place `p` crosses: its root's (a shared variable's cell,
/// or a top-level binding that is an object), a `*T`-only local
/// reference's referent, each dereference of the read its root value is,
/// and each dereference of its own (`Context::type_crossings`).
fn place_crossings(cx: &impl Context, b: &Body, roots: &Roots, p: &Place) -> Crossed {
    let mut out = Crossed::default();
    let Some(root) = root_ty(b, p.root) else {
        return out;
    };
    let binding = binding(&roots.storage, p);
    if let Some(PlaceRoot::Local(l)) = binding
        && roots.shared.contains(&l.idx())
    {
        out.root = binding;
        out.steps.push((ROOT, b.local_ty[l.idx()]));
    } else if let Some(PlaceRoot::Global(def, ty)) = binding
        && cx.object(def)
    {
        out.root = binding;
        out.steps.push((ROOT, ty));
    }
    if let PlaceRoot::Local(l) = p.root
        && p.proj.first() == Some(&Proj::Deref)
        && roots.pointers.binary_search(&l.idx()).is_ok()
        && let Some(r) = cx.reference(b.local_ty[l.idx()])
    {
        out.steps.push((0, r.target));
    }
    if let Some((_, q)) = root_read(b, p)
        && let Some(qt) = root_ty(b, q.root)
    {
        let read = cx.type_crossings(qt, &q.proj).into_iter();
        out.steps.extend(read.map(|(k, t)| (READ + k, t)));
    }
    out.steps.extend(cx.type_crossings(root, &p.proj));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage_body(locals: usize) -> crate::ir::TirBuilder {
        let mut builder = crate::ir::TirBuilder::new(DefId::from_raw(0), crate::ir::BodyKind::Fn);
        builder.body_mut().local_ty = vec![Ty::VOID; locals];
        builder
    }

    fn storage_read(body: &mut crate::ir::TirBuilder, root: PlaceRoot) -> crate::ir::Ref {
        let word = body.place(&crate::ir::Place { root, proj: vec![] });
        body.emit(
            Tag::Read,
            word,
            crate::ir::ReadMode::Use as u32,
            Ty::VOID,
            NodeIdx::NONE,
        )
    }

    #[test]
    fn storage_roots_follow_nested_reads_but_stop_at_named_copies() {
        let mut body = storage_body(2);
        let first = storage_read(&mut body, PlaceRoot::Local(hd_base::LocalId::from_raw(0)));
        let nested = storage_read(&mut body, PlaceRoot::Value(first));
        let copied = storage_read(&mut body, PlaceRoot::Local(hd_base::LocalId::from_raw(1)));
        let copied_child = storage_read(&mut body, PlaceRoot::Value(copied));
        let global = storage_read(&mut body, PlaceRoot::Global(DefId::from_raw(0), Ty::VOID));
        let global_child = storage_read(&mut body, PlaceRoot::Value(global));
        let roots = body.body_mut().read_roots();
        let place = |value| crate::ir::Place {
            root: PlaceRoot::Value(value),
            proj: vec![],
        };
        assert_eq!(
            binding(&roots, &place(nested)),
            Some(PlaceRoot::Local(hd_base::LocalId::from_raw(0)))
        );
        assert_eq!(
            binding(&roots, &place(copied_child)),
            Some(PlaceRoot::Local(hd_base::LocalId::from_raw(1)))
        );
        assert_eq!(
            global_root(&roots, &place(global_child)),
            Some((DefId::from_raw(0), Ty::VOID))
        );
    }

    #[test]
    fn storage_roots_resolve_wide_and_deep_chains() {
        for (width, depth) in [(100, 20), (1000, 20), (20, 1000)] {
            let mut body = storage_body(1);
            let first = storage_read(&mut body, PlaceRoot::Local(hd_base::LocalId::from_raw(0)));
            let mut previous = vec![first; width];
            for _ in 0..depth {
                for value in &mut previous {
                    *value = storage_read(&mut body, PlaceRoot::Value(*value));
                }
            }
            let roots = body.body_mut().read_roots();
            for value in previous {
                let place = crate::ir::Place {
                    root: PlaceRoot::Value(value),
                    proj: vec![],
                };
                for _ in 0..10 {
                    assert_eq!(
                        binding(&roots, &place),
                        Some(PlaceRoot::Local(hd_base::LocalId::from_raw(0)))
                    );
                }
            }
        }
    }

    /// [`Rows`] gives each instruction's row the parts a table entry
    /// takes in walk order: its own, and lends to it from before it, from
    /// after it, and to positions the walk passes by.
    #[test]
    fn rows_take_their_parts_in_walk_order_as_a_table_does() {
        let mut seed = 0x9e37_79b9_u32;
        let mut next = |m: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % m
        };
        for _ in 0..500 {
            let walk: Vec<u32> = (0..40).filter(|_| next(3) != 0).collect();
            let mut rows = Rows::default();
            let mut table: HashMap<u32, Access> = HashMap::default();
            for &at in &walk {
                rows.reach(at);
                for _ in 0..next(4) {
                    let t = Ty(next(4));
                    if next(3) == 0 {
                        let row = rows.row(at);
                        row.r.push(t);
                        row.owned_r.push(at);
                        let entry = table.entry(at).or_default();
                        entry.r.push(t);
                        entry.owned_r.push(at);
                    } else {
                        let (v, mutable) = (next(40), next(2) == 0);
                        rows.lend(at, v, mutable, t);
                        lend_into(table.entry(v).or_default(), mutable, t);
                    }
                }
            }
            let mut expected: Vec<(u32, Access)> = table.into_iter().collect();
            expected.sort_stable_by_key(|&(i, _)| i);
            assert_eq!(rows.finish(), expected);
        }
    }

    #[test]
    fn effect_index_matches_a_scan_with_excluded_sources() {
        let repeated = InstId::from_raw(1);
        let rare = InstId::from_raw(2);
        let missing = InstId::from_raw(3);
        let first = Ty::I32;
        let second = Ty::BOOL;
        let summaries: HashMap<_, _> = [
            (
                repeated,
                Eff {
                    w: [first].into_iter().collect(),
                    ..Eff::default()
                },
            ),
            (
                rare,
                Eff {
                    r: [second].into_iter().collect(),
                    ..Eff::default()
                },
            ),
        ]
        .into_iter()
        .collect();
        let accesses: Vec<(u32, Access)> = vec![
            (
                0,
                Access {
                    callees: vec![repeated],
                    ..Access::default()
                },
            ),
            (
                1,
                Access {
                    r: vec![first],
                    ..Access::default()
                },
            ),
            (
                2,
                Access {
                    callees: vec![rare],
                    ..Access::default()
                },
            ),
            (
                3,
                Access {
                    callees: vec![repeated],
                    ..Access::default()
                },
            ),
            (
                4,
                Access {
                    callees: vec![missing],
                    ..Access::default()
                },
            ),
            (
                5,
                Access {
                    any: true,
                    ..Access::default()
                },
            ),
            (
                6,
                Access {
                    callees: vec![repeated],
                    w: vec![second],
                    ..Access::default()
                },
            ),
        ];
        let index = EffectIndex::new(&accesses, &summaries);
        for from in 0..=7 {
            for to in from..=7 {
                for excluded in [vec![], vec![0], vec![3, 6], vec![4, 5]] {
                    for ty in [first, second, Ty::STRING] {
                        for exclusive in [false, true] {
                            let expected = accesses.iter().any(|&(i, ref acc)| {
                                (from..to).contains(&i)
                                    && !excluded.contains(&i)
                                    && (acc.any
                                        || acc.w.contains(&ty)
                                        || exclusive && acc.r.contains(&ty)
                                        || acc.callees.iter().any(|callee| {
                                            summaries
                                                .get(callee)
                                                .is_none_or(|effect| effect.meets(ty, exclusive))
                                        }))
                            });
                            assert_eq!(
                                index.meets(from, to, &excluded, ty, exclusive, None),
                                expected
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wide_calls_share_one_deep_effect_summary() {
        let width = 1000u32;
        let callee = InstId::from_raw(1);
        let accesses: Vec<(u32, Access)> = (0..width)
            .map(|position| {
                (
                    position,
                    Access {
                        callees: vec![callee],
                        ..Access::default()
                    },
                )
            })
            .collect();
        for depth in [1, 20] {
            let types = (100..100 + depth).map(Ty);
            let mut summary = Eff::default();
            for ty in types.clone() {
                let mut combined = Eff {
                    w: [ty].into_iter().collect(),
                    ..Eff::default()
                };
                combined.add(&summary);
                summary = combined;
            }
            let summaries = [(callee, summary)].into_iter().collect();
            let (index, indexed) =
                crate::ir::flow::work::measure(|| EffectIndex::new(&accesses, &summaries));
            assert_eq!(index.frequent.len(), 1);
            assert!(index.writes.is_empty(), "do not expand a repeated summary");
            let ((), probes) = crate::ir::flow::work::measure(|| {
                for (i, ty) in (0..width).zip(types.cycle()) {
                    assert!(index.meets(i, i + 1, &[], ty, false, None));
                    assert!(!index.meets(i, i + 1, &[i], ty, true, None));
                }
            });
            assert_eq!(indexed, 2 * width as usize);
            let per_query = width.ilog2() as usize + 5;
            assert!(probes <= 2 * width as usize * per_query);
            eprintln!(
                "width {width}, effect depth {depth}: {indexed} indexing visits, {probes} probes"
            );
        }
    }
}
