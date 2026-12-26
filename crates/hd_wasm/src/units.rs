//! The keys of stored emitted units (#2423, `crates/hd_wasm/DESIGN.md`
//! §23.41): what a unit's emission reads, hashed, as Go's action ID
//! hashes a compile's inputs, and the reads it records, checked again on
//! reuse, as rustc's `try_mark_green` checks a work product's.
//!
//! A unit's emission is a function of [`Input`] and the link's
//! [`Facts`]. Its key holds the run (the store's fingerprint), the
//! link's program-wide facts, its instance and that instance's content;
//! the other instances it looks up by key ([`crate::module::Module::inst`])
//! are its reads. Collection hashes what it found of each
//! (`selfhost/src/mono/unit_facts.hd`). Cost per link: one content hash per
//! instance a unit keys or reads, each at most once, one hash per call
//! target, and one pass over the facts.

use std::sync::OnceLock;

use hd_base::sharded::Memo;
use hd_base::{DefId, Hash128, InstId, SliceSort as _, StableHasher};
use hd_mono::layout::CanonMemo;
use hd_types::Ty;

use crate::module::Facts;
use crate::{Entry, Input, UnitStore};

/// A body's hash and the declarations it names; `None` for a body with no
/// wire form.
type BodyNames = Option<(Hash128, Box<[DefId]>)>;

/// One link's unit keys.
pub(crate) struct Keys<'i, 'a> {
    input: &'i Input<'a>,
    pub(crate) store: &'a dyn UnitStore,
    /// The run's and the link's program-wide part of every key.
    link: Hash128,
    /// Each instance's content, by id, made on first use; `None` for an
    /// instance whose body has no wire form, whose unit is not stored.
    contents: Vec<OnceLock<Option<Hash128>>>,
    /// Of each call target, by row, what a caller's code reads of it that
    /// the instance's digest does not hold, made on first use: the
    /// declarations it names, and what it receives lent.
    targets: Vec<OnceLock<Option<Hash128>>>,
    /// Each instance's body, by number: the instances of one item's
    /// sub-bodies share their body, which is hashed once
    /// ([`Keys::body_hash`]), so n closures of one body hash it once, not
    /// n times.
    groups: &'i crate::emit::BodyGroups<'i>,
    /// Each distinct body's hash and the declarations it names, made on
    /// first use.
    bodies: Vec<OnceLock<BodyNames>>,
    /// The entry's roots and held item ([`Entry::root`], [`Entry::held`]).
    roots: hd_base::HashSet<DefId>,
    /// Each type's `canon` digest, for the link. In shards by type, so the
    /// link's threads look a digest up without waiting on each other.
    canons: Memo<Ty, Hash128, CanonMemo>,
}

impl<'i, 'a> Keys<'i, 'a> {
    /// The keys of a link of `input`'s instances, whose prepared facts are
    /// `facts`.
    /// Cost: one pass over the program-wide facts and the entry's roots.
    pub(crate) fn new(
        input: &'i Input<'a>,
        store: &'a dyn UnitStore,
        groups: &'i crate::emit::BodyGroups<'i>,
        facts: &Facts,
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
        let once = |n: usize| (0..n).map(|_| OnceLock::new()).collect();
        let mut keys = Keys {
            input,
            store,
            link: Hash128::default(),
            contents: once(input.collected.table.key.len()),
            targets: once(input.collected.targets.len()),
            groups,
            bodies: (0..groups.distinct.len())
                .map(|_| OnceLock::new())
                .collect(),
            roots,
            canons: Memo::new(hd_sched::map_width()),
        };
        keys.link = keys.link(facts);
        keys
    }

    /// Type `t`'s `canon` digest, from the link's memo.
    fn canon(&self, t: Ty) -> Hash128 {
        let (pool, env) = (self.input.pool, self.input.env);
        (self.canons).get(t, u64::from(t.0), |memo| {
            hd_mono::layout::canon(pool, &|d| env.path_hash(d), memo, t)
        })
    }

    /// The part of every key that the run and the whole link give.
    fn link(&self, facts: &Facts) -> Hash128 {
        let input = self.input;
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
            runtime,
            // ruled out: Module::inst records keyed reads; numeric indices belong to this link.
            inst_of: _,
            addressed,
            objects,
            binding_slots,
            gates,
            // ruled out: only finish-time reachability/helpers select collector initializers.
            cycle_insts: _,
            // ruled out: only the finish-time ThreadStart helper selects runtime initializers.
            rt_insts: _,
            // ruled out: only the linker, after it, rewrites cold direct calls through the function table.
            cold_insts: _,
            // ruled out: only the linker reads it, when it replaces calls.
            never_insts: _,
            threads,
        } = facts;
        let mut h = StableHasher::new("emit-unit-link-v2");
        h.hash(self.store.fingerprint());
        #[cfg(feature = "checked-report")]
        {
            h.u8(u8::from(*count_audit));
            h.u8(u8::from(*allocation_kind_reporting));
        }
        for flag in [*track_origins, *open_world, *threads] {
            h.u8(u8::from(flag));
        }
        h.hash(input.collected.link);
        h.hash(gates.key());
        h.u8(input.features.bits());
        h.str(&format!("{:?} {:?}", runtime, input.float_ops));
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
                h.hash(self.canon(t));
                h.u64(bits);
            }
        }
        h.len(init_values.len());
        for (at, values) in init_values {
            h.hash(*at);
            h.len(values.len());
            for v in values {
                h.hash(v.binding);
                h.hash(self.canon(v.ty));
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
        h.finish()
    }

    /// Instance `id`'s content: the body emission reads, without its node
    /// indices; what it receives lent; whether it is an entry root or the
    /// held item; what collection found of it ([`hd_mono::Unit::digest`]);
    /// and the program's declarations its emission can read
    /// ([`UnitStore::decls`]): those its body, its type arguments, its loans
    /// and its call targets name, each by its fingerprint, as rustc keys a
    /// query on its inputs' fingerprints. So adding or changing a declaration
    /// no unit reaches re-emits none.
    /// Cost: one wire encoding of its body, on first use, one probe per
    /// declaration it names, and one step per target.
    pub(crate) fn content(&self, id: InstId) -> Option<Hash128> {
        *self.contents[id.idx()].get_or_init(|| {
            let input = self.input;
            let t = &input.collected.table;
            let unit = &input.collected.units[id.idx()];
            let item = t.item[id.idx()];
            let mut h = StableHasher::new("emit-unit-content-v5");
            let (body, names) = match t.sub[id.idx()] {
                // It has no body but where collection built its call: its
                // code is one call of its target, which the digest below
                // holds, over what the item's declaration says.
                hd_mono::Sub::Adapter if (input.body)(id).is_none() => {
                    (StableHasher::new("emit-adapter").finish(), &[][..])
                }
                _ => self.body_hash(id)?,
            };
            h.hash(body);
            h.hash(unit.digest);
            h.u64(t.lent(id));
            h.u8(u8::from(self.roots.contains(&item)));
            h.str(&format!("{:?}", input.entry.held(item)));
            let mut defs = names.to_vec();
            defs.push(item);
            let mut tys = input.pool.list_items(t.args[id.idx()]).to_vec();
            tys.extend_from_slice(&unit.reached);
            h.hash(self.store.decls(&defs, &tys)?);
            // In the order of its instructions, which the digest holds.
            for &row in &unit.targets {
                h.hash(self.target(row)?);
            }
            Some(h.finish())
        })
    }

    /// What a caller's code reads of call target `row` beside what the
    /// instance's digest holds: its item's declaration, those of its
    /// arguments, result and receiver, whose layouts it reads, and what the
    /// callee receives lent.
    fn target(&self, row: u32) -> Option<Hash128> {
        *self.targets[row as usize].get_or_init(|| {
            let to = &self.input.collected.targets[row as usize];
            let mut tys = self.input.pool.list_items(to.args).to_vec();
            tys.push(to.ret);
            tys.extend(to.self_ty);
            let mut h = StableHasher::new("emit-unit-target");
            h.u64(to.lends);
            h.hash(self.store.decls(&[to.item], &tys)?);
            Some(h.finish())
        })
    }

    /// The hash of instance `id`'s body and the declarations it names,
    /// once per distinct body.
    fn body_hash(&self, id: InstId) -> Option<(Hash128, &[DefId])> {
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
        h.hash(self.canon(t));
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
