//! Outlives constraints for places, stores, constructions, control flow,
//! calls and closures, and the checked edges into universal regions
//! (`crates/hd_check/DESIGN.md` §15): [`solve`] generates them for
//! one body, solves them and reads its diagnostics off the solution.

use hd_base::{HashMap, HashSet, NodeIdx, SliceSort as _};
use hd_resolve::ItemData;
use hd_tir::ir::{IntrinsicOp, NONE, PlaceRoot, Proj, Role, Tag, Word, slots};
use hd_types::AdtId;
use hd_types::{Ty, TyData};

use super::{
    ANON, ANY, BOX_MSG, CallSig, DepSig, ELEM_MSG, FIELD_MSG, FN_PARAM_MSG, HELD_MSG, Inputs,
    LITERAL, Layout, Layouts, NO_SOURCE, Origin, PATH, PROOF_MSG, PROVIDER_MSG, RunLoans,
    SCOPED_STATIC_MSG, STATIC, STATIC_MSG, STORE_FN_MSG, ScopedSlot, Set, Var, Verdicts,
    call_arg_ty, closure_allows, intrinsic_ops, local_ref, referent, returned, scoped_uses, site,
    source_arg, w,
};
use crate::local_refs::{capturing_field, holds_local_ref};
use crate::regions::{Category, Constraints, Edge, Loan, Region, RegionTable, Solution};

mod exclusive;
pub(super) use exclusive::{elem_receiver, elem_ref, writes_place};

#[cfg(feature = "testing")]
pub(super) fn testing_terminal_bases(b: &hd_tir::ir::Body) -> Vec<bool> {
    exclusive::terminal_bases(b)
}

#[cfg(feature = "testing")]
pub(super) fn testing_paths(b: &hd_tir::ir::Body, words: &[u32]) -> Vec<Option<hd_tir::ir::Place>> {
    exclusive::testing_paths(b, words)
}

/// A value's or a place's region variables, one per slot of its type.
type View = (Vec<Region>, Ty);

/// A view's top slots, and the slots behind them.
type Split = (Vec<Region>, Vec<Region>);

/// What a place lies in, and its slots ([`Gen::place`]).
type Lies = (Option<Result<Origin, u32>>, Option<View>);

struct Gen<'s, 'a> {
    s: &'s Inputs<'a>,
    t: RegionTable,
    c: Constraints,
    /// Each loan's origin: loan `l` is `loans[l]`, placeholders first.
    loans: Vec<Origin>,
    ids: HashMap<Origin, Loan>,
    /// The key of instruction `i` is `locals + i`.
    locals: u32,
    at: u32,
    /// `'static`, which a captured function value's destination needs.
    stat: Region,
    /// Each checked edge's diagnostic node, by its regions and instruction.
    sites: HashMap<(Region, Region, u32), NodeIdx>,
    /// The hidden local of each `&e` on a value, by its `Ref`.
    hidden: HashMap<u32, View>,
    /// The universal region of a returned slot's lifetimes, of the
    /// function's result (`None`) or of closure `sub`'s.
    universal: HashMap<(Option<usize>, Vec<u32>), Region>,
    /// The universal region of a scoped closure's returned slots that may
    /// also hold what it captured, apart from its other slots of the same
    /// lifetimes (`fn.closure.lifetime.return.scoped`).
    open: HashMap<(Option<usize>, Vec<u32>), Region>,
    /// The universal region of each of the body's own lifetimes a call
    /// meets through a bound ([`Var::Own`]): the origins of the parameter
    /// slots of that lifetime.
    owns: Vec<(u32, Region)>,
    /// By call instruction, the variables of its lifetimes that a later
    /// call of the function value it returned passes arguments at
    /// ([`Var::At`]), made before either call is visited.
    returned: HashMap<u32, Vec<(u32, Region)>>,
    /// The value each `:=` local that is no parameter is bound to, indexed
    /// once on first use ([`Gen::local_target`]).
    shorts: std::cell::OnceCell<HashMap<u32, u32>>,
    /// The values stored into each local that is no parameter, by
    /// [`Gen::binding_values`], indexed once on first use: `None` for a
    /// local a mutable `Ref` or a closure may also write.
    stored: std::cell::OnceCell<HashMap<u32, Option<Vec<u32>>>>,
    /// The region of what a counted reference read from each such
    /// binding is lent from, made once per binding ([`Gen::lend`]).
    lent: HashMap<u32, Region>,
    /// The binding of each region of [`Gen::lent`].
    lent_by: HashMap<Region, u32>,
    /// The bindings that may hold a value no place holds (a box, a call's
    /// result), stored into them or copied in from another binding: what
    /// a read of one is lent from includes that binding's own storage.
    fresh: HashSet<u32>,
    /// Per binding, the bindings a whole read of it is stored into, so a
    /// binding found [`Gen::fresh`] marks them in one pass.
    receivers: HashMap<u32, Vec<u32>>,
    /// Each closure parameter slot a call gives one of its lifetimes, and
    /// the closure literal's node range (`fn.closure.lifetime.call`).
    bound: Vec<(u32, usize, (u32, u32))>,
    /// By scoped closure literal, the region of what its captures hold,
    /// which its returned value may borrow
    /// (`fn.closure.lifetime.return.scoped`).
    captured: HashMap<u32, Region>,
    /// By closure sub-body, the region of what its reported captures hold
    /// (`ref.generic.outlives.argument`, `fn.capture.fn-static`): its
    /// returned value is not reported again for them.
    unkept: HashMap<usize, Region>,
}

/// What the result checks need: the function's map with what each
/// returned top slot may depend on ([`super::result_slots`]), the body's
/// root, each closure's map, and the values the scope check skips.
pub(super) struct Returns<'x> {
    pub(super) own: Option<(&'x DepSig, &'x [Option<Vec<u32>>])>,
    pub(super) root: u32,
    pub(super) closures: &'x [(usize, DepSig)],
    /// Each scoped closure's sub-body and its literal
    /// (`fn.closure.lifetime.return.scoped`).
    pub(super) scoped: &'x HashMap<usize, (u32, &'x [ScopedSlot])>,
    pub(super) skip: &'x HashSet<u32>,
}

/// Whether `t` is a reference type.
pub(super) fn is_ref(pool: hd_types::Types<'_>, t: Ty) -> bool {
    matches!(pool.get(t), TyData::Ref { .. })
}

/// Whether reference type `t`, under any `mut`, is `&mut`.
pub(super) fn is_mut(pool: hd_types::Types<'_>, t: Ty) -> bool {
    match pool.get(t) {
        TyData::Ref { mutable, .. } => mutable,
        _ => false,
    }
}

/// Whether slot `k` of `l` lies behind a `&mut`, and so is invariant.
pub(super) fn under_mut(pool: hd_types::Types<'_>, l: &Layout, k: usize) -> bool {
    l.slots.get(k).is_some_and(|s| s.shared_mut)
        || (0..k.min(l.slots.len())).any(|j| l.slots[j].end > k && is_mut(pool, l.slots[j].ty))
}

impl Gen<'_, '_> {
    fn loan(&mut self, o: Origin) -> Loan {
        *self.ids.entry(o).or_insert_with(|| {
            self.loans.push(o);
            w(self.loans.len() - 1)
        })
    }

    fn seed(&mut self, r: Region, o: Origin) {
        let l = self.loan(o);
        self.c.seed(r, l);
    }

    fn flow(&mut self, a: Region, b: Region) {
        self.c.outlives(a, b, self.at, Category::Flow);
    }

    fn val(&self, v: u32) -> Option<View> {
        let t = self.s.ty(v)?;
        Some((self.t.slots(self.locals + v).collect(), t))
    }

    fn local(&self, l: u32) -> View {
        (self.t.slots(l).collect(), self.s.b.local_ty[l as usize])
    }

    /// How many regions a value of type `t` has: one per slot, or one for
    /// a trait value with none.
    fn width(&self, t: Ty) -> u32 {
        let l = self.s.ls.of(t);
        w(l.slots.len().max(usize::from(l.width > 0)))
    }

    /// A view's top slots and the slots behind them.
    fn split(&self, v: &View) -> Split {
        let l = self.s.ls.of(v.1);
        let (t, i): (Vec<usize>, _) =
            (0..v.0.len()).partition(|&k| l.slots.get(k).map_or(k == 0, |s| s.top));
        let at = |ks: Vec<usize>| ks.into_iter().map(|k| v.0[k]).collect();
        (at(t), at(i))
    }

    /// Every top slot of `a` ⊑ every top slot of `b` through one hub, and
    /// every slot behind them through another.
    fn hubs(&mut self, a: &Split, b: &Split) {
        for (from, to) in [(&a.0, &b.0), (&a.1, &b.1)] {
            if from.is_empty() || to.is_empty() {
                continue;
            }
            let h = self.t.fresh(1).start;
            let edges = from
                .iter()
                .map(|&f| (f, h))
                .chain(to.iter().map(|&t| (h, t)));
            edges.for_each(|(x, y)| self.c.outlives(x, y, self.at, Category::Flow));
        }
    }

    /// `a`'s slots ⊑ `b`'s, and back in each slot under a `&mut` of `b`,
    /// or in all of them with `inv`. Where the two do not line up, or with
    /// `merge`, every top slot flows through one hub and every slot behind
    /// them through another (`ref.dep.origin.position.union`).
    fn relate(&mut self, a: &View, b: &View, inv: bool, merge: bool) {
        let (pool, la, lb) = (self.s.pool, self.s.ls.of(a.1), self.s.ls.of(b.1));
        if !merge && a.0.len() == b.0.len() && la.tops == lb.tops {
            for (k, (&x, &y)) in a.0.iter().zip(&b.0).enumerate() {
                if inv || under_mut(pool, &lb, k) {
                    self.c.equal(x, y, self.at);
                } else {
                    self.flow(x, y);
                }
            }
            return;
        }
        let (sa, sb) = (self.split(a), self.split(b));
        self.hubs(&sa, &sb);
        if inv {
            self.hubs(&sb, &sa);
        }
    }

    /// Field `ty` of `v` by its field slot map `at`: the instance's slots,
    /// and a fresh one where the map names none, which a hub reads from
    /// the instance (`dir.0`) or stores into it (`dir.1`). A capture slot
    /// of a function type the field's declaration writes (`written`) is
    /// fresh and holds nothing a read takes (`ref.generic.outlives.written`);
    /// a store puts its value's captures into the instance's slots.
    fn field(
        &mut self,
        v: &View,
        ty: Ty,
        at: Option<Vec<usize>>,
        written: &[usize],
        dir: (bool, bool),
    ) -> View {
        let (lc, n) = (self.s.ls.of(ty), self.width(ty) as usize);
        // A field of a value held whole, with no slot of its own, is part
        // of that whole ([`super::Slot::whole`]).
        if let [whole] = v.0[..]
            && self.s.ls.of(v.1).slots.is_empty()
        {
            return (vec![whole; n], ty);
        }
        // A top slot that is no one slot of the instance takes all of them.
        let at = at.filter(|at| at.len() == n && lc.tops.iter().all(|&k| at[k] < v.0.len()));
        let (mut fresh, mut stored): (Split, Split) = Default::default();
        let mut out = Vec::with_capacity(n);
        for k in 0..n {
            let mapped = at.as_ref().and_then(|at| v.0.get(at[k])).copied();
            let capture = written.contains(&k);
            if let (Some(r), false) = (mapped, capture) {
                out.push(r);
                continue;
            }
            // A written capture slot is never mapped: a field's declared
            // lifetimes name no capture slot, so `field_map` lines up none
            // of its slots.
            let r = self.t.fresh(1).start;
            out.push(r);
            let top = lc.slots.get(k).is_none_or(|s| s.top);
            for s in [Some(&mut stored), (!capture).then_some(&mut fresh)]
                .into_iter()
                .flatten()
            {
                (if top { &mut s.0 } else { &mut s.1 }).push(r);
            }
        }
        let parent = self.split(v);
        if dir.0 {
            self.hubs(&parent, &fresh);
        }
        if dir.1 {
            self.hubs(&stored, &parent);
        }
        (out, ty)
    }

    /// The place `proj` reaches from `v`: a field by its field slot map, a
    /// dereference the reference's slots after its first, or a counted
    /// reference's own when it holds a local reference
    /// (`ref.local.holding.counted`). An element, a trait value with no
    /// slots or another counted reference stops at what it is reached
    /// from.
    fn project(&mut self, mut v: View, proj: &[Proj], dir: (bool, bool)) -> View {
        let (pool, mut variant) = (self.s.pool, None);
        for p in proj {
            match *p {
                Proj::Variant(k) => variant = Some(k),
                Proj::Field(j) => {
                    let (cx, ls) = (self.s.cx, self.s.ls);
                    let written = ls.field_written(cx, v.1, variant, j);
                    match ls.field_slots(cx, v.1, variant.take(), j) {
                        Some((child, at)) => v = self.field(&v, child, at, &written, dir),
                        None => break,
                    }
                }
                // A trait value's slots are its lifetime arguments; one with
                // none has one set, for what it refers to (`ref.dep.trait`).
                Proj::Deref
                    if matches!(local_ref(pool, v.1), Some((false, d))
                        if !d || !self.s.ls.of(referent(pool, v.1)).slots.is_empty()) =>
                {
                    v = (v.0[1.min(v.0.len())..].to_vec(), referent(pool, v.1));
                }
                Proj::Deref if self.counted_holding(v.1) => v.1 = referent(pool, v.1),
                _ => break,
            }
        }
        v
    }

    /// Whether `t` is a counted reference, to no trait value, that holds a
    /// local reference (`ref.local.holding.counted`): its slots are its
    /// referent's.
    fn counted_holding(&self, t: Ty) -> bool {
        matches!(local_ref(self.s.pool, t), Some((true, false)))
            && !self.s.ls.of(t).slots.is_empty()
    }

    /// The value an element place's collection was read from, through
    /// coercions: that place (`ref.dep.origin.element`).
    fn read_of(&self, mut v: u32) -> Option<u32> {
        let b = self.s.b;
        while self.s.ty(v).is_some()
            && b.tags[v as usize] == Tag::Coerce
            && b.row_adaptation(v as usize).is_none()
        {
            v = b.data[v as usize][0];
        }
        (self.s.ty(v).is_some() && b.tags[v as usize] == Tag::Read).then_some(v)
    }

    /// The counted reference the place `word` dereferences first, by the
    /// instruction that reads it, or the local that holds it: a reference
    /// made there is local to the function (`ref.local.pointer`).
    fn through_pointer(&self, word: u32) -> Option<u32> {
        let b = self.s.b;
        let p = b.decode_place(word)?;
        let counted = |t: Ty| matches!(local_ref(self.s.pool, t), Some((true, _)));
        match p.root {
            PlaceRoot::Value(v) if p.proj.first() == Some(&Proj::Deref) => {
                self.s.ty(v.0).filter(|&t| counted(t)).map(|_| v.0)
            }
            _ => None,
        }
    }

    /// Whether value `v` is a read of a whole local, with no projection.
    fn whole_binding_read(&self, v: u32) -> bool {
        let b = self.s.b;
        self.read_of(v)
            .and_then(|r| b.decode_place(b.data[r as usize][0]))
            .is_some_and(|p| matches!(p.root, PlaceRoot::Local(_)) && p.proj.is_empty())
    }

    /// What the place `word` of instruction `i` lies in: a loan, or a
    /// reference value it reborrows from (`ref.dep.origin.place`).
    fn lies(&self, i: u32, word: u32) -> Option<Result<Origin, u32>> {
        let b = self.s.b;
        let p = b.decode_place(word)?;
        let (first, read) = (p.proj.first().copied(), |v: u32| b.data[v as usize][0]);
        match p.root {
            PlaceRoot::Local(l) => Some(Ok(Origin::Local(l.raw()))),
            PlaceRoot::Value(v) if matches!(first, Some(Proj::Elem(_))) => {
                match self.read_of(v.0) {
                    Some(r) => self.lies(r, read(r)),
                    None => Some(Ok(Origin::Hidden(i))),
                }
            }
            PlaceRoot::Value(v) if first == Some(Proj::Deref) => {
                match self.s.ty(v.0).and_then(|t| local_ref(self.s.pool, t)) {
                    Some((false, _)) => Some(Err(v.0)),
                    // Reached through the counted reference read there: no
                    // static source (`ref.static.place`).
                    _ if b.tags.get(v.0 as usize) == Some(&Tag::Read) => {
                        match self.lies(v.0, read(v.0)) {
                            Some(Ok(Origin::Static(d))) => Some(Ok(Origin::Global(d))),
                            at => at,
                        }
                    }
                    _ => Some(Ok(Origin::Hidden(v.0))),
                }
            }
            // A constant literal's own place (`ref.static.literal`).
            PlaceRoot::Value(v) if v.as_inst().is_none() && p.proj.is_empty() => {
                Some(Ok(Origin::Static(LITERAL)))
            }
            PlaceRoot::Value(_) => Some(Ok(Origin::Hidden(i))),
            PlaceRoot::Global(d, _) if self.static_place(d, &p.proj) => {
                Some(Ok(Origin::Static(d.raw())))
            }
            PlaceRoot::Global(d, _) => Some(Ok(Origin::Global(d.raw()))),
            PlaceRoot::Ptr(_) => None,
        }
    }

    /// `ref.static.place`: a place in top-level binding `d` is a static
    /// source when `d` is bound without `mut` and the place is reached
    /// through no reference. One lookup by the binding's name.
    fn static_place(&self, d: hd_base::DefId, proj: &[Proj]) -> bool {
        !proj.contains(&Proj::Deref)
            && !(self.s.cx.init.borrow()).global_mutable(&self.s.cx.names, d)
    }

    /// The place `word`: what it lies in ([`Gen::lies`]), and its slots
    /// past its first `limit` projections none (`ref.dep.origin.place`),
    /// none for a top-level binding's and through a counted reference.
    fn place(&mut self, i: u32, word: u32, limit: usize, dir: (bool, bool)) -> Lies {
        let b = self.s.b;
        let Some(p) = b.decode_place(word) else {
            return (None, None);
        };
        let first = p.proj.first().copied();
        let root = match p.root {
            PlaceRoot::Local(l) => Some(self.local(l.raw())),
            PlaceRoot::Value(v) if matches!(first, Some(Proj::Elem(_))) => {
                match self.read_of(v.0) {
                    Some(r) => self.place(r, b.data[r as usize][0], usize::MAX, dir).1,
                    None => self.val(v.0),
                }
            }
            PlaceRoot::Value(v) if first == Some(Proj::Deref) => {
                let kind = self.s.ty(v.0).and_then(|t| local_ref(self.s.pool, t));
                if matches!(kind, Some((false, _)))
                    || self.s.ty(v.0).is_some_and(|t| self.counted_holding(t))
                {
                    self.val(v.0)
                } else {
                    None
                }
            }
            PlaceRoot::Value(v) => self.val(v.0),
            _ => None,
        };
        let proj = &p.proj[..limit.min(p.proj.len())];
        (self.lies(i, word), root.map(|r| self.project(r, proj, dir)))
    }

    /// Puts what a place lies in into region `r`.
    fn lies_in(&mut self, at: Option<Result<Origin, u32>>, r: Region) {
        match at {
            Some(Ok(o)) => self.seed(r, o),
            Some(Err(v)) => {
                let from = self.val(v).expect("a reference").0[0];
                self.flow(from, r);
            }
            None => {}
        }
    }

    /// `ref.result.path.callee`: a `Ref` `i` reborrowed from a read `at` of
    /// a result path's parameter, never assigned, holds that parameter's
    /// origin and the outside mark of each of its paths the place does not
    /// lie in, in place of what the parameter holds.
    fn path_ref(&mut self, i: u32, at: Option<Result<Origin, u32>>, r: Region) -> bool {
        let (b, paths) = (self.s.b, self.s.paths);
        let Some(Err(v)) = at else { return false };
        let read = (b.tags[v as usize] == Tag::Read)
            .then(|| b.decode_place(b.data[v as usize][0]))
            .flatten();
        let Some(PlaceRoot::Local(l)) = read.filter(|p| p.proj.is_empty()).map(|p| p.root) else {
            return false;
        };
        let l = l.raw();
        let flags = hd_tir::ir::local_flags::ASSIGNED | hd_tir::ir::local_flags::CAPTURED_ASSIGNED;
        let Some((_, proj)) = exclusive::path_of(self.s, b.data[i as usize][0]) else {
            return false;
        };
        if paths.iter().all(|p| p.param != l) || b.local_flags[l as usize] & flags != 0 {
            return false;
        }
        self.seed(r, Origin::Param(l, 0));
        for (k, p) in paths.iter().enumerate().filter(|x| x.1.param == l) {
            let inside = proj.first() == Some(&Proj::Deref)
                && proj.len() > p.steps.len()
                && proj[1..].iter().zip(&p.steps).all(|(x, y)| x == y);
            if !inside {
                self.seed(r, Origin::Outside(w(k)));
            }
        }
        true
    }

    /// Stores `value` into the place `word`, each slot into its own
    /// position by the field slot maps, through a reference too
    /// (`ref.lifetime.store`).
    fn store(&mut self, word: u32, value: &View, merge: bool) {
        if let (_, Some(p)) = self.place(self.at, word, usize::MAX, (false, true)) {
            self.relate(value, &p, false, merge);
        }
    }

    /// Seeds parameter `l`'s slots with its placeholders, but for a
    /// function type written inside another type (`ref.generic.outlives.written`).
    fn param(&mut self, l: u32) {
        let ls = self.s.ls;
        let (regions, pt) = (self.local(l).0, ls.of(self.s.params[l as usize]));
        if pt.slots.len() != regions.len() {
            // Each slot takes all of them, as `fit` does.
            for (&r, k) in regions
                .iter()
                .flat_map(|r| (0..pt.slots.len().max(1)).map(move |k| (r, k)))
            {
                self.seed(r, Origin::Param(l, w(k)));
            }
            return;
        }
        // A `fn(..)` parameter holds no local reference (`ref.local.fn-static`),
        // but for a crossing parameter's, which lends for its written
        // lifetime ([`DepSig::with_crossing`]).
        let ids = (self.s.own)
            .and_then(|own| own.params.get(l as usize))
            .map(|p| &p.1);
        for (k, &r) in regions.iter().enumerate() {
            let s = pt.slots[k];
            let hidden =
                s.fun && !s.hold && ids.is_none_or(|ids| ids.get(k).is_none_or(|&id| id >= ANON));
            if !hidden {
                self.seed(r, Origin::Param(l, w(k)));
            }
        }
    }

    /// Every region of `from` ⊑ every region of `to`, through one hub.
    fn each_into(&mut self, from: &[Region], to: &[Region]) {
        self.hubs(&(from.to_vec(), vec![]), &(to.to_vec(), vec![]));
    }

    /// Call argument `a` as a value of its source type `at`: an address
    /// the call takes for a receiver, with its place's slots behind it
    /// (`fn.method.auto-address`), or a trait value as a reference to it.
    /// Also whether it is a trait value lent through a counted reference.
    fn arg(&mut self, a: u32, at: Ty) -> (View, bool) {
        let v = self.val(a).expect("an argument");
        if at == v.1 {
            return (v, false);
        }
        if super::is_dyn(self.s.pool, v.1) && referent(self.s.pool, at) == v.1 {
            return self.dyn_arg(a, &v.0, at);
        }
        let (_, p) = self.place(a, self.s.b.data[a as usize][0], usize::MAX, (true, false));
        let behind = p.map_or_default(|p| p.0);
        (([&v.0[..1], &behind].concat(), at), false)
    }

    /// Trait value argument `a`, whose regions are `held`, lent as the
    /// reference `at` to it (`ref.dep.trait`): the slots of the local
    /// reference it was read through, so a call through `&'p dyn Tr['s]`
    /// keeps what `'p` and `'s` hold apart. Otherwise the reference's own
    /// slot holds what `held` holds, and its lifetime arguments nothing.
    /// Also whether that reference is a counted one.
    fn dyn_arg(&mut self, a: u32, held: &[Region], at: Ty) -> (View, bool) {
        let (b, pool, n) = (self.s.b, self.s.pool, self.width(at) as usize);
        let word = b.data[a as usize][0];
        let through = (b.tags[a as usize] == Tag::Read)
            .then(|| b.decode_place(word))
            .flatten()
            .filter(|p| p.proj.last() == Some(&Proj::Deref))
            .map(|p| p.proj.len() - 1);
        let counted = |t: Option<Ty>| t.and_then(|t| local_ref(pool, t)).is_some_and(|x| x.0);
        let mut lent = false;
        if let Some(limit) = through {
            match self.place(a, word, limit, (true, false)) {
                (_, Some(r)) if local_ref(pool, r.1) == Some((false, true)) && r.0.len() == n => {
                    return ((r.0, at), false);
                }
                (_, Some(r)) => lent = counted(Some(r.1)),
                (_, None) => {
                    lent = matches!(b.decode_place(word).map(|p| p.root),
                        Some(PlaceRoot::Value(v)) if counted(self.s.ty(v.0)));
                }
            }
        }
        let own = self.t.fresh(1).start;
        for &r in held {
            self.flow(r, own);
        }
        let rest = self.t.fresh(w(n.saturating_sub(1)));
        ((std::iter::once(own).chain(rest).collect(), at), lent)
    }

    /// Puts what a counted reference argument `a` is lent from into `r`
    /// (`ref.dep.origin.lend`): the place it was read from. A read of a
    /// binding is lent from what each value stored into the binding is
    /// lent from (`ref.dep.origin.binding`), and a part of a value read
    /// from a place, as a pattern binds it, from that place
    /// (`ref.dep.origin.projection`): `m` of `match n.next: .Some(m)` is
    /// lent from `n`. A work list, not recursion: a chain of bindings is
    /// as long as the program. Each binding's stores are traced once, into
    /// its own region ([`Gen::lent`]), which every later lend reuses.
    fn lend(&mut self, a: u32, r: Region) {
        self.lend_all(vec![(a, r)]);
    }

    /// [`Gen::lend`] of each value of `todo` into its region.
    ///
    /// A counted reference copied from one binding into another carries
    /// its own count, so a fresh value is lent from the binding the lend
    /// reads, never from the binding it was first stored into: a box made
    /// in a loop and copied into an outer binding outlives the loop's
    /// block. Bindings are marked [`Gen::fresh`] while their stores are
    /// traced, and each lend of a binding is seeded with that binding's
    /// storage once its whole chain is traced, at the end.
    fn lend_all(&mut self, mut todo: Vec<(u32, Region)>) {
        let b = self.s.b;
        let mut lent_bindings: Vec<(Region, u32)> = Vec::new();
        while let Some((a, r)) = todo.pop() {
            // A constant holds no counted reference.
            if self.s.ty(a).is_none() {
                continue;
            }
            let mut v = a as usize;
            while b.tags[v] == Tag::Coerce
                && b.row_adaptation(v).is_none()
                && self.s.ty(b.data[v][0]).is_some()
            {
                v = b.data[v][0] as usize;
            }
            // A construction is lent from its parts (`ref.dep.origin.parts`).
            if matches!(b.tags[v], Tag::NewVariant | Tag::NewStruct | Tag::NewTuple) {
                slots(b, v, |_, x, word| {
                    if word == Word::Value(Role::Consume) {
                        todo.push((x, r));
                    }
                });
                continue;
            }
            // A value no place holds, a box or a call's result, lies in
            // the binding it was stored into, which keeps it, or in the
            // hidden local of the argument (`ref.dep.origin.temporary`).
            if b.tags[v] != Tag::Read {
                match self.lent_by.get(&r) {
                    Some(&l) => self.mark_fresh(l),
                    None => self.seed(r, Origin::Hidden(w(v))),
                }
                continue;
            }
            let word = b.data[v][0];
            let place = b.decode_place(word);
            let through = |p: &hd_tir::ir::Place| p.proj.contains(&Proj::Deref);
            match place.as_ref().map(|p| (p.root, p.proj.first().copied())) {
                Some((PlaceRoot::Local(l), _))
                    if !place.as_ref().is_some_and(through)
                        && let Some(lr) = self.binding_region(l.raw(), &mut todo) =>
                {
                    self.flow(lr, r);
                    match self.lent_by.get(&r) {
                        Some(&into) => self.receive(l.raw(), into),
                        None => lent_bindings.push((r, l.raw())),
                    }
                }
                Some((PlaceRoot::Value(x), first))
                    if !matches!(first, Some(Proj::Deref | Proj::Elem(_)))
                        && self.read_of(x.0).is_some() =>
                {
                    todo.push((x.0, r));
                }
                // An element of a list read whole from a binding, as a
                // `for` loop reads its hidden collection local, is lent
                // from what the binding is lent from
                // (`ref.dep.origin.element`).
                Some((PlaceRoot::Value(x), Some(Proj::Elem(_))))
                    if self.whole_binding_read(x.0) =>
                {
                    todo.push((x.0, r));
                }
                _ => {
                    // A counted reference lent from a top-level binding is
                    // no static source, wherever it is read from
                    // (`ref.static.source.error`).
                    let at = match self.place(w(v), word, 0, (false, false)).0 {
                        Some(Ok(Origin::Static(d))) => Some(Ok(Origin::Global(d))),
                        at => at,
                    };
                    self.lies_in(at, r);
                }
            }
        }
        for (r, l) in lent_bindings {
            if self.fresh.contains(&l) {
                self.seed(r, Origin::Local(l));
            }
        }
    }

    /// Records that a whole read of binding `from` is stored into binding
    /// `into`: a fresh value of `from` is one of `into` too.
    fn receive(&mut self, from: u32, into: u32) {
        self.receivers.entry(from).or_default().push(into);
        if self.fresh.contains(&from) {
            self.mark_fresh(into);
        }
    }

    /// Marks binding `l` and every binding its reads are stored into,
    /// transitively, as [`Gen::fresh`]: each binding is marked once.
    fn mark_fresh(&mut self, l: u32) {
        let mut todo = vec![l];
        while let Some(l) = todo.pop() {
            if self.fresh.insert(l)
                && let Some(into) = self.receivers.get(&l)
            {
                todo.extend(into.iter().copied());
            }
        }
    }

    /// The region of what binding `l` is lent from, made on first use,
    /// which queues each value stored into it on `todo`. `None` for a
    /// local [`Gen::binding_values`] does not know every value of.
    fn binding_region(&mut self, l: u32, todo: &mut Vec<(u32, Region)>) -> Option<Region> {
        if let Some(&lr) = self.lent.get(&l) {
            return Some(lr);
        }
        let at = todo.len();
        todo.extend(self.binding_values(l)?.iter().map(|&s| (s, 0)));
        let lr = self.t.fresh(1).start;
        self.lent.insert(l, lr);
        self.lent_by.insert(lr, l);
        todo[at..].iter_mut().for_each(|x| x.1 = lr);
        Some(lr)
    }

    /// The region of what the counted reference binding behind place
    /// `word` is lent from, for a place through a read of it (`*m`,
    /// `m.x`), as [`Gen::lend`] lends the read (`ref.dep.origin.counted`),
    /// with the binding. `None` for another place.
    fn counted_binding(&mut self, word: u32) -> Option<(Region, u32)> {
        let b = self.s.b;
        let p = b.decode_place(word)?;
        let (PlaceRoot::Value(v), Some(Proj::Deref)) = (p.root, p.proj.first()) else {
            return None;
        };
        let read = self.read_of(v.0)?;
        let q = b.decode_place(b.data[read as usize][0])?;
        let (PlaceRoot::Local(l), true) = (q.root, q.proj.is_empty()) else {
            return None;
        };
        if !(self.s.ty(read))
            .and_then(|t| local_ref(self.s.pool, t))
            .is_some_and(|x| x.0)
        {
            return None;
        }
        let mut todo = Vec::new();
        let lr = self.binding_region(l.raw(), &mut todo)?;
        self.lend_all(todo);
        Some((lr, l.raw()))
    }

    /// The values stored into local `l`, whole or in part: all that it
    /// holds when no mutable `Ref` of it writes it, and it is no parameter,
    /// whose first value the caller passed. A closure's store into a
    /// captured local is a store of the same body. One pass over the body
    /// on first use indexes every local.
    fn binding_values(&self, l: u32) -> Option<&[u32]> {
        use hd_tir::ir::local_flags::PARAM;
        let b = self.s.b;
        let index = self.stored.get_or_init(|| {
            let mut index: HashMap<u32, Option<Vec<u32>>> = HashMap::default();
            for i in 0..b.tags.len() {
                let (tag, [word, value]) = (b.tags[i], b.data[i]);
                let written = match tag {
                    Tag::Store => Some(value),
                    Tag::Ref if value & hd_tir::ir::ref_word::MUT != 0 => None,
                    _ => continue,
                };
                let Some(p) = b.decode_place(word) else {
                    continue;
                };
                let PlaceRoot::Local(l) = p.root else {
                    continue;
                };
                if p.proj.contains(&Proj::Deref) {
                    continue;
                }
                let entry = index.entry(l.raw()).or_insert_with(|| Some(Vec::new()));
                match (entry, written) {
                    (Some(vs), Some(v)) => vs.push(v),
                    (entry, _) => *entry = None,
                }
            }
            index
        });
        let flags = *b.local_flags.get(l as usize)?;
        if flags & PARAM != 0 {
            return None;
        }
        index.get(&l)?.as_deref()
    }

    /// A call by its map `sig` (`ref.dep.call`): one fresh variable per
    /// callee lifetime and type-parameter slot, each argument slot ⊑ its
    /// variable, equal under a `&mut` (`ref.generic.store`), and the slots
    /// behind a slot ⊑ its variable too, since the callee may return them.
    /// Each result slot takes its variable. At a call that may store
    /// through a `&mut` argument, what flows into a variable is checked as
    /// a store into the caller's place (`ref.lifetime.store.call`). A
    /// capture slot the callee may keep is checked by where it keeps it: a
    /// type parameter bounded by `'static`, one that only forwards
    /// parameters' captures, or a function type written inside another type.
    /// What flows into a variable a bound makes one with the body's own
    /// lifetime is checked against that lifetime at the call, whatever the
    /// call returns (`ref.lifetime.trait.bound-argument`).
    fn call(&mut self, sig: &CallSig, me: &View) {
        let (b, pool, ls, iu) = (self.s.b, self.s.pool, self.s.ls, self.at as usize);
        let flows = sig.result || sig.store;
        let cat = if sig.store {
            Category::CallerPlace
        } else {
            Category::Flow
        };
        let mut vars: HashMap<Var, Region> = HashMap::default();
        let owns = (sig.params.iter().flat_map(|p| p.1.iter().map(|x| x.0)))
            .chain(sig.outs.iter().flatten().copied())
            .chain(sig.links.iter().flat_map(|&(x, y)| [x, y]));
        // The variables at one of the body's own lifetimes: those and the
        // ones the links make one with them. A call has a few links.
        let mut fixed: Vec<Var> = Vec::new();
        // The variables a function type's written `'static` gives
        // (`ref.static.source.error`), and the ones the links make one with
        // them: each argument there is checked into `'static`, as at a
        // static parameter of a named function.
        let mut statics: Vec<Var> = vec![Var::Life(STATIC)];
        for v in owns {
            let r = match v {
                Var::Own(STATIC) | Var::At(_, STATIC) => {
                    statics.push(v);
                    continue;
                }
                Var::Own(l) => self.own_lifetime(l),
                // The variable of an earlier call's lifetime that the
                // function value it returned writes (`fn.type.lifetime.call.written`).
                Var::At(c, l) => self.call_lifetime(c, l),
                _ => continue,
            };
            vars.insert(v, r);
            fixed.push(v);
        }
        // This call's lifetimes that a function value it returns writes,
        // which a later call of that value passes its arguments at.
        for &(l, r) in self.returned.get(&self.at).into_iter().flatten() {
            vars.entry(Var::Life(l)).or_insert(r);
        }
        for set in [&mut fixed, &mut statics] {
            let mut grew = !set.is_empty();
            while grew {
                grew = false;
                for &(x, y) in &sig.links {
                    for (a, b) in [(x, y), (y, x)] {
                        if set.contains(&a) && !set.contains(&b) {
                            set.push(b);
                            grew = true;
                        }
                    }
                }
            }
        }
        // The argument edges into such a variable are checked at the call.
        // A parameter slot written `&'static T` is checked at its argument
        // into `'static` (`ref.static.source.error`), and its variable
        // takes the argument as any other.
        let pinned = |v: &Var| fixed.contains(v) || statics.contains(v);
        let into = |v: Var| match cat {
            _ if statics.contains(&v) => Category::Static,
            Category::Flow if fixed.contains(&v) => Category::Bound,
            _ => cat,
        };
        let mut var = |t: &mut RegionTable, v| *vars.entry(v).or_insert_with(|| t.fresh(1).start);
        for &(x, y) in &sig.links {
            let (x, y) = (var(&mut self.t, x), var(&mut self.t, y));
            self.c.equal(x, y, self.at);
        }
        for &(x, y) in &sig.flows {
            let (x, y) = (var(&mut self.t, x), var(&mut self.t, y));
            self.c.outlives(x, y, self.at, Category::Flow);
        }
        // A closure literal's parameter slot that the callee's function
        // type gives one of its lifetimes is at the call's lifetime: what
        // the closure stores there flows into it (`fn.closure.lifetime.call`).
        for (c, lts) in &sig.closures {
            let node = self.s.cx.src.parse.tree.node(b.syn[*c as usize]);
            let mut lts = lts.iter();
            for &p in b.sub_param_locals(b.data[*c as usize][0] as usize) {
                let rs = self.local(p).0;
                for (j, x) in ls.of(b.local_ty[p as usize]).slots.iter().enumerate() {
                    let l = if x.fun || x.whole || x.hold {
                        0
                    } else {
                        *lts.next().unwrap_or(&0)
                    };
                    if let (true, Some(&r)) = (l != 0, rs.get(j)) {
                        let v = var(&mut self.t, Var::Life(u32::from(l)));
                        self.flow(r, v);
                        self.bound.push((p, j, super::range(node)));
                    }
                }
            }
        }
        let has = |v: Var| sig.result && sig.outs.iter().any(|o| o.contains(&v));
        let (any, held) = (has(Var::Life(ANY)), has(Var::Held));
        for (p, (pt, slots)) in sig.params.iter().enumerate() {
            let arg = |a| Some((a, call_arg_ty(pool, b, a, *pt)?));
            let Some((a, at)) = source_arg(b, iu, p).and_then(arg) else {
                continue;
            };
            let mut vs: Vec<Var> = slots.iter().map(|x| x.0).collect();
            let keeps = ls.holds(at) && slots.iter().any(|x| x.1.is_some());
            let checks = vs.iter().any(pinned);
            if b.tags[a as usize] != Tag::Ref && !ls.holds(at) && (flows || checks) {
                vs.extend(any.then_some(Var::Life(ANY)));
                vs.retain(|v| flows || pinned(v));
                vs.dedup();
                let h = self.t.fresh(1).start;
                self.lend(a, h);
                // The result holds the call's loan on its argument too
                // (`ref.dep.call`, `ref.excl.call`).
                if exclusive::call_site(self.s, a) {
                    self.seed(h, Origin::Site(a));
                } else if matches!(local_ref(pool, *pt), Some((false, _)))
                    && exclusive::runtime_site(self.s, a)
                {
                    // A `*T` passed where a local reference is expected
                    // is lent for the call (`ref.excl.alias.loan`).
                    self.seed(h, Origin::Lent(a));
                }
                let node = self.node(a);
                for v in vs {
                    let r = var(&mut self.t, v);
                    match into(v) {
                        Category::Bound => self.checked(h, r, Category::Bound, node),
                        cat => self.flow_vars(&[h], &[r], cat),
                    }
                }
                continue;
            } else if !flows && !keeps && !checks {
                continue;
            }
            let (v, lent) = self.arg(a, at);
            if keeps {
                let node = self.node(a);
                let hub = (v.0.len() != ls.of(*pt).slots.len()).then(|| {
                    let h = self.t.fresh(1).start;
                    v.0.iter().for_each(|&r| self.flow(r, h));
                    h
                });
                for (k, cat) in slots
                    .iter()
                    .enumerate()
                    .filter_map(|(k, x)| Some((k, x.1?)))
                {
                    self.checked(hub.unwrap_or(v.0[k]), self.stat, cat, node);
                }
            }
            if !flows && !checks {
                continue;
            }
            let lay = ls.of(at);
            if any {
                let r = var(&mut self.t, Var::Life(ANY));
                self.each_into(&v.0, &[r]);
            }
            // A suspension retains a counted reference the call lends
            // (`ref.dep.suspension.counted`).
            if held && !lent {
                let r = var(&mut self.t, Var::Held);
                self.each_into(&v.0, &[r]);
            }
            for (k, &id) in vs.iter().enumerate().take(v.0.len()) {
                if !flows && !pinned(&id) {
                    continue;
                }
                let (r, cat) = (var(&mut self.t, id), into(id));
                // An argument with no slot of its own has one origin set.
                let behind = k + 1..lay.slots.get(k).map_or(k + 1, |s| s.end);
                let to = if cat == Category::Static {
                    self.stat
                } else {
                    r
                };
                if cat == Category::Static {
                    self.flow(v.0[k], r);
                }
                let at_arg = matches!(cat, Category::Bound | Category::Static);
                if under_mut(pool, &lay, k) {
                    self.c.equal(v.0[k], r, self.at);
                } else if !at_arg {
                    self.flow_vars(&[v.0[k]], &[r], cat);
                }
                if at_arg {
                    // Checked at the argument, as the call passes it.
                    let node = self.node(a);
                    if cat == Category::Static {
                        // The reference itself; its referent is the source's.
                        self.checked(v.0[k], to, cat, node);
                        continue;
                    }
                    for j in std::iter::once(k).chain(behind) {
                        self.checked(v.0[j], r, cat, node);
                    }
                    continue;
                }
                for j in behind {
                    self.flow_vars(&[v.0[j]], &[r], cat);
                }
            }
        }
        if !sig.result {
            return;
        }
        // A call through a function value: a result slot with no source
        // holds what the value captured, which a scoped closure's
        // returned value may borrow (`fn.closure.lifetime.return.scoped`).
        let captured: Vec<Region> = match b.tags[iu] {
            Tag::CallValue => (self.val(b.data[iu][0]).into_iter())
                .flat_map(|v| self.fun_tops(&v, Category::Flow, false))
                .map(|x| x.0)
                .collect(),
            _ => Vec::new(),
        };
        if ls.of(me.1).tops.is_empty() {
            let rs: Vec<Region> = (sig.bare.iter()).map(|&v| var(&mut self.t, v)).collect();
            self.each_into(&rs, &me.0);
            self.each_into(&captured, &me.0);
            return;
        }
        // A result slot behind a `&mut` is the place the callee lent, so a
        // store through it lands in its variable (`ref.generic.store`):
        // `*h.at(0) = v` with `fn at(&mut self, k: usize) -> &mut T`.
        let lay = ls.of(me.1);
        for (k, &to) in me.0.iter().enumerate() {
            let lent = under_mut(pool, &lay, k);
            if sig.outs.get(k).is_none_or(Vec::is_empty) {
                for &c in &captured {
                    self.flow(c, to);
                }
            }
            for &v in sig.outs.get(k).into_iter().flatten() {
                let r = var(&mut self.t, v);
                if lent {
                    self.c.equal(r, to, self.at);
                } else {
                    self.flow(r, to);
                }
            }
        }
    }

    /// The variable of lifetime `l` of the call at instruction `c`, made
    /// once, which that call and each call of the function value it
    /// returned share (`fn.type.lifetime.call.written`).
    fn call_lifetime(&mut self, c: u32, l: u32) -> Region {
        let rs = self.returned.entry(c).or_default();
        if let Some(&(_, r)) = rs.iter().find(|x| x.0 == l) {
            return r;
        }
        let r = self.t.fresh(1).start;
        rs.push((l, r));
        r
    }

    /// The universal region of the body's own lifetime `l`, made once:
    /// it holds what each parameter slot of that lifetime refers to.
    fn own_lifetime(&mut self, l: u32) -> Region {
        if let Some(&(_, r)) = self.owns.iter().find(|x| x.0 == l) {
            return r;
        }
        let r = self.t.fresh(1).start;
        self.owns.push((l, r));
        let params = self.s.own.map_or_default(|own| &own.params[..]);
        for (p, (_, ids)) in params.iter().enumerate() {
            for (k, _) in ids.iter().enumerate().filter(|x| *x.1 == l) {
                self.seed(r, Origin::Param(w(p), w(k)));
            }
        }
        r
    }

    /// Every region of `from` ⊑ every variable of `rs`, through one hub
    /// where `from` is several, by edges of category `cat`.
    fn flow_vars(&mut self, from: &[Region], rs: &[Region], cat: Category) {
        let h = match from {
            &[f] => f,
            _ if cat == Category::Flow => return self.each_into(from, rs),
            _ => {
                let h = self.t.fresh(1).start;
                for &f in from {
                    self.flow(f, h);
                }
                h
            }
        };
        let at = self.s.b.syn[self.at as usize];
        for &r in rs {
            match cat {
                Category::Flow => self.flow(h, r),
                _ => self.checked(h, r, cat, at),
            }
        }
    }

    /// A checked edge `from ⊑ to` at the current instruction, reported
    /// at node `at`.
    fn checked(&mut self, from: Region, to: Region, cat: Category, at: NodeIdx) {
        self.c.outlives(from, to, self.at, cat);
        self.sites.insert((from, to, self.at), at);
    }

    /// Where a diagnostic about value `v` of the current instruction
    /// points: at `v`, or at the instruction for a constant.
    fn node(&self, v: u32) -> NodeIdx {
        let b = self.s.b;
        let here = b.syn[self.at as usize];
        let at = (self.s.ty(v).is_some()).then(|| b.syn.get(v as usize).copied());
        at.flatten().filter(|n| *n != NodeIdx::NONE).unwrap_or(here)
    }

    /// The capture slots at the top of view `v`, each with the category
    /// of its check: `cat`, or a suspension's [`Category::Held`] with
    /// `held`, where the destination's type has no position for it
    /// (`ref.dep.suspension.local`).
    fn fun_tops(&self, v: &View, cat: Category, held: bool) -> Vec<(Region, Category)> {
        let l = self.s.ls.of(v.1);
        let fun = |k: usize| {
            l.slots
                .get(k)
                .filter(|s| s.top && s.fun && (held || !s.hold))
        };
        (v.0.iter().enumerate())
            .filter_map(|(k, &r)| Some((r, if fun(k)?.hold { Category::Held } else { cat })))
            .collect()
    }

    /// A store into the place `word` the caller may own: each top slot of
    /// `value` ⊑ the top slot of the place it lands in, checked against
    /// that slot's lifetime (`ref.lifetime.store.field`); with `merge` or
    /// where the two do not line up, every top slot ⊑ each of them. A
    /// captured function value stored into a top-level binding ⊑ `'static`.
    fn caller_store(&mut self, word: u32, value: &View, merge: bool) {
        let (b, ls) = (self.s.b, self.s.ls);
        let at = b.syn[self.at as usize];
        let Some(p) = b.decode_place(word) else {
            return;
        };
        if let PlaceRoot::Global(..) = p.root {
            for (r, cat) in self.fun_tops(value, Category::CallerPlace, true) {
                self.checked(r, self.stat, cat, at);
            }
            return;
        }
        if p.proj.first() != Some(&Proj::Deref) {
            return;
        }
        let (_, Some(place)) = self.place(self.at, word, usize::MAX, (false, false)) else {
            return;
        };
        let (from, to) = (self.split(value).0, self.split(&place).0);
        if !merge && from.len() == to.len() && ls.of(value.1).tops.len() == from.len() {
            for (&x, &y) in from.iter().zip(&to) {
                self.checked(x, y, Category::CallerPlace, at);
            }
        } else {
            self.flow_vars(&from, &to, Category::CallerPlace);
        }
    }

    /// Each destination that keeps a captured function value
    /// (`ref.generic.outlives.read`): its top capture slots ⊑ `'static`, by
    /// the destination's category. A call checks its arguments' in
    /// [`Gen::call`].
    fn escapes(&mut self, i: u32) {
        let (b, s, iu) = (self.s.b, self.s, i as usize);
        // Each kept value, its category, and whether a suspension's slot
        // counts: not where the destination's type carries it.
        let mut kept: Vec<(u32, Category, bool)> = Vec::new();
        let mut parts = |pick: &dyn Fn(Word) -> bool, cat, held| {
            slots(b, iu, |_, v, word| {
                if pick(word) {
                    kept.push((v, cat, held));
                }
            });
        };
        let consume = |w: Word| matches!(w, Word::Value(Role::Consume));
        match b.tags[iu] {
            Tag::Ref
                if s.boxes.contains(&i)
                    && matches!(s.pool.get(b.ty[iu]), TyData::Ref { counted: true, .. }) =>
            {
                if let (_, Some(p)) = self.place(i, b.data[iu][0], usize::MAX, (false, false)) {
                    for (r, cat) in self.fun_tops(&p, Category::Box, true) {
                        self.checked(r, self.stat, cat, b.syn[iu]);
                    }
                }
            }
            Tag::Store => {
                let [place, v] = b.data[iu];
                if !self.local_target(place) {
                    let held = self.field_drops_held(i, place);
                    kept.push((v, Category::FieldCapture, held));
                }
            }
            Tag::NewStruct
            | Tag::CopyStruct
            | Tag::NewVariant
            | Tag::NewTuple
            | Tag::NewList
            | Tag::NewMap => {
                parts(&consume, Category::FieldCapture, false);
                // A field of a type parameter keeps what it captures in the
                // struct's slot (`ref.generic.outlives.field`), and one that
                // writes a suspension's lifetime what it holds.
                if let (Tag::NewStruct, TyData::Adt(AdtId::Declared(def), _)) =
                    (b.tags[iu], s.pool.get(b.ty[iu]))
                    && let Some(item) = s.cx.lookup.item(def)
                    && let ItemData::Struct(fields, _) = &item.data
                {
                    let static_bound = s.cx.names.known.static_bound;
                    let rec = b.record(b.data[iu][1]);
                    let capturing = |f: &hd_resolve::Field| {
                        capturing_field(s.pool, static_bound, def, &item.generics, f.ty)
                    };
                    kept.retain_mut(|(v, _, held)| {
                        let Some((_, f)) = rec.iter().zip(fields).find(|(x, _)| *x == v) else {
                            return true;
                        };
                        *held = !capturing(f) && !writes_held(s.ls, f);
                        !capturing(f)
                    });
                }
            }
            Tag::Intrinsic => parts(&consume, Category::FieldCapture, false),
            Tag::With | Tag::ContextNew => {
                parts(&|w| w == Word::Provider, Category::Provider, true);
            }

            Tag::Read | Tag::Ref => {}
            tag => debug_assert!(tag.is_inert(), "{tag:?}"),
        }
        for (v, cat, held) in kept {
            let at = self.node(v);
            for (r, cat) in self.val(v).map_or_default(|v| self.fun_tops(&v, cat, held)) {
                self.checked(r, self.stat, cat, at);
            }
        }
    }

    /// Whether the place `word` is the whole of a local: the local itself,
    /// or `*r` for a `:=` local `r` bound to `&mut k` of a local `k`. A
    /// store there keeps a captured function value in the local, where
    /// the walk follows it (`ref.generic.outlives.read` names no local).
    fn local_target(&self, word: u32) -> bool {
        let b = self.s.b;
        let whole_local = |p: &Option<hd_tir::ir::Place>| {
            (p.as_ref()).is_some_and(|p| p.proj.is_empty() && matches!(p.root, PlaceRoot::Local(_)))
        };
        let p = b.decode_place(word);
        if whole_local(&p) {
            return true;
        }
        // `*r`: a dereference of the read of a whole local `r`.
        let read = (p.filter(|p| p.proj[..] == [Proj::Deref]))
            .and_then(|p| {
                if let PlaceRoot::Value(v) = p.root {
                    self.read_of(v.0)
                } else {
                    None
                }
            })
            .and_then(|v| b.decode_place(b.data[v as usize][0]));
        let Some(PlaceRoot::Local(r)) = read.filter(|q| q.proj.is_empty()).map(|q| q.root) else {
            return false;
        };
        let shorts = self.shorts.get_or_init(|| {
            use hd_tir::ir::local_flags::{PARAM, SHORT};
            let short = |l: u32| {
                (b.local_flags.get(l as usize)).is_some_and(|f| f & (SHORT | PARAM) == SHORT)
            };
            (0..b.tags.len())
                .filter(|&i| b.tags[i] == Tag::Store)
                .filter_map(|i| Some((b.decode_place(b.data[i][0])?, b.data[i][1])))
                .filter_map(|(q, v)| match q.root {
                    PlaceRoot::Local(l) if q.proj.is_empty() && short(l.raw()) => {
                        Some((l.raw(), v))
                    }
                    _ => None,
                })
                .collect()
        });
        shorts.get(&r.raw()).is_some_and(|&v| {
            self.s.ty(v).is_some()
                && b.tags[v as usize] == Tag::Ref
                && whole_local(&b.decode_place(b.data[v as usize][0]))
        })
    }

    /// Whether a store into the place `word` lands in a struct's field whose
    /// declared type is no type parameter and writes no suspension's
    /// lifetime, which drops what a suspension holds
    /// (`ref.dep.suspension.local`).
    fn field_drops_held(&mut self, i: u32, word: u32) -> bool {
        let (b, pool) = (self.s.b, self.s.pool);
        let Some(p) = b.decode_place(word) else {
            return false;
        };
        let Some(&Proj::Field(j)) = p.proj.last() else {
            return false;
        };
        let (_, Some((_, mut t))) = self.place(i, word, p.proj.len() - 1, (false, false)) else {
            return false;
        };
        while let TyData::Ref { inner: x, .. } = pool.get(t) {
            t = x;
        }
        let Some((def, _)) = pool.adt(t) else {
            return false;
        };
        let Some(item) = self.s.cx.lookup.item(def) else {
            return false;
        };
        let ItemData::Struct(fields, _) = &item.data else {
            return false;
        };
        let static_bound = self.s.cx.names.known.static_bound;
        fields.get(j as usize).is_some_and(|f| {
            !capturing_field(pool, static_bound, def, &item.generics, f.ty)
                && !writes_held(self.s.ls, f)
        })
    }

    /// Returned value `v`'s top slots ⊑ the universal region of the
    /// lifetimes of each result slot, checked (`ref.dep.return`).
    /// Value `v`, returned by the body or by closure `sub`, into the
    /// universal regions of `slots`. A scoped closure's top slot that no
    /// lifetime names flows into its capture regions, or into `'static` at
    /// a position of a type parameter bounded by it
    /// (`fn.closure.lifetime.return.scoped`).
    fn returns(
        &mut self,
        v: u32,
        sub: Option<usize>,
        slots: &[Option<Vec<u32>>],
        scoped: Option<(&[Region], &[ScopedSlot])>,
    ) {
        let Some(view) = self.val(v) else { return };
        let mut from = self.split(&view).0;
        if from.len() != slots.len() {
            let h = self.t.fresh(1).start;
            for &r in &from {
                self.c.outlives(r, h, v, Category::Flow);
            }
            from = vec![h; slots.len()];
        }
        for (k, (&f, ids)) in from.iter().zip(slots).enumerate() {
            let Some(ids) = ids else { continue };
            let at = scoped.map(|(into, at)| (into, at.get(k).copied().unwrap_or(ScopedSlot::Own)));
            let open = match at {
                Some((_, ScopedSlot::Static)) if ids.is_empty() => {
                    self.c.outlives(f, self.stat, v, Category::ScopedStatic);
                    let at = self
                        .s
                        .b
                        .syn
                        .get(v as usize)
                        .copied()
                        .unwrap_or(NodeIdx::NONE);
                    self.sites.insert((f, self.stat, v), at);
                    false
                }
                Some((into, ScopedSlot::Param)) => {
                    for &c in into {
                        self.c.outlives(f, c, v, Category::Flow);
                    }
                    true
                }
                Some((into, ScopedSlot::Own)) if ids.is_empty() => {
                    for &c in into {
                        self.c.outlives(f, c, v, Category::Flow);
                    }
                    true
                }
                _ => false,
            };
            let t = &mut self.t;
            let map = if open {
                &mut self.open
            } else {
                &mut self.universal
            };
            let u = *(map.entry((sub, ids.clone()))).or_insert_with(|| t.fresh(1).start);
            self.c.outlives(f, u, v, Category::Result);
        }
    }

    /// Whether the place `word` is a field written `&'static T`: one field
    /// map lookup per projection of the place.
    fn static_field_place(&self, word: u32) -> bool {
        let (b, pool, ls, cx) = (self.s.b, self.s.pool, self.s.ls, self.s.cx);
        let Some(p) = b.decode_place(word) else {
            return false;
        };
        let Some((&Proj::Field(j), init)) = p.proj.split_last() else {
            return false;
        };
        let mut t = match p.root {
            PlaceRoot::Local(l) => b.local_ty[l.idx()],
            PlaceRoot::Global(_, t) => t,
            PlaceRoot::Value(v) => match self.s.ty(v.0) {
                Some(t) => t,
                None => return false,
            },
            PlaceRoot::Ptr(_) => return false,
        };
        let mut variant = None;
        for q in init {
            t = match *q {
                Proj::Field(k) => match ls.field_slots(cx, t, variant.take(), k) {
                    Some((ft, _)) => ft,
                    None => return false,
                },
                Proj::Deref => referent(pool, t),
                Proj::Variant(k) => {
                    variant = Some(k);
                    t
                }
                // A list's element or a map's value.
                Proj::Elem(_) => match pool.get(t) {
                    TyData::Adt(AdtId::Declared(def), args) if def == cx.names.known.list => {
                        match pool.list_items(args).first() {
                            Some(&e) => e,
                            None => return false,
                        }
                    }
                    TyData::Adt(AdtId::Declared(def), args) if def == cx.names.known.map => {
                        match pool.list_items(args).get(1) {
                            Some(&e) => e,
                            None => return false,
                        }
                    }
                    _ => return false,
                },
            };
        }
        ls.field_static(cx, t, variant, j)
    }

    /// Value `v`'s top slot ⊑ `'static`, checked at `v`
    /// (`ref.static.source.error`).
    fn statics(&mut self, v: u32) {
        self.statics_at(v, &[0], Category::Static);
    }

    /// Value `v`'s slots `slots` ⊑ `'static`, each checked at `v`
    /// (`ref.static.source.error`).
    fn statics_at(&mut self, v: u32, slots: &[u32], category: Category) {
        let Some(view) = self.val(v) else { return };
        let node = self.node(v);
        let regions = view.0;
        let stat = self.stat;
        for &k in slots {
            if let Some(&r) = regions.get(k as usize) {
                self.checked(r, stat, category, node);
            }
        }
    }

    /// The local reference a trait value reference is made from, through
    /// its block and the coercion to the trait value: the `&dyn` takes it
    /// as a coercion would (`trait.dyn.ref.convert`).
    fn dyn_source(&self, mut v: u32) -> Option<View> {
        let b = self.s.b;
        while self.s.ty(v).is_some() {
            let [x, y] = b.data[v as usize];
            match b.tags[v as usize] {
                Tag::Block => v = y,
                Tag::Coerce
                    if b.row_adaptation(v as usize).is_none()
                        && local_ref(self.s.pool, self.s.ty(x)?) == Some((false, false)) =>
                {
                    return self.val(x);
                }
                Tag::Coerce if b.row_adaptation(v as usize).is_none() => v = x,
                _ => return None,
            }
        }
        None
    }

    fn step(&mut self, i: u32) {
        let (b, pool) = (self.s.b, self.s.pool);
        let iu = i as usize;
        let [a, d] = b.data[iu];
        let Some(me) = self.val(i) else { return };
        if let Some(&top) = me.0.first()
            && exclusive::reborrow(self.s, i)
        {
            self.seed(top, Origin::Site(i));
        }
        if b.tags[iu] == Tag::RefDyn
            && let Some(v) = self.dyn_source(a)
        {
            return self.relate(&v, &me, false, false);
        }
        // `$.use(K)` lends the provider the body received, which lies in no
        // parameter: a local reference, never returned or stored past the
        // body (`req.use.value.local`).
        if b.provider_ref(iu) {
            for &slot in &self.s.ls.of(me.1).tops {
                self.seed(me.0[slot], Origin::Hidden(i));
            }
        }
        match b.tags[iu] {
            Tag::Store => {
                if self.static_field_place(a) {
                    self.statics(d);
                }
                if let Some(v) = self.val(d) {
                    self.store(a, &v, false);
                    self.caller_store(a, &v, false);
                }
            }
            Tag::Intrinsic => {
                let ops = intrinsic_ops(b, iu);
                if matches!(
                    IntrinsicOp::from_u32(a),
                    Some(IntrinsicOp::MapSlotEntry | IntrinsicOp::MapSlotEntryMut)
                ) {
                    // The loop lends its snapshot's slots for this step.
                    // Its pattern is the origin's scope, including when a
                    // holder would otherwise carry a previous iteration.
                    for &slot in &self.s.ls.of(me.1).tops {
                        self.seed(me.0[slot], Origin::Hidden(i));
                    }
                }
                let keeps = matches!(
                    IntrinsicOp::from_u32(a),
                    Some(IntrinsicOp::ListPush | IntrinsicOp::ListFill | IntrinsicOp::MapSet)
                );
                if let Some((&coll, kept)) = ops.split_first()
                    && keeps
                    && self.s.ty(coll).is_some_and(|t| holds_local_ref(pool, t))
                    && b.tags[coll as usize] == Tag::Read
                {
                    for &v in kept {
                        if let Some(v) = self.val(v).filter(|v| holds_local_ref(pool, v.1)) {
                            self.store(b.data[coll as usize][0], &v, true);
                            self.caller_store(b.data[coll as usize][0], &v, true);
                        }
                    }
                }
                // A collection intrinsic's result holds what its operands hold.
                for &v in ops {
                    if let Some(v) = self.val(v) {
                        self.relate(&v, &me, false, true);
                    }
                }
            }
            Tag::Break => {
                if let (Some(v), Some(&t)) = (self.val(d), b.label_inst.get(a as usize)) {
                    let to = self.val(t).expect("a label's instruction");
                    self.relate(&v, &to, false, false);
                }
            }
            // A new object holds what its value holds (`ref.box.local`):
            // the counted reference's slots are the value's.
            Tag::Ref if self.counted_holding(me.1) => {
                if let (_, Some(p)) = self.place(i, a, usize::MAX, (true, false)) {
                    self.relate(&p, &me, false, false);
                }
            }
            Tag::Ref if !me.0.is_empty() => {
                let inv = is_mut(pool, me.1);
                let (at, place) = self.place(i, a, usize::MAX, (true, inv));
                if let Some((lr, l)) = self.counted_binding(a) {
                    self.flow(lr, me.0[0]);
                    if self.fresh.contains(&l) {
                        self.seed(me.0[0], Origin::Local(l));
                    }
                } else if !self.path_ref(i, at, me.0[0]) {
                    self.lies_in(at, me.0[0]);
                }
                if exclusive::site(self.s, i) {
                    self.seed(me.0[0], Origin::Site(i));
                } else if exclusive::runtime_site(self.s, i) {
                    self.seed(me.0[0], Origin::Lent(i));
                }
                if let Some(h) = self.through_pointer(a) {
                    self.seed(me.0[0], Origin::Through(h));
                }
                let inner = (me.0[1..].to_vec(), referent(pool, me.1));
                // A reborrow of a local's or a reference's part, shared or
                // `&mut`, has that part's own slots, by the field slot maps
                // (`ref.dep.origin.position.union`, `ref.lifetime.store.field`).
                let own = place.as_ref().filter(|p| {
                    matches!(at, Some(Ok(Origin::Local(_)) | Err(_))) && p.1 == inner.1
                });
                if let Some(p) = own {
                    return self.relate(p, &inner, inv, false);
                }
                // Otherwise the referent holds what its storage holds, each
                // slot the union of all of them through a hub where the
                // place is a part of it, even one with as many slots.
                let held = match at {
                    Some(Ok(Origin::Local(l))) => Some(self.local(l)),
                    Some(Err(v)) => self
                        .val(v)
                        .map(|v| self.project(v, &[Proj::Deref], (true, inv))),
                    // The hidden local of `&e` on a value.
                    Some(Ok(Origin::Hidden(h))) if h == i => place.map(|place| {
                        let h = (self.t.fresh(self.width(inner.1)).collect(), inner.1);
                        self.relate(&place, &h, false, false);
                        self.hidden.insert(i, h.clone());
                        h
                    }),
                    _ => None,
                };
                if let Some(held) = held {
                    let part = held.1 != inner.1;
                    self.relate(&held, &inner, inv, part);
                }
            }
            Tag::Read => match self.place(i, a, usize::MAX, (true, false)) {
                (_, Some(p)) => self.relate(&p, &me, false, false),
                // A trait value through a counted reference has the origins
                // of the place that reference was read from.
                (at, None) => {
                    if super::is_dyn(pool, me.1)
                        && !matches!(at, Some(Ok(Origin::Global(_) | Origin::Static(_))))
                    {
                        me.0.iter().for_each(|&r| self.lies_in(at, r));
                    }
                }
            },
            Tag::Call | Tag::Await | Tag::CallValue => {
                let s = self.s;
                if let Some(sig) = s.calls.get(&i) {
                    self.call(sig, &me);
                }
            }
            // `ref.generic.outlives.argument-origins`: what each captured
            // local holds.
            Tag::Closure if !b.is_instantiation(iu) => {
                if let [start, len, ..] = *b.record(d) {
                    for c in start..start.saturating_add(len) {
                        let Some(&l) = b.cap_local.get(c as usize) else {
                            continue;
                        };
                        let held = self.split(&self.local(l.raw())).0;
                        if self.s.reported.contains(&l) {
                            let t = &mut self.t;
                            let h = *(self.unkept.entry(a as usize))
                                .or_insert_with(|| t.fresh(1).start);
                            self.each_into(&held, &[h]);
                        } else {
                            self.each_into(&held, &me.0);
                            if let Some(&h) = self.captured.get(&i) {
                                self.each_into(&held, &[h]);
                            }
                        }
                    }
                }
            }
            Tag::Coerce if b.row_adaptation(iu).is_some() => {
                // Like a closure capturing a local function, the fresh wrapper
                // owns the source callable and holds all of its capture origins.
                // Do not relate its storage or signature slots as an alias.
                if let Some(v) = self.val(a) {
                    let held = self.split(&v).0;
                    self.each_into(&held, &me.0);
                }
            }
            Tag::Coerce => {
                if let Some(v) = self.val(a) {
                    self.relate(&v, &me, false, false);
                }
                // A `*T` where a `&T` is expected is `&*p`: a local
                // reference to what `p` was read from (`ref.dep.call`).
                let from = self.s.ty(a).and_then(|t| local_ref(pool, t));
                if let (Some((true, _)), Some((false, _)), Some(&r)) =
                    (from, local_ref(pool, me.1), me.0.first())
                {
                    self.lend(i, r);
                }
            }
            // A block's, a branch's and a loop's value, and a construction's
            // parts, each by its field slot map (`ref.dep.origin.parts`).
            tag => {
                let mut parts = Vec::new();
                slots(b, iu, |_, v, word| {
                    if matches!(word, Word::Block | Word::Value(Role::Tail | Role::Consume)) {
                        parts.push(v);
                    }
                });
                let cons = matches!(tag, Tag::NewTuple | Tag::NewStruct | Tag::NewVariant);
                let (rec, variant) = (
                    if cons { b.record(d) } else { &[] },
                    (tag == Tag::NewVariant).then_some(a),
                );
                for v in parts {
                    let j = rec.iter().position(|&x| x == v);
                    if j.is_some_and(|j| self.s.ls.field_static(self.s.cx, me.1, variant, w(j))) {
                        self.statics(v);
                    }
                    let field =
                        j.and_then(|j| self.s.ls.field_slots(self.s.cx, me.1, variant, w(j)));
                    let to = match field {
                        Some((ty, at)) => self.field(&me, ty, at, &[], (false, true)),
                        None => me.clone(),
                    };
                    if let Some(v) = self.val(v) {
                        self.relate(&v, &to, false, false);
                    }
                }
            }
        }
    }
}

/// Generates the body's constraints and checked edges, solves them, and
/// returns the diagnostics the solution gives.
pub(super) fn solve(s: &Inputs<'_>, r: &Returns<'_>) -> Verdicts {
    let b = s.b;
    let mut g = Gen {
        s,
        t: RegionTable::default(),
        c: Constraints::default(),
        loans: Vec::new(),
        ids: HashMap::default(),
        locals: w(b.local_ty.len()),
        at: 0,
        stat: 0,
        sites: HashMap::default(),
        hidden: HashMap::default(),
        universal: HashMap::default(),
        open: HashMap::default(),
        owns: Vec::new(),
        returned: HashMap::default(),
        shorts: std::cell::OnceCell::new(),
        stored: std::cell::OnceCell::new(),
        lent: HashMap::default(),
        lent_by: HashMap::default(),
        fresh: HashSet::default(),
        receivers: HashMap::default(),
        bound: Vec::new(),
        captured: HashMap::default(),
        unkept: HashMap::default(),
    };
    let widths: Vec<u32> = (b.local_ty.iter().map(|&t| g.width(t)))
        .chain((0..b.tags.len()).map(|i| g.width(b.ty[i]).max(u32::from(b.tags[i] == Tag::Ref))))
        .collect();
    for n in widths {
        g.t.push(n);
    }
    g.stat = g.t.fresh(1).start;
    for &(c, _) in r.scoped.values() {
        let h = g.t.fresh(1).start;
        g.captured.insert(c, h);
    }
    // The lifetimes of a call that a later call of the function value it
    // returned passes at, before the walk reaches either call.
    let mut at: Vec<(u32, u32)> = (s.calls.values())
        .flat_map(|c| c.links.iter().flat_map(|&(x, y)| [x, y]))
        .filter_map(|v| match v {
            Var::At(c, l) => Some((c, l)),
            _ => None,
        })
        .collect();
    at.sort_stable();
    at.dedup();
    for (c, l) in at {
        g.call_lifetime(c, l);
    }
    for l in 0..g.locals {
        if b.local_flags[l as usize] & hd_tir::ir::local_flags::PARAM != 0 {
            g.param(l);
        }
    }
    // A result path's parameter may point anywhere in its referent.
    for (k, p) in s.paths.iter().enumerate() {
        if let Some(&r) = g.local(p.param).0.first() {
            g.seed(r, Origin::Outside(w(k)));
        }
    }
    for i in 0..w(b.tags.len()) {
        g.at = i;
        g.step(i);
        g.escapes(i);
    }
    // `ref.static.value`: each value a `&'static T` binding takes, one
    // checked edge from its top slot into `'static`.
    for (v, slots, category) in s.statics {
        if let Some(i) = v.as_inst() {
            g.at = i.0;
            g.statics_at(i.0, slots, *category);
        }
    }
    g.call_loans();
    if let Some((_, slots)) = r.own {
        for v in returned(b, r.root) {
            g.returns(v, None, slots, None);
        }
    }
    for (sub, dep) in r.closures {
        let slots: Vec<_> = (dep.result_ids(s.ls, dep.ret).into_iter().map(Some)).collect();
        // A scoped closure's value holds what its returned value borrows
        // at a position its lifetimes do not name, so the call's result
        // holds it where it holds the closure's captures
        // (`fn.closure.lifetime.return.scoped`).
        let scoped = r.scoped.get(sub).map(|&(c, at)| {
            let into = g.val(c).map_or_else(Vec::new, |v| g.split(&v).0);
            (into, at)
        });
        for v in returned(b, b.sub_root[*sub]) {
            g.returns(
                v,
                Some(*sub),
                &slots,
                scoped.as_ref().map(|(c, s)| (&c[..], *s)),
            );
        }
    }
    let sol = g.c.solve(g.t.len());
    g.verdicts(&sol, r)
}

impl Gen<'_, '_> {
    /// The origins the top slots of view `v` hold.
    fn origins(&self, sol: &Solution, v: &View) -> Set {
        let tops = self.split(v).0;
        let loans = tops.iter().flat_map(|&r| sol.loans(r));
        let mut set: Set = (loans.map(|l| self.loans[l as usize]))
            .filter(|o| !matches!(o, Origin::Site(_) | Origin::Lent(_) | Origin::Outside(_)))
            .collect();
        set.sort_stable();
        set.dedup();
        set
    }

    /// Whether a top slot of value `v` holds `o`.
    fn has(&self, sol: &Solution, v: u32, o: Origin) -> bool {
        let (Some(&l), Some(v)) = (self.ids.get(&o), self.val(v)) else {
            return false;
        };
        (self.split(&v).0.iter()).any(|&r| sol.holds(r, l))
    }

    /// What instruction `i` uses, for the scope check: its value's
    /// origins, and for a place it reads, borrows or stores through, what
    /// each local or hidden local the place lies in holds, with that local.
    fn uses(&self, sol: &Solution, i: u32) -> Vec<(Option<Origin>, Origin)> {
        let b = self.s.b;
        let val = self.val(i).map(|v| self.origins(sol, &v));
        let mut out: Vec<_> = (val.unwrap_or_default().into_iter())
            .map(|o| (None, o))
            .collect();
        let (tag, word) = (b.tags[i as usize], b.data[i as usize][0]);
        let deref = || (b.decode_place(word)).is_some_and(|p| p.proj.contains(&Proj::Deref));
        if !(matches!(tag, Tag::Read | Tag::Ref) || tag == Tag::Store && deref()) {
            return out;
        }
        let storage = match self.lies(i, word) {
            Some(Ok(o)) => vec![o],
            Some(Err(v)) => self.val(v).map_or_default(|v| self.origins(sol, &v)),
            None => vec![],
        };
        for st in storage {
            let held = match st {
                Origin::Local(l) => Some(self.local(l)),
                Origin::Hidden(h) => self.hidden.get(&h).cloned(),
                _ => None,
            };
            let held = held.map_or_default(|v| self.origins(sol, &v));
            out.extend(held.into_iter().map(|o| (Some(st), o)));
        }
        out
    }

    /// Whether slot `j` of parameter `q`, a place the caller owns, may take
    /// `o`: the run of its referent's top slot, or its whole slot, has one
    /// lifetime, and a result of that lifetime may depend on `o`
    /// (`ref.lifetime.store`). A capture slot takes nothing
    /// (`ref.generic.outlives.read`).
    /// Whether slot `j` of closure parameter `q` is at a call's lifetime
    /// and `o` outlives that call: a place or temporary the closure's own
    /// body does not declare, which its call keeps alive as a capture
    /// (`fn.closure.lifetime.call`).
    fn outlives_call(&self, q: u32, j: usize, o: Origin) -> bool {
        let b = self.s.b;
        let Some(&(_, _, (lo, hi))) = self.bound.iter().find(|x| x.0 == q && x.1 == j) else {
            return false;
        };
        let at = match o {
            Origin::Param(l, _) | Origin::Local(l) => b.local_syn[l as usize],
            Origin::Hidden(h) => b.syn[h as usize],
            _ => return false,
        };
        at != NodeIdx::NONE && !(lo..hi).contains(&at.raw())
    }

    fn takes(&self, q: u32, j: usize, o: Origin) -> bool {
        let (pool, ls) = (self.s.pool, self.s.ls);
        let Some(own) = self.s.own else { return false };
        let Some((t, ids)) = own.params.get(q as usize) else {
            return false;
        };
        let lay = ls.of(*t);
        let Some(&s0) = lay.tops.iter().rev().find(|&&s0| s0 < j) else {
            return false;
        };
        if lay.slots.get(j).is_none_or(|x| x.fun) {
            return false;
        }
        // A referent held whole is at its one lifetime ([`super::Slot::whole`]).
        if lay.slots[j].whole {
            return ids.get(j).is_some_and(|&l| own.allows(ls, o, l));
        }
        let k = j - s0 - 1;
        let inner = ls.of(referent(pool, lay.slots[s0].ty));
        let Some((lo, hi)) = inner.runs().find(|&(lo, hi)| lo <= k && k < hi) else {
            return false;
        };
        let Some(lts @ [l, ..]) = ids.get(s0 + 1 + lo..s0 + 1 + hi) else {
            return false;
        };
        lts.iter().all(|x| x == l) && own.allows(ls, o, *l)
    }

    /// The diagnostics of the checked edges whose source holds a loan
    /// their target does not allow: a universal region of the result its
    /// lifetimes' parameter slots, a slot of a place the caller owns what
    /// [`Gen::takes`] allows, `'static` top-level bindings, a type
    /// parameter that only forwards captures the parameters' too, and the
    /// body's own lifetime a call passes an argument at its parameter
    /// slots of that lifetime.
    /// The run-time loans (`ref.excl.alias.loan`): each `Lent` site, and
    /// each `Site` that may cross a pointer, with the values and locals of
    /// its sub-body whose regions hold it. Each solved component's loans
    /// are read once. Cost: O(value and local slots + the loans of each
    /// distinct component).
    fn run_loans(&self, sol: &Solution) -> RunLoans {
        use hd_tir::own::loans::{Holder, Site};
        let b = self.s.b;
        // Each argument a call lends as a local reference, exclusively for a
        // `&mut`, whether or not its result holds it: a `*T` argument has
        // no region of its own.
        let lent_args: Vec<u32> = self.s.lent.iter().map(|x| x.0).collect();
        let lent_mut: HashSet<u32> = (self.s.lent.iter()).filter(|x| x.1).map(|x| x.0).collect();
        // A two-phase receiver's call, by its site.
        let phased: HashMap<u32, u32> = (self.s.lent.iter())
            .filter(|x| x.2 != NONE)
            .filter_map(|x| Some((u32::try_from(b.direct_value(x.0)?).ok()?, x.2)))
            .collect();
        let lent_reads: HashSet<u32> = (self.s.lent.iter())
            .filter_map(|x| b.direct_value(x.0).and_then(|v| u32::try_from(v).ok()))
            .collect();
        let mut index = vec![NONE; self.loans.len()];
        let mut sites: Vec<Site> = Vec::new();
        let mut by_inst: HashMap<u32, u32> = HashMap::default();
        // Each loan's origin word, then each lent argument's, which a
        // result need not hold.
        let origins = (self.loans.iter().enumerate())
            .filter_map(|(l, o)| match *o {
                Origin::Site(r) | Origin::Lent(r) => Some((Some(l), r)),
                _ => None,
            })
            .chain(lent_args.iter().map(|&a| (None, a)));
        let mut arg_sites = Vec::new();
        for (l, r) in origins {
            // The site is what a same-value coercion lends.
            let Some(i) = b.direct_value(r).and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            if (i as usize) >= b.len() || !exclusive::runtime_site(self.s, i) {
                continue;
            }
            // A `*T` read takes a loan only where a call lends it as a
            // local reference; passing a pointer is no access.
            if b.tags[i as usize] == Tag::Read && !lent_reads.contains(&i) {
                continue;
            }
            let excl = match b.tags[i as usize] {
                Tag::Ref => is_mut(self.s.pool, b.ty[i as usize]),
                _ => lent_mut.contains(&r),
            };
            // Loans of one site (its `Ref`'s and its call's) are one.
            let k = *by_inst.entry(i).or_insert_with(|| {
                sites.push(Site {
                    at: i,
                    word: 0,
                    activate: NONE,
                });
                w(sites.len() - 1)
            });
            match phased.get(&i) {
                Some(&call) => sites[k as usize].activate = call,
                None if excl => sites[k as usize].word |= hd_tir::ir::loan_word::EXCL,
                None => {}
            }
            match l {
                Some(l) => index[l] = k,
                None => arg_sites.push((r, k)),
            }
        }
        let mut rows = Vec::new();
        if sites.is_empty() {
            return (sites, rows);
        }
        let topo = hd_tir::ir::Topology::new(b);
        let mut by_comp: HashMap<u32, Vec<u32>> = HashMap::default();
        let mut add = |rows: &mut Vec<(Holder, u32)>,
                       h: Holder,
                       regions: &[Region],
                       sub: Option<u32>| {
            for &g in regions {
                let found = by_comp.entry(sol.component(g)).or_insert_with(|| {
                    sol.loans(g)
                        .filter_map(|l| (index[l as usize] != NONE).then_some(index[l as usize]))
                        .collect()
                });
                rows.extend(
                    found
                        .iter()
                        .filter(|&&k| {
                            sub.is_none_or(|s| topo.sub[sites[k as usize].at as usize] == s)
                        })
                        .map(|&k| (h, k)),
                );
            }
        };
        // A site's own value, and each coercion of it a call takes, holds
        // its loan until it is used, whatever its regions say (a `*T` read
        // lent as `&T` has none).
        let chains = (self.loans.iter().enumerate())
            .filter_map(|(l, o)| match *o {
                Origin::Site(r) | Origin::Lent(r) if index[l] != NONE => Some((r, index[l])),
                _ => None,
            })
            .chain(arg_sites);
        for (r, k) in chains {
            let mut v = r;
            while v != sites[k as usize].at && (v as usize) < b.len() {
                rows.push((Holder::Value(v), k));
                v = b.data[v as usize][0];
            }
            rows.push((Holder::Value(v), k));
        }
        // Exception (owner, 2026-11-19): a task holds no run-time loan, so
        // a suspending call's argument loans end with the call that makes
        // it, before anything polls it. This test is the one place.
        let suspend = self.s.cx.names.known.suspend;
        let task = |t: Ty| matches!(self.s.pool.get(t), TyData::Adt(AdtId::Declared(def), _) if def == suspend);
        for v in 0..w(b.len()) {
            if task(b.ty[v as usize]) {
                continue;
            }
            if let Some((regions, _)) = self.val(v) {
                add(
                    &mut rows,
                    Holder::Value(v),
                    &regions,
                    Some(topo.sub[v as usize]),
                );
            }
        }
        for l in 0..self.locals {
            if !task(b.local_ty[l as usize]) {
                add(&mut rows, Holder::Local(l), &self.local(l).0, None);
            }
        }
        // A `Ref` into a value read through a pointer (a loop's source
        // list, `for c in &a`) is lent from that read, which holds its
        // loan while it lives (`flow.for.ref.access`).
        for (k, site) in sites.iter().enumerate() {
            if b.tags[site.at as usize] != Tag::Ref {
                continue;
            }
            let hd_tir::ir::Root::Value(x) = b.view(b.data[site.at as usize][0]).root else {
                continue;
            };
            if b.tags.get(x as usize) == Some(&Tag::Read)
                && b.view(b.data[x as usize][0])
                    .steps(b)
                    .any(|s| matches!(s, Proj::Deref))
            {
                rows.push((Holder::Value(x), w(k)));
            }
        }
        // A local a holder value is stored into whole holds its loans,
        // whatever the local's regions say, and a read of it through no
        // dereference holds them too. Cost: one pass over the stores and
        // the reads, and the rows of each stored value and read local.
        crate::work::scan_work(rows.len());
        rows.sort_stable();
        let mut stored = Vec::new();
        for i in 0..b.len() {
            if b.tags[i] != Tag::Store {
                continue;
            }
            let Some((l, true)) = b.stored_local(i) else {
                continue;
            };
            let Some(v) = b
                .direct_value(b.data[i][1])
                .and_then(|v| u32::try_from(v).ok())
            else {
                continue;
            };
            let from = rows.partition_point(|r| r.0 < Holder::Value(v));
            for &(h, k) in &rows[from..] {
                if h != Holder::Value(v) {
                    break;
                }
                stored.push((Holder::Local(l.raw()), k));
            }
        }
        rows.extend(stored);
        // A read of such a local through no dereference holds its loans.
        crate::work::scan_work(rows.len());
        rows.sort_stable();
        let mut read = Vec::new();
        for i in 0..b.len() {
            if b.tags[i] != Tag::Read {
                continue;
            }
            let p = b.view(b.data[i][0]);
            let hd_tir::ir::Root::Local(l) = p.root else {
                continue;
            };
            if p.steps(b).any(|s| matches!(s, Proj::Deref)) {
                continue;
            }
            let from = rows.partition_point(|r| r.0 < Holder::Local(l));
            for &(h, k) in &rows[from..] {
                if h != Holder::Local(l) {
                    break;
                }
                read.push((Holder::Value(w(i)), k));
            }
        }
        rows.extend(read);
        // A place rooted at a holder `*T` value (one read through a
        // reference) is reached through what that value was read through, so a `Read` or `Ref` of it holds the value's
        // loans (`ref.excl.alias.path-pointer`): one pass in instruction
        // order, as a root comes before its place.
        let mut by_val: HashMap<u32, Vec<u32>> = HashMap::default();
        for &(h, k) in &rows {
            if let Holder::Value(v) = h {
                by_val.entry(v).or_default().push(k);
            }
        }
        for i in 0..w(b.len()) {
            if !matches!(b.tags[i as usize], Tag::Read | Tag::Ref) {
                continue;
            }
            let hd_tir::ir::Root::Value(x) = b.view(b.data[i as usize][0]).root else {
                continue;
            };
            // A root's regions (a tuple's slots) say which loans each part
            // holds; a `*T` read through it, or a place on a `*T`, has no
            // region for them and takes all.
            let counted = |v: u32| {
                (b.ty.get(v as usize))
                    .is_some_and(|&t| matches!(local_ref(self.s.pool, t), Some((true, _))))
            };
            if !counted(x) && !counted(i) {
                continue;
            }
            let Some(from) = by_val.get(&x).cloned() else {
                continue;
            };
            rows.extend(from.iter().map(|&k| (Holder::Value(i), k)));
            by_val.entry(i).or_default().extend(from);
        }
        crate::work::scan_work(rows.len());
        rows.sort_stable();
        rows.dedup();
        (sites, rows)
    }

    fn verdicts(&self, sol: &Solution, r: &Returns<'_>) -> Verdicts {
        let (b, ls, pool) = (self.s.b, self.s.ls, self.s.pool);
        // Each slot behind a parameter's top `&mut` is a place the caller owns.
        let mut caller: Vec<(Region, u32, usize)> = Vec::new();
        for l in 0..self.locals {
            if b.local_flags[l as usize] & hd_tir::ir::local_flags::PARAM == 0 {
                continue;
            }
            let (lay, rs) = (ls.of(self.s.params[l as usize]), self.local(l).0);
            if lay.slots.len() != rs.len() {
                continue;
            }
            for &s0 in lay
                .tops
                .iter()
                .filter(|&&s0| is_mut(pool, lay.slots[s0].ty))
            {
                caller.extend((s0 + 1..lay.slots[s0].end).map(|j| (rs[j], l, j)));
            }
        }
        let results: HashMap<Region, &(Option<usize>, Vec<u32>)> =
            (self.universal.iter().chain(&self.open))
                .map(|(k, &u)| (u, k))
                .collect();
        let opened: HashSet<Region> = self.open.values().copied().collect();
        // The components of the call lifetimes a later call of the
        // function value they returned passes at ([`Var::At`]), each with
        // the calls that made them, and, made once per component on its
        // first checked edge, the body's own lifetimes of the parameter
        // slots those calls passed there.
        let (mut at_comps, mut at_made) = (HashSet::default(), HashSet::default());
        for (&call, rs) in &self.returned {
            for &(_, r) in rs {
                at_comps.insert(sol.component(r));
                at_made.insert((sol.component(r), call));
            }
        }
        let at_lifetimes = std::cell::RefCell::<HashMap<u32, Vec<u32>>>::default();
        // The call that made the lifetime passes its own arguments at it,
        // which only make it longer.
        let at_allows = |e: &Edge, o: Origin| {
            let (to, c) = (e.to, sol.component(e.to));
            if !at_comps.contains(&c) || at_made.contains(&(c, e.inst)) {
                return true;
            }
            let mut memo = at_lifetimes.borrow_mut();
            let lts = memo.entry(c).or_insert_with(|| {
                let mut lts: Vec<u32> = sol
                    .loans(to)
                    .filter_map(|x| self.s.lifetime_of(self.loans[x as usize]))
                    .collect();
                lts.sort_stable();
                lts.dedup();
                lts
            });
            lts.iter().all(|&l| self.s.allows(o, l))
        };
        // `ref.static.source.error`: a static source, or a parameter slot
        // written `&'static T` (`ref.static.value`).
        let statik = |o: Origin| {
            matches!(o, Origin::Static(_))
                || r.own
                    .map(|(own, _)| own)
                    .or(self.s.own)
                    .is_some_and(|own| own.allows(ls, o, STATIC))
        };
        let allowed = |e: &Edge, l: Loan| {
            let o = self.loans[l as usize];
            let global = matches!(o, Origin::Global(_)) || statik(o);
            match e.cat {
                // A site loan only marks what a shared `Ref` reaches.
                _ if matches!(o, Origin::Site(_) | Origin::Lent(_)) => true,
                // An outside mark leaves only a returned slot of its path.
                _ if let Origin::Outside(k) = o => {
                    e.cat != Category::Result || !results[&e.to].1.contains(&(PATH + k))
                }
                Category::Flow => true,
                Category::Static
                | Category::StaticParam
                | Category::StaticProof
                | Category::ScopedStatic => statik(o),
                Category::Result => match (results[&e.to], r.own) {
                    ((None, ids), _) if ids.contains(&STATIC) => statik(o),
                    ((None, ids), Some((own, _))) => ids.iter().any(|&id| own.allows(ls, o, id)),
                    ((Some(sub), ids), _) => {
                        (r.closures.iter().find(|c| c.0 == *sub))
                            .is_some_and(|(_, dep)| closure_allows(ls, b, *sub, dep, o, ids))
                            || opened.contains(&e.to)
                                && (r.scoped.get(sub))
                                    .and_then(|(c, _)| self.captured.get(c))
                                    .is_some_and(|&h| sol.holds(h, l))
                            || self.unkept.get(sub).is_some_and(|&h| sol.holds(h, l))
                    }
                    _ => true,
                },
                Category::CallerPlace if e.to == self.stat => global,
                Category::CallerPlace => {
                    // A call may store what the place's own parameter holds
                    // (`ref.generic.store`).
                    let call = !matches!(b.tags[e.inst as usize], Tag::Store | Tag::Intrinsic);
                    (caller.iter().filter(|c| sol.same(e.to, c.0))).all(|&(_, q, j)| {
                        call && matches!(o, Origin::Param(p, _) if p == q)
                            || self.takes(q, j, o)
                            || self.outlives_call(q, j, o)
                    }) && (self.owns.iter().filter(|x| sol.same(e.to, x.1)))
                        .all(|&(l, _)| global || self.s.allows(o, l))
                }
                Category::Forward => global || matches!(o, Origin::Param(..)),
                // A call lifetime is at least each of the body's own
                // lifetimes its call passed a parameter's slot at, whatever
                // function value the result holds
                // (`fn.type.lifetime.call.written`).
                Category::Bound => {
                    global
                        || (self.owns.iter().filter(|x| sol.same(e.to, x.1)))
                            .all(|&(l, _)| self.s.allows(o, l))
                            && at_allows(e, o)
                }
                _ => global,
            }
        };
        let has = |v: u32, o: Origin| self.has(sol, v, o);
        let mut v = Verdicts::default();
        // A marker is queried after solving; a false condition must not
        // add a constraint or a lifetime error to an ordinary local value.
        let mut static_components = HashMap::default();
        for (value, slots, at, message) in self.s.markers {
            let view = value.as_inst().and_then(|i| self.val(i.0));
            let holds = slots.iter().all(|&k| {
                crate::work::scan_work(1);
                view.as_ref()
                    .and_then(|v| v.0.get(k as usize))
                    .is_some_and(|&r| {
                        *static_components
                            .entry(sol.component(r))
                            .or_insert_with(|| {
                                let edge = Edge {
                                    from: r,
                                    to: self.stat,
                                    inst: 0,
                                    cat: Category::StaticProof,
                                };
                                sol.loans(r).all(|l| {
                                    crate::work::scan_work(1);
                                    allowed(&edge, l)
                                })
                            })
                    })
            });
            if holds {
                v.markers.push((*at, message.clone()));
            }
        }
        let mut returns = HashSet::default();
        let violations = sol.violations(&self.c, allowed);
        let mut passed: HashSet<Origin> = HashSet::default();
        // A captured function value kept where it may not go is reported
        // there, and not again where a value holding it is passed on or
        // returned.
        let kept = |e: &Edge| {
            !matches!(
                e.cat,
                Category::Bound | Category::Result | Category::CallerPlace | Category::Flow
            )
        };
        for x in violations.iter().filter(|x| kept(&x.edge)) {
            let e = x.edge;
            let bad = sol.loans(e.from).filter(|&l| !allowed(&e, l));
            passed.extend(bad.map(|l| self.loans[l as usize]));
        }
        // An origin a call may not pass at a bound's lifetime is reported
        // once, at the first call that passes it, and not again where a
        // value holding it is passed on, stored or returned.
        for x in violations.iter().filter(|x| x.edge.cat == Category::Bound) {
            let e = x.edge;
            let bad = sol.loans(e.from).filter(|&l| !allowed(&e, l));
            let fresh: Vec<Origin> = (bad.map(|l| self.loans[l as usize]))
                .filter(|o| !passed.contains(o))
                .collect();
            let (Some(&o), Some(at)) = (
                fresh.iter().min(),
                self.sites.get(&(e.from, e.to, e.inst)).copied(),
            ) else {
                continue;
            };
            passed.extend(fresh);
            let l = (self.owns.iter())
                .find(|&&(l, r)| sol.same(e.to, r) && !self.s.allows(o, l))
                .map_or(NO_SOURCE, |x| x.0);
            let value = self.s.calls.get(&e.inst).is_some_and(|c| c.by_value);
            v.bounds.push((at, o, l, value));
        }
        // A closure's returned value that may not depend on an origin is
        // reported there, and not again where a scoped closure's call
        // result holding it is returned or stored
        // (`fn.closure.lifetime.return.scoped`).
        let closure_result = |e: &Edge| {
            e.cat == Category::Result && results.get(&e.to).is_some_and(|x| x.0.is_some())
        };
        let mut returned_bad: HashSet<Origin> = HashSet::default();
        for x in violations.iter().filter(|x| closure_result(&x.edge)) {
            let e = x.edge;
            let bad = sol.loans(e.from).filter(|&l| !allowed(&e, l));
            returned_bad.extend(bad.map(|l| self.loans[l as usize]));
        }
        for x in violations.iter().filter(|x| x.edge.cat != Category::Bound) {
            let e = x.edge;
            let bad = sol.loans(e.from).filter(|&l| !allowed(&e, l));
            let reported = |o: &Origin| {
                matches!(e.cat, Category::Result | Category::CallerPlace)
                    && (passed.contains(o) || !closure_result(&e) && returned_bad.contains(o))
            };
            let bad = bad.map(|l| self.loans[l as usize]).filter(|o| !reported(o));
            let Some(o) = bad.min() else {
                continue;
            };
            let at = self.sites.get(&(e.from, e.to, e.inst)).copied();
            match e.cat {
                Category::Result if returns.insert(e.inst) => {
                    let at = site(b, &has, e.inst, o);
                    match results[&e.to] {
                        (None, ids) if ids.contains(&STATIC) => v.statics.push((at, o)),
                        (None, ids) => v.results.push((at, o, *ids.first().unwrap_or(&NO_SOURCE))),
                        (Some(sub), _) => v.closures.push((at, o, r.scoped.contains_key(sub))),
                    }
                }
                Category::Result => {}
                Category::CallerPlace => v.stores.extend(at),
                Category::Static => v.statics.extend(at.map(|at| (at, o))),
                cat => v
                    .capture
                    .extend(at.map(|at| (at, o, message(cat, b.tags[e.inst as usize])))),
            }
        }
        // Nor where the scope check meets it in what such a call returned.
        v.scope = scoped_uses(b, self.s.cx, r.skip, &|i| {
            let mut uses = self.uses(sol, i);
            uses.retain(|(_, o)| !returned_bad.contains(o));
            uses
        });
        v.conflicts = self.conflicts(sol);
        v.run_loans = self.run_loans(sol);
        let calls = self.call_conflicts(sol, &v.conflicts);
        v.conflicts.extend(calls);
        v
    }
}

/// The message of a captured function value kept at a destination of
/// category `cat` by an instruction of tag `tag`.
fn message(cat: Category, tag: Tag) -> &'static str {
    match (cat, tag) {
        (Category::Held, _) => HELD_MSG,
        (Category::Box, _) => BOX_MSG,
        (Category::Provider, _) => PROVIDER_MSG,
        (Category::StaticParam, _) => STATIC_MSG,
        (Category::ScopedStatic, _) => SCOPED_STATIC_MSG,
        (Category::StaticProof, _) => PROOF_MSG,
        (Category::FieldCapture, Tag::Store) => STORE_FN_MSG,
        (Category::FieldCapture, Tag::Intrinsic) => ELEM_MSG,
        (Category::FieldCapture, Tag::Call | Tag::Await | Tag::CallValue)
        | (Category::Forward, _) => FN_PARAM_MSG,
        _ => FIELD_MSG,
    }
}

/// Whether field `f` names a lifetime for a suspension of its type
/// (`ref.dep.suspension.lifetime`).
fn writes_held(ls: &Layouts<'_>, f: &hd_resolve::Field) -> bool {
    let lts = ls.slot_lifetimes(f.ty, &f.lifetimes);
    (ls.of(f.ty).slots.iter().zip(&lts)).any(|(s, &l)| s.hold && l != 0)
}
