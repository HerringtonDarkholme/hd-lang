//! The keys of stored emitted units (#2423, `crates/hd_wasm/DESIGN.md`
//! §23.41): what a unit's emission reads, hashed, as Go's action ID
//! hashes a compile's inputs, and the reads it records, checked again on
//! reuse, as rustc's `try_mark_green` checks a work product's.
//!
//! A unit's emission is a function of [`Input`] and the link's
//! [`Facts`]. Its key holds the run (the store's fingerprint), the
//! link's program-wide facts, its instance and that instance's content;
//! the other instances it looks up by key ([`crate::module::Module::inst`])
//! are its reads. Cost per link: one content hash per instance a unit
//! keys or reads, each at most once, and one pass over the facts.

use std::sync::{Arc, OnceLock};

use hd_base::sharded::Memo;
use hd_base::{DefId, Hash128, HashMap, InstId, SliceSort as _, StableHasher};
use hd_mono::Target;
use hd_mono::layout::CanonMemo;
use hd_types::Ty;
use hd_types::part_sets::PartSets;

use crate::module::Facts;
use crate::{Entry, Input, UnitStore};

/// A body's hash and the declarations it names; `None` for a body with no
/// wire form.
type BodyNames = Option<(Hash128, Box<[DefId]>)>;

/// What each instance's unit key holds of the instance itself, before the
/// link decides its loans ([`Bases::base`]): the loan facts' store keys
/// on it (`emit::loan_facts`), and the unit's key adds the loans.
pub(crate) struct Bases<'i, 'a> {
    input: &'i Input<'a>,
    store: &'a dyn UnitStore,
    /// Each instance's base, by id, made on first use; `None` for an
    /// instance whose body has no wire form, whose unit is not stored.
    made: Vec<OnceLock<Option<Hash128>>>,
    /// Each instance's body, by number: the instances of one item's
    /// sub-bodies share their body, which is hashed once
    /// ([`Bases::body_hash`]), so n closures of one body hash it once, not
    /// n times.
    groups: &'i crate::emit::BodyGroups<'i>,
    /// Each distinct body's hash and the declarations it names, made on
    /// first use.
    bodies: Vec<OnceLock<BodyNames>>,
    /// The entry's roots and held item ([`Entry::root`], [`Entry::held`]).
    roots: hd_base::HashSet<DefId>,
    /// Each type's `canon` digest, for the link: every instance's content
    /// reads the digests the instances before it made, so a nest of
    /// generic instances over `List[List[...]]` hashes each level once,
    /// not once per instance that names it. In shards by type, so the
    /// link's threads look a digest up without waiting on each other.
    canons: Memo<Ty, Hash128, CanonMemo>,
    /// The closure types each type holds ([`closure_reprs`]), made once
    /// for the link: a nest of instances over `W[W[...]]` reads each
    /// level's set once, not once per instance that names it (#3342).
    reprs: Memo<Ty, Arc<[Ty]>, PartSets<Ty>>,
}

/// One link's unit keys.
pub(crate) struct Keys<'i, 'a> {
    bases: Bases<'i, 'a>,
    input: &'i Input<'a>,
    pub(crate) store: &'a dyn UnitStore,
    /// The run's and the link's program-wide part of every key.
    link: Hash128,
    /// Each instance's content, by id, made on first use; `None` for an
    /// instance whose body has no wire form, whose unit is not stored.
    contents: Vec<OnceLock<Option<Hash128>>>,
    /// Each instance's kept loans and crossed objects (`Facts::kept`,
    /// `Facts::crossed`), hashed, with the types the crossed steps name.
    loans: HashMap<InstId, (Hash128, Vec<Ty>)>,
    /// Each trait's hash of the types the program converts to a `*dyn`
    /// of it (`Facts::dyn_types`): an instance reads it only through the
    /// traits its body receives through, so a conversion of another trait
    /// leaves its unit's key as it was (#2618).
    dyn_lends: HashMap<DefId, Hash128>,
}

impl<'i, 'a> Bases<'i, 'a> {
    /// The bases of a link of `input`'s instances. Cost: one pass over
    /// the instances and distinct bodies.
    pub(crate) fn new(
        input: &'i Input<'a>,
        store: &'a dyn UnitStore,
        groups: &'i crate::emit::BodyGroups<'i>,
    ) -> Self {
        let roots = match &input.entry {
            Entry::Main { main, .. } | Entry::Scenario { main, .. } => {
                [*main].into_iter().collect()
            }
            Entry::Tests { case_items, .. } => case_items.clone(),
            Entry::Script { .. } | Entry::Inputs(_) | Entry::Fixture { .. } => {
                hd_base::HashSet::default()
            }
        };
        Bases {
            input,
            store,
            made: (0..input.collected.table.key.len())
                .map(|_| OnceLock::new())
                .collect(),
            groups,
            bodies: (0..groups.distinct.len())
                .map(|_| OnceLock::new())
                .collect(),
            roots,
            canons: Memo::new(hd_sched::map_width()),
            reprs: Memo::new(hd_sched::map_width()),
        }
    }

    /// The store the bases are made for.
    pub(crate) fn store(&self) -> &'a dyn UnitStore {
        self.store
    }

    /// Type `t`'s `canon` digest, from the link's memo.
    pub(crate) fn canon(&self, t: Ty) -> Hash128 {
        let (pool, env) = (self.input.pool, self.input.env);
        (self.canons).get(t, u64::from(t.0), |memo| {
            hd_mono::layout::canon(pool, &|d| env.path_hash(d), memo, t)
        })
    }

    /// The closure types `t` holds at any depth, from the link's memo.
    fn closures(&self, t: Ty) -> Arc<[Ty]> {
        let pool = self.input.pool;
        (self.reprs).get(t, u64::from(t.0), |sets| {
            let before = sets.made();
            let set = sets.of(pool, t, own_closure);
            crate::work::closure_type_visits(sets.made() - before);
            set
        })
    }

    /// The closure representations `tys` reach ([`closure_reprs`]).
    fn reprs(&self, tys: &[Ty]) -> Hash128 {
        closure_reprs(self.input.env, tys, &|t| self.canon(t), &|t| {
            self.closures(t)
        })
    }

    /// Instance `id`'s base: the body emission reads, without its node
    /// indices; its sub-body, default mask and lends; whether it is an
    /// entry root or the held item; its call targets; its slot facts; and
    /// the program's declarations its emission can read
    /// ([`UnitStore::decls`]): those its body, its type arguments and its
    /// call targets name, each by its fingerprint, as rustc keys a query
    /// on its inputs' fingerprints. So adding or changing a declaration no
    /// unit reaches re-emits none. Its loans are the unit content's
    /// ([`Keys::content`]), as the link decides them from the bases.
    /// Cost: one wire encoding of its body, on first use, and one probe
    /// per declaration it names.
    pub(crate) fn base(&self, id: InstId) -> Option<Hash128> {
        *self.made[id.idx()].get_or_init(|| {
            let input = self.input;
            let t = &input.collected.table;
            let env = input.env;
            let item = t.item[id.idx()];
            let mut h = StableHasher::new("emit-unit-base-v1");
            let (body, names) = match t.sub[id.idx()] {
                // It has no body but where collection built its call: its
                // code is one call of its target, which the calls below
                // hold, over what the item's declaration says.
                hd_mono::Sub::Adapter if (input.body)(id).is_none() => {
                    (StableHasher::new("emit-adapter").finish(), &[][..])
                }
                _ => self.body_hash(id)?,
            };
            // A generic owned form can name its arguments by position.
            // Keep their stable identities even when a caller reads this
            // base without the unit key. The declaration walk below also
            // includes the arguments independently of the body tables.
            h.hash(t.key[id.idx()]);
            h.hash(body);
            let mut defs = names.to_vec();
            defs.push(item);
            let mut tys = input.pool.list_items(t.args[id.idx()]).to_vec();
            h.str(&format!("{:?}", t.sub[id.idx()]));
            h.u64(hd_mono::defaults::promoted_mask(&t.defaults[id.idx()]));
            h.u64(t.lent(id));
            h.u8(u8::from(self.roots.contains(&item)));
            h.str(&format!("{:?}", input.entry.held(item)));
            let mut canon = |t: Ty| self.canon(t);
            let mut calls: Vec<_> = input.collected.calls[id.idx()].iter().collect();
            calls.sort_stable_by_key(|(at, _)| **at);
            h.len(calls.len());
            for (&at, target) in calls {
                h.u32(at);
                target_hash(&mut h, target, &mut canon, env);
                target_names(input.pool, target, &mut defs, &mut tys);
            }
            // The kept slots of each trait whose table layout its code
            // reads and the final digest of each table it builds
            // (`Collected::slot_facts`, #2415): a table keeps only the
            // slots some trait-value call names, so these depend on the
            // whole program's calls.
            h.hash(
                input
                    .collected
                    .slot_facts
                    .get(id.idx())
                    .copied()
                    .unwrap_or_default(),
            );
            h.hash(self.reprs(&tys));
            h.hash(self.store.decls(&defs, &tys)?);
            Some(h.finish())
        })
    }

    /// The hash of instance `id`'s body and the declarations it names,
    /// once per distinct body.
    pub(crate) fn body_hash(&self, id: InstId) -> Option<(Hash128, &[DefId])> {
        let at = self.groups.index(id)?;
        let (hash, names) = self
            .bodies
            .get(at)?
            .get_or_init(|| {
                // An instantiated body belongs to one argument list,
                // shared by its closure sub-bodies. A template can serve
                // unrelated lists, so its encoding stays standalone.
                let args = if self.groups.distinct[at].instance {
                    self.input.collected.table.args[id.idx()]
                } else {
                    hd_types::TyList::EMPTY
                };
                let (hash, names) = self.store.body_hash(id, args)?;
                Some((hash, names.into_boxed_slice()))
            })
            .as_ref()?;
        Some((*hash, names))
    }
}

impl<'i, 'a> Keys<'i, 'a> {
    /// The keys of a link whose prepared facts are `facts`, and whose
    /// units emit under the closed-world mutation `targets`
    /// (`cycle::mutation_targets`).
    /// Cost: one pass over the program-wide facts and the loan facts.
    pub(crate) fn new(
        bases: Bases<'i, 'a>,
        facts: &Facts,
        targets: Option<&hd_base::HashSet<Ty>>,
    ) -> Self {
        let (input, store) = (bases.input, bases.store);
        // No `..`: adding a link fact must audit its effect on stored units.
        let Facts {
            // ruled out: the target is in the toolchain key of every unit.
            target: _,
            track_origins,
            #[cfg(feature = "checked-report")]
            count_audit,
            #[cfg(feature = "checked-report")]
            allocation_kind_reporting,
            // ruled out: initializer order is used only by finish-time folding and helpers.
            init_insts: _,
            slot_consts,
            init_values,
            open_world,
            driven,
            blocking_driven,
            drive_only,
            // ruled out: the identical Input::ready set is hashed below.
            ready: _,
            runtime,
            // ruled out: Module::inst records keyed reads; numeric indices belong to this link.
            inst_of: _,
            // ruled out: derived from hashed current/callee bodies and types, read via Module::inst.
            indirect_params: _,
            addressed,
            objects,
            binding_slots,
            gates,
            // ruled out: only finish-time reachability/helpers select collector initializers.
            cycle_insts: _,
            // ruled out: only the finish-time ThreadStart helper selects runtime initializers.
            rt_insts: _,
            // ruled out: only Module::finish rewrites cold direct calls through the function table.
            cold_insts: _,
            // ruled out: only Module::inline_leaves reads it, after the finish memo.
            never_insts: _,
            threads,
            lent,
            kept,
            // ruled out: collect_loans projects these sites from the per-instance hashed kept triples.
            kept_sites: _,
            returned_loans,
            crossed,
            // ruled out: only `lent_dyn` reads it, for a body's `*dyn` receivers; each
            // instance's content hashes the lists of the traits its body receives
            // through (`Keys::dyn_lends`).
            dyn_types,
        } = facts;
        let mut memo = CanonMemo::default();
        let env = input.env;
        let canon = |memo: &mut CanonMemo, t: Ty| {
            hd_mono::layout::canon(input.pool, &|d| env.path_hash(d), memo, t)
        };
        let mut h = StableHasher::new("emit-unit-link-v1");
        h.hash(store.fingerprint());
        #[cfg(feature = "checked-report")]
        {
            h.u8(u8::from(*count_audit));
            h.u8(u8::from(*allocation_kind_reporting));
        }
        for flag in [*track_origins, *returned_loans, *open_world, *threads] {
            h.u8(u8::from(flag));
        }
        h.hash(gates.key());
        h.u8(input.features.bits());
        h.str(&format!("{:?} {:?}", runtime, input.float_ops));
        for set in [driven, blocking_driven, drive_only] {
            sorted(&mut h, set.iter().map(|&d| env.path_hash(d)));
        }
        let mut addressed: Vec<_> = addressed.iter().collect();
        addressed.sort_stable_by_key(|(k, _)| **k);
        h.len(addressed.len());
        for (k, a) in addressed {
            h.hash(*k);
            h.str(&format!("{a:?}"));
        }
        sorted(&mut h, objects.iter().copied());
        h.len(slot_consts.len());
        for (at, slots) in slot_consts {
            h.hash(*at);
            h.len(slots.len());
            for &(k, t, bits) in slots {
                h.hash(k);
                h.hash(canon(&mut memo, t));
                h.u64(bits);
            }
        }
        h.len(init_values.len());
        for (at, values) in init_values {
            h.hash(*at);
            h.len(values.len());
            for v in values {
                h.hash(v.binding);
                h.hash(canon(&mut memo, v.ty));
                h.len(v.words.len());
                for &w in &v.words {
                    h.u64(u64::from(w));
                }
                h.u8(u8::from(v.written) | u8::from(v.reruns) << 1);
            }
        }
        sorted(
            &mut h,
            binding_slots.iter().map(|(k, at)| {
                let at = u128::from(at.data.0) << 32 | u128::from(at.offset);
                pair(*k, Hash128(at))
            }),
        );
        sorted(
            &mut h,
            lent.iter()
                .map(|(&t, &excl)| pair(canon(&mut memo, t), Hash128(u128::from(excl)))),
        );
        h.u8(u8::from(targets.is_some()));
        if let Some(targets) = targets {
            sorted(&mut h, targets.iter().map(|&t| canon(&mut memo, t)));
        }
        sorted(&mut h, input.coinductive_flags.iter().copied());
        sorted(&mut h, input.ready.iter().copied());
        sorted(&mut h, input.ready_slots.iter().map(|&d| env.path_hash(d)));
        let link = h.finish();

        // Each trait's convertible types, hashed once.
        let dyn_lends = dyn_types
            .iter()
            .map(|(&d, tys)| {
                let mut k = StableHasher::new("dyn-types");
                k.hash(env.path_hash(d));
                for &t in tys {
                    k.hash(canon(&mut memo, t));
                }
                (d, k.finish())
            })
            .collect();

        // Each instance's loan rows, in a stable order.
        let mut rows: HashMap<InstId, (Vec<Hash128>, Vec<Ty>)> = HashMap::default();
        for &(id, site, step) in kept {
            let mut k = StableHasher::new("kept");
            k.u32(site);
            k.u32(step);
            rows.entry(id).or_default().0.push(k.finish());
        }
        for (&(id, at), crossed) in crossed {
            let mut k = StableHasher::new("crossed");
            k.u32(at);
            let row = rows.entry(id).or_default();
            match crossed.root {
                None => k.u8(0),
                Some(root) => {
                    place_root(&mut k, root, |t| canon(&mut memo, t), |d| env.path_hash(d));
                    if let hd_tir::ir::PlaceRoot::Global(_, t) = root {
                        row.1.push(t);
                    }
                }
            }
            k.len(crossed.steps.len());
            for &(step, t) in &crossed.steps {
                k.len(step);
                k.hash(canon(&mut memo, t));
                row.1.push(t);
            }
            row.0.push(k.finish());
        }
        let loans = rows
            .into_iter()
            .map(|(id, (mut rows, tys))| {
                rows.sort_stable();
                let mut k = StableHasher::new("loans");
                for &r in &rows {
                    k.hash(r);
                }
                (id, (k.finish(), tys))
            })
            .collect();
        Keys {
            contents: (0..input.collected.table.key.len())
                .map(|_| OnceLock::new())
                .collect(),
            bases,
            input,
            store,
            link,
            loans,
            dyn_lends,
        }
    }

    /// Instance `id`'s content: its base ([`Bases::base`]); its loan
    /// rows, with the declarations and closure representations of the
    /// types they name; and the conversions to each `*dyn` trait its body
    /// receives through.
    /// Cost: its base, on first use, and one pass over its body.
    pub(crate) fn content(&self, id: InstId) -> Option<Hash128> {
        *self.contents[id.idx()].get_or_init(|| {
            let input = self.input;
            let env = input.env;
            let mut h = StableHasher::new("emit-unit-content-v3");
            h.hash(self.bases.base(id)?);
            if let Some((loans, crossed)) = self.loans.get(&id) {
                h.hash(*loans);
                h.hash(self.bases.reprs(crossed));
                h.hash(self.store.decls(&[], crossed)?);
            } else {
                h.hash(Hash128::default());
            }
            // The conversions to each `*dyn` trait the body receives through.
            let mut traits: Vec<DefId> = Vec::new();
            if let Some(b) = (input.body)(id) {
                for v in 0..b.tags.len() {
                    if let Some(tr) = crate::emit::borrow::dyn_receiver(input.pool, env, b, v) {
                        traits.push(tr);
                    }
                }
            }
            traits.sort_stable_by_key(|&d| env.path_hash(d));
            traits.dedup();
            h.len(traits.len());
            for tr in traits {
                h.hash(env.path_hash(tr));
                h.hash(self.dyn_lends.get(&tr).copied().unwrap_or_default());
            }
            Some(h.finish())
        })
    }

    /// The content of the instance keyed `key`; for a key the link has
    /// no instance of, the zero hash, which no content hash is.
    fn content_of(&self, facts: &Facts, key: Hash128) -> Option<Hash128> {
        facts
            .instance(key)
            .map_or(Some(Hash128::default()), |id| self.content(id))
    }

    /// The key of instance `id`'s unit, `None` when it is not stored.
    pub(crate) fn key(&self, id: InstId) -> Option<Hash128> {
        let mut h = StableHasher::new("emit-unit-v1");
        h.hash(self.link);
        h.hash(self.input.collected.table.key[id.idx()]);
        h.hash(self.content(id)?);
        Some(h.finish())
    }

    /// The key of count shim `shim` (`Module::shim_key`) of type `t`: the
    /// link's program-wide part, the shim's shape, and `t` with the
    /// declarations it names. The shape alone does not name the body:
    /// types of one shape share the shim the first of them asks for, and
    /// its code is that type's (a sum's variant test reads its
    /// declaration). `None` when a declaration has no digest.
    pub(crate) fn shim_key(&self, shim: Hash128, t: Ty) -> Option<Hash128> {
        let mut h = StableHasher::new("emit-shim-v1");
        h.hash(self.link);
        h.hash(shim);
        h.hash(self.bases.canon(t));
        h.hash(self.store.decls(&[], &[t])?);
        Some(h.finish())
    }

    /// Reads `keys` of instance `own`'s emission, each once with its
    /// content now, sorted by key; `own` is in its key. `None` when one
    /// has no content: the unit is not stored.
    pub(crate) fn reads(
        &self,
        facts: &Facts,
        own: Hash128,
        mut keys: Vec<Hash128>,
    ) -> Option<Vec<(Hash128, Hash128)>> {
        keys.sort_stable();
        keys.dedup();
        keys.into_iter()
            .filter(|&k| k != own)
            .map(|k| Some((k, self.content_of(facts, k)?)))
            .collect()
    }

    /// Whether every read of a stored unit still finds the content it
    /// read.
    pub(crate) fn fresh(&self, facts: &Facts, reads: &[(Hash128, Hash128)]) -> bool {
        reads
            .iter()
            .all(|&(k, c)| self.content_of(facts, k) == Some(c))
    }
}

/// The representation of each closure type `tys` reach, nested ones and
/// those inside a representation included: its code and its captures, each
/// a value or the cell its owner shares (`LayoutEnv::closure_repr`). The
/// owner's body decides those, and neither the type's canon nor its
/// owner's declaration holds them, so two programs' closures of one owner,
/// sub-body and signature differ here alone.
/// Cost: one visit per distinct type for the whole link (`closures`
/// gives the closure types each type holds, from a [`PartSets`]), then
/// per call one step per closure reached and one canon pair per closure.
fn closure_reprs(
    env: &dyn hd_mono::ProgramEnv,
    tys: &[Ty],
    canon: &dyn Fn(Ty) -> Hash128,
    closures_of: &dyn Fn(Ty) -> Arc<[Ty]>,
) -> Hash128 {
    let mut closures: Vec<Ty> = Vec::new();
    for &t in tys {
        closures.extend_from_slice(&closures_of(t));
    }
    // A representation's captures may hold closures, its own included: a
    // walk over the closures, each once.
    let mut seen = hd_base::HashSet::default();
    let mut reprs = Vec::new();
    while let Some(c) = closures.pop() {
        if !seen.insert(c) {
            continue;
        }
        if let Some(repr) = env.closure_repr(c) {
            reprs.push(pair(canon(c), canon(repr)));
            closures.extend_from_slice(&closures_of(repr));
        }
    }
    let mut h = StableHasher::new("closure-reprs");
    sorted(&mut h, reprs.into_iter());
    h.finish()
}

/// `t` itself when a closure type, and its parts, for [`closure_reprs`].
fn own_closure(pool: &hd_types::InternPool, t: Ty, closures: &mut Vec<Ty>, parts: &mut Vec<Ty>) {
    if matches!(pool.get(t), hd_types::TyData::Closure { .. }) {
        closures.push(t);
    }
    pool.types().children(t, parts);
}

fn pair(a: Hash128, b: Hash128) -> Hash128 {
    let mut h = StableHasher::new("pair");
    h.hash(a);
    h.hash(b);
    h.finish()
}

/// `items`, sorted, into `h`.
fn sorted(h: &mut StableHasher, items: impl Iterator<Item = Hash128>) {
    let mut items: Vec<_> = items.collect();
    items.sort_stable();
    h.len(items.len());
    for k in items {
        h.hash(k);
    }
}

pub fn place_root(
    h: &mut StableHasher,
    root: hd_tir::ir::PlaceRoot,
    mut canon: impl FnMut(Ty) -> Hash128,
    path_hash: impl Fn(hd_base::DefId) -> Hash128,
) {
    use hd_tir::ir::PlaceRoot;
    match root {
        PlaceRoot::Local(l) => {
            h.u8(1);
            h.u32(l.raw());
        }
        PlaceRoot::Global(d, t) => {
            h.u8(2);
            h.hash(path_hash(d));
            h.hash(canon(t));
        }
        PlaceRoot::Value(r) => {
            h.u8(3);
            h.u32(r.0);
        }
        PlaceRoot::Ptr(r) => {
            h.u8(5);
            h.u32(r.0);
        }
    }
}

fn call_target_hash(
    h: &mut StableHasher,
    ct: &hd_mono::CallTarget,
    canon: &mut impl FnMut(Ty) -> Hash128,
    env: &dyn hd_mono::ProgramEnv,
) {
    h.hash(ct.key);
    h.hash(env.path_hash(ct.item));
    h.hash(canon(ct.ret));
    h.u64(ct.lends);
    match &ct.kind {
        hd_mono::TargetKind::Instance => h.u8(0),
        hd_mono::TargetKind::Intrinsic(name) => {
            h.u8(1);
            h.str(name);
        }
        hd_mono::TargetKind::Builtin { self_ty, op } => {
            h.u8(2);
            h.u8(op.map_or(u8::MAX, |op| op as u8));
            h.hash(canon(*self_ty));
        }
    }
}

/// The declarations call target `ct` names: its item, and the types of
/// its arguments and result, whose layouts a caller's code reads.
fn call_target_names(
    pool: &hd_types::InternPool,
    ct: &hd_mono::CallTarget,
    defs: &mut Vec<DefId>,
    tys: &mut Vec<Ty>,
) {
    defs.push(ct.item);
    tys.push(ct.ret);
    tys.extend_from_slice(pool.list_items(ct.args));
    if let hd_mono::TargetKind::Builtin { self_ty, .. } = &ct.kind {
        tys.push(*self_ty);
    }
}

/// [`call_target_names`] of each call a target makes.
fn target_names(
    pool: &hd_types::InternPool,
    target: &Target,
    defs: &mut Vec<DefId>,
    tys: &mut Vec<Ty>,
) {
    match target {
        Target::Call(ct)
        | Target::CrossingNumber { call: ct, .. }
        | Target::Default { call: ct, .. } => call_target_names(pool, ct, defs, tys),
        Target::ConstDefault(_)
        | Target::VTable(_)
        | Target::Dyn
        | Target::Closure(_)
        | Target::KnownClosure(_)
        | Target::Dead => {}
    }
}

/// A call target, by stable names: each type by its `canon` digest, each
/// item by its path hash. Arguments are in the callee's key.
fn target_hash(
    h: &mut StableHasher,
    target: &Target,
    canon: &mut impl FnMut(Ty) -> Hash128,
    env: &dyn hd_mono::ProgramEnv,
) {
    match target {
        Target::Call(ct) => {
            h.u8(0);
            call_target_hash(h, ct, canon, env);
        }
        Target::CrossingNumber { call, number } => {
            h.u8(1);
            call_target_hash(h, call, canon, env);
            h.u64(*number);
        }
        Target::Default {
            call,
            bracket,
            owned,
        } => {
            h.u8(2);
            call_target_hash(h, call, canon, env);
            h.u8(u8::from(*bracket) | u8::from(*owned) << 1);
        }
        Target::ConstDefault(bits) => {
            h.u8(3);
            h.u64(*bits);
        }
        Target::VTable(v) => {
            // A unit that makes a vtable is emitted in order, never
            // stored; its number keys it within the link.
            h.u8(4);
            h.len(v.0);
        }
        Target::Dyn => h.u8(5),
        Target::Closure(k) => {
            h.u8(6);
            h.hash(*k);
        }
        Target::KnownClosure(k) => {
            h.u8(7);
            h.hash(*k);
        }
        Target::Dead => h.u8(10),
    }
}
