//! Each instance's loan facts kept from one link to the next (#3342):
//! what `hd_tir::own::pointer::decide` derives of an instance on its own
//! ([`InstanceFacts`]), reused while its key and every program-wide answer
//! it read are unchanged, as a stored unit is (#2423, `units`).
//!
//! An instance's key holds the link's settings, its instance key and its
//! unit base ([`Bases::base`]): its body, sub-body, call targets and the
//! declarations those name, which its layouts read. Its entry records the
//! program-wide answers the derivation read through the context, each
//! with its answer then, as rustc's `try_mark_green` checks a query's
//! dependencies and as an owned form records the bodies its passes read
//! (`owned_from`): whether each top-level binding a place roots at is an
//! object, the payload types of each trait it receives through, and what
//! each callee's key resolves to, its sub-body and parameters. So an edit
//! re-derives the instances it reaches: those whose own input or one of
//! whose answers changed, not their callers.
//!
//! The entries of one program's link lie in one store entry, a pack, as
//! the object cache's do (`module::objects`) and as rustc's on-disk query
//! cache keeps a session's results in one file indexed by key: a lookup
//! is a probe of that index. The pack's types are one `hd_types::wire`
//! table, written by the store; an entry names its own types by local
//! number, then maps them to the table's, so a reused entry's bytes are
//! copied as they were. A build that verifies its hits
//! ([`UnitStore::verify`]) derives every instance again and fails the
//! link where a stored entry differs, as rustc's
//! `-Z incremental-verify-ich` does.
//!
//! Cost per link: one key per instance, its base being the unit key's
//! (made once and shared); a probe per instance; per reused entry, its
//! size to check and decode, each answer by a table probe (a callee's
//! answer is made once per callee); the pack read once and written once,
//! O(its size), and not written when every entry is reused.

use std::cell::RefCell;
use std::sync::{Mutex, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_base::{
    DefId, Hash128, HashMap, InstId, NotImplemented, SliceSort as _, StableHasher, Stage,
    StageResult,
};
use hd_mono::Sub;
use hd_tir::ir::PlaceRoot;
use hd_tir::own::pointer::{Access, Crossed, InstanceFacts};
use hd_types::Ty;

use crate::module;
use crate::units::Bases;
use crate::work::{LoanRead, forgets_loan};
use crate::{Input, UnitStore};

/// The version of the pack's and the entries' form: a pack of another is
/// empty.
const VERSION: u32 = 1;

/// The program-wide answers one derivation read, as the context gave
/// them ([`record`]).
#[derive(Default)]
pub(super) struct Reads {
    callees: Vec<Hash128>,
    objects: Vec<(Hash128, bool)>,
    traits: Vec<DefId>,
}

thread_local! {
    /// The reads of the derivation running on this thread.
    static READS: RefCell<Option<Reads>> = const { RefCell::new(None) };
}

/// Records, for the derivation running on this thread, the lookup of a
/// callee by key.
pub(super) fn read_callee(key: Hash128) {
    READS.with_borrow_mut(|r| {
        if let Some(r) = r {
            r.callees.push(key);
        }
    });
}

/// Records whether the binding at path `path` is an object.
pub(super) fn read_object(path: Hash128, object: bool) {
    READS.with_borrow_mut(|r| {
        if let Some(r) = r {
            r.objects.push((path, object));
        }
    });
}

/// Records a trait the instance receives through, whose payload types
/// its derivation reads.
pub(super) fn read_trait(tr: DefId) {
    READS.with_borrow_mut(|r| {
        if let Some(r) = r {
            r.traits.push(tr);
        }
    });
}

/// Runs `f`, recording the answers it reads through the context.
fn record<R>(f: impl FnOnce() -> R) -> (R, Reads) {
    let outer = READS.replace(Some(Reads::default()));
    let out = f();
    let reads = READS.replace(outer).unwrap_or_default();
    (out, reads)
}

/// The pack the last link of the program left: its bytes, its types, and
/// where each entry lies in the bytes, by key.
#[derive(Default)]
struct Pack {
    bytes: Vec<u8>,
    tys: Vec<Ty>,
    at: HashMap<Hash128, (usize, usize)>,
}

impl Pack {
    /// The pack in `bytes` naming `tys`; empty when it is of another
    /// version or torn.
    fn read(bytes: Vec<u8>, tys: Vec<Ty>) -> Self {
        let mut r = Reader::new(&bytes);
        if r.u32() != VERSION {
            return Self::default();
        }
        let n = r.count();
        let mut index = Vec::with_capacity(n);
        for _ in 0..n {
            index.push((r.hash(), r.u32() as usize, r.u32() as usize));
        }
        let start = r.pos();
        let ends = index.iter().all(|&(_, from, len)| {
            start
                .checked_add(from)
                .and_then(|at| at.checked_add(len))
                .is_some_and(|end| end <= bytes.len())
        });
        if !r.ok() || !ends {
            return Self::default();
        }
        let at = (index.into_iter())
            .map(|(key, from, len)| (key, (start + from, len)))
            .collect();
        Self { bytes, tys, at }
    }
}

/// What the link did with one instance's facts.
enum Slot {
    /// Not stored: its key has no base, or its facts name what no entry
    /// can.
    Unstored,
    /// Taken from the pack: where its entry's body lies there, and the
    /// types it names.
    Reused {
        key: Hash128,
        from: usize,
        len: usize,
        tys: Vec<Ty>,
    },
    /// Derived: its entry's body and the types it names.
    Derived {
        key: Hash128,
        body: Vec<u8>,
        tys: Vec<Ty>,
    },
}

/// One link's loan facts store.
pub(super) struct Store<'s, 'i, 'a> {
    input: &'s Input<'a>,
    module: &'s module::Facts,
    bases: &'s Bases<'i, 'a>,
    units: &'a dyn UnitStore,
    /// The link's settings that every derivation reads.
    link: Hash128,
    pack_key: Hash128,
    pack: Pack,
    verify: bool,
    /// What each instance's callers read of it, by id, made on first use
    /// ([`Store::callee`]).
    callees: Vec<OnceLock<Hash128>>,
    /// Each trait's payload types, hashed, by the trait's path hash.
    traits: OnceLock<HashMap<Hash128, Hash128>>,
    slots: Vec<OnceLock<Slot>>,
    /// The first instance whose stored facts differ from its facts
    /// derived again.
    stale: Mutex<Option<String>>,
}

impl<'s, 'i, 'a> Store<'s, 'i, 'a> {
    /// The store of a link of `input`, whose module facts are `module`,
    /// over the bases `bases`: the program's pack read.
    pub(super) fn new(
        input: &'s Input<'a>,
        module: &'s module::Facts,
        bases: &'s Bases<'i, 'a>,
    ) -> Self {
        let store = bases.store();
        let mut h = StableHasher::new("loan-facts-link-v1");
        h.u32(VERSION);
        h.hash(store.fingerprint());
        h.hash(input.gates.key());
        h.u8(input.features.bits());
        h.str(&format!("{:?} {:?}", input.runtime, input.float_ops));
        h.u8(u8::from(input.collected.threads));
        let link = h.finish();
        let mut k = StableHasher::new("loan-facts-pack");
        k.u32(VERSION);
        k.hash(store.program());
        k.hash(store.fingerprint());
        let pack_key = k.finish();
        let pack = store
            .loan_pack(pack_key)
            .map_or_else(Pack::default, |(bytes, tys)| Pack::read(bytes, tys));
        let n = input.collected.table.key.len();
        Store {
            input,
            module,
            bases,
            units: store,
            link,
            pack_key,
            pack,
            verify: store.verify(),
            callees: (0..n).map(|_| OnceLock::new()).collect(),
            traits: OnceLock::new(),
            slots: (0..n).map(|_| OnceLock::new()).collect(),
            stale: Mutex::new(None),
        }
    }

    /// Instance `id`'s key; `None` when its unit has no base.
    fn key(&self, id: InstId) -> Option<Hash128> {
        let base = self.bases.base(id)?;
        let mut h = StableHasher::new("loan-facts-v1");
        h.hash(self.link);
        h.hash(self.input.collected.table.key[id.idx()]);
        if !forgets_loan(LoanRead::Instance) {
            h.hash(base);
        }
        Some(h.finish())
    }

    /// What a caller's derivation reads of the instance keyed `key`:
    /// whether the link has it, its sub-body, and the parameter types of
    /// its own body (`emit::params_of`). The zero hash when it has none.
    fn callee(&self, key: Hash128) -> Hash128 {
        let Some(id) = self.module.instance(key) else {
            return Hash128::default();
        };
        *self.callees[id.idx()].get_or_init(|| {
            let t = &self.input.collected.table;
            let mut h = StableHasher::new("loan-callee");
            h.str(&format!("{:?}", t.sub[id.idx()]));
            if t.sub[id.idx()] == Sub::Body(0)
                && let Some(b) = (self.input.body)(id)
            {
                for l in crate::emit::param_local_ids(b) {
                    h.hash(self.bases.canon(b.local_ty[l.idx()]));
                }
            }
            h.finish()
        })
    }

    /// The payload types of the trait at path `path`, hashed; the zero
    /// hash for a trait no conversion reaches.
    fn trait_types(&self, types: &HashMap<DefId, Vec<Ty>>, path: Hash128) -> Hash128 {
        let traits = self.traits.get_or_init(|| {
            let env = self.input.env;
            types
                .iter()
                .map(|(&d, tys)| {
                    let mut h = StableHasher::new("loan-dyn-types");
                    h.len(tys.len());
                    for &t in tys {
                        h.hash(self.bases.canon(t));
                    }
                    (env.path_hash(d), h.finish())
                })
                .collect()
        });
        traits.get(&path).copied().unwrap_or_default()
    }

    /// Instance `id`'s facts: its stored entry's while their key and
    /// reads are unchanged, else `derive`'s, recorded for the next link.
    /// A build that verifies its hits derives each and compares.
    pub(super) fn facts(
        &self,
        id: InstId,
        types: &HashMap<DefId, Vec<Ty>>,
        derive: &dyn Fn() -> InstanceFacts,
    ) -> InstanceFacts {
        let Some(key) = self.key(id) else {
            let _ = self.slots[id.idx()].set(Slot::Unstored);
            return derive();
        };
        let stored =
            (self.pack.at.get(&key)).and_then(|&(from, len)| self.read(id, types, from, len));
        if !self.verify
            && let Some((facts, from, len, tys)) = stored
        {
            let _ = self.slots[id.idx()].set(Slot::Reused {
                key,
                from,
                len,
                tys,
            });
            return facts;
        }
        let (facts, reads) = record(derive);
        if let Some((old, ..)) = &stored
            && *old != facts
        {
            let mut stale = (self.stale.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
            stale.get_or_insert_with(|| {
                (self.input.path)(self.input.collected.table.item[id.idx()])
            });
        }
        let slot = match self.write(id, types, reads, &facts) {
            Some((body, tys)) => Slot::Derived { key, body, tys },
            None => Slot::Unstored,
        };
        let _ = self.slots[id.idx()].set(slot);
        facts
    }

    /// The facts of the entry whose body and types lie at `from`, `len`
    /// in the pack, with its body's place and its types, when every read
    /// it records still has its answer.
    fn read(
        &self,
        id: InstId,
        types: &HashMap<DefId, Vec<Ty>>,
        from: usize,
        len: usize,
    ) -> Option<(InstanceFacts, usize, usize, Vec<Ty>)> {
        let entry = self.pack.bytes.get(from..from + len)?;
        let mut r = Reader::new(entry);
        let n = r.count();
        let tys = (0..n)
            .map(|_| self.pack.tys.get(r.u32() as usize).copied())
            .collect::<Option<Vec<Ty>>>()?;
        let body_at = r.pos();
        for _ in 0..r.count() {
            let (key, then) = (r.hash(), r.hash());
            if self.callee(key) != then {
                return None;
            }
        }
        for _ in 0..r.count() {
            let (path, then) = (r.hash(), r.u8() != 0);
            if self.module.objects.contains(&path) != then {
                return None;
            }
        }
        for _ in 0..r.count() {
            let (path, then) = (r.hash(), r.hash());
            if self.trait_types(types, path) != then {
                return None;
            }
        }
        let facts = self.decode(id, &mut r, &tys)?;
        (r.ok() && r.at_end()).then_some((facts, from + body_at, len - body_at, tys))
    }

    /// An entry's facts, its types numbered by `tys`.
    fn decode(&self, id: InstId, r: &mut Reader<'_>, tys: &[Ty]) -> Option<InstanceFacts> {
        let ty = |r: &mut Reader<'_>| tys.get(r.u32() as usize).copied();
        let borrows = r.u8() != 0;
        let pointers = (0..r.count()).map(|_| r.u32() as usize).collect();
        let n = r.count();
        let mut accesses = Vec::with_capacity(n);
        for _ in 0..n {
            let at = r.u32();
            let any = r.u8() != 0;
            let mut acc = Access {
                any,
                ..Access::default()
            };
            for (seen, owned) in [
                (&mut acc.w, &mut acc.owned_w),
                (&mut acc.r, &mut acc.owned_r),
            ] {
                let k = r.count();
                seen.reserve(k);
                owned.reserve(k);
                for _ in 0..k {
                    seen.push(ty(r)?);
                    owned.push(r.u32());
                }
            }
            for _ in 0..r.count() {
                acc.callees.push(self.module.instance(r.hash())?);
            }
            acc.crossed = Crossed {
                root: match r.u8() {
                    0 => None,
                    1 => Some(PlaceRoot::Local(hd_base::LocalId::from_raw(r.u32()))),
                    _ => {
                        let names = self.bases.body_hash(id)?.1;
                        let def = *names.get(r.u32() as usize)?;
                        Some(PlaceRoot::Global(def, ty(r)?))
                    }
                },
                steps: (0..r.count())
                    .map(|_| Some((r.u32() as usize, ty(r)?)))
                    .collect::<Option<_>>()?,
            };
            accesses.push((at, acc));
        }
        Some(InstanceFacts {
            pointers,
            accesses,
            borrows,
        })
    }

    /// The body of instance `id`'s entry, its reads `reads` then its
    /// facts, and the types it names; `None` when its facts name a
    /// binding its body does not, or a read has no answer.
    fn write(
        &self,
        id: InstId,
        types: &HashMap<DefId, Vec<Ty>>,
        mut reads: Reads,
        facts: &InstanceFacts,
    ) -> Option<(Vec<u8>, Vec<Ty>)> {
        let env = self.input.env;
        let mut w = Writer::default();
        let mut local = Types::default();
        reads.callees.sort_stable();
        reads.callees.dedup();
        if forgets_loan(LoanRead::Callees) {
            reads.callees.clear();
        }
        w.len_of(&reads.callees);
        for &key in &reads.callees {
            w.hash(key);
            w.hash(self.callee(key));
        }
        reads.objects.sort_stable_by_key(|&(path, _)| path);
        reads.objects.dedup();
        if forgets_loan(LoanRead::Objects) {
            reads.objects.clear();
        }
        w.len_of(&reads.objects);
        for &(path, object) in &reads.objects {
            w.hash(path);
            w.u8(u8::from(object));
        }
        let mut traits: Vec<Hash128> = reads.traits.iter().map(|&d| env.path_hash(d)).collect();
        traits.sort_stable();
        traits.dedup();
        if forgets_loan(LoanRead::DynTypes) {
            traits.clear();
        }
        w.len_of(&traits);
        for &path in &traits {
            w.hash(path);
            w.hash(self.trait_types(types, path));
        }
        w.u8(u8::from(facts.borrows));
        w.len_of(&facts.pointers);
        for &l in &facts.pointers {
            w.u32(u32::try_from(l).ok()?);
        }
        let keys = &self.input.collected.table.key;
        // Each declaration the body names, by its number there, made at
        // the first binding a crossing roots at: one pass over the names.
        let mut numbers: Option<HashMap<DefId, u32>> = None;
        w.len_of(&facts.accesses);
        for (at, acc) in &facts.accesses {
            w.u32(*at);
            w.u8(u8::from(acc.any));
            for (seen, owned) in [(&acc.w, &acc.owned_w), (&acc.r, &acc.owned_r)] {
                w.len_of(seen);
                for (k, &t) in seen.iter().enumerate() {
                    w.u32(local.ty(t));
                    w.u32(owned.get(k).copied().unwrap_or(0));
                }
            }
            w.len_of(&acc.callees);
            for c in &acc.callees {
                w.hash(keys[c.idx()]);
            }
            match acc.crossed.root {
                None => w.u8(0),
                Some(PlaceRoot::Local(l)) => {
                    w.u8(1);
                    w.u32(l.raw());
                }
                Some(PlaceRoot::Global(def, t)) => {
                    if numbers.is_none() {
                        let names = self.bases.body_hash(id)?.1;
                        numbers = Some(
                            (names.iter().enumerate())
                                .filter_map(|(k, &d)| Some((d, u32::try_from(k).ok()?)))
                                .collect(),
                        );
                    }
                    let k = *numbers.as_ref()?.get(&def)?;
                    w.u8(2);
                    w.u32(k);
                    w.u32(local.ty(t));
                }
                Some(PlaceRoot::Value(_) | PlaceRoot::Ptr(_)) => return None,
            }
            w.len_of(&acc.crossed.steps);
            for &(step, t) in &acc.crossed.steps {
                w.u32(u32::try_from(step).ok()?);
                w.u32(local.ty(t));
            }
        }
        Some((w.bytes, local.tys))
    }

    /// Writes the program's pack again with each instance's entry, a
    /// reused one's body as it was, unless every entry is the pack's
    /// already; then reports what the link derived and reused. In a build
    /// that verifies its hits, a stored entry that differs from its facts
    /// derived again fails the link.
    pub(super) fn finish(self) -> StageResult<()> {
        let input = self.input;
        let mut derived = Vec::new();
        // Each stored entry's key, types and body, in instance order.
        let mut rows: Vec<(Hash128, &[Ty], &[u8])> = Vec::new();
        for &id in input.order {
            let Some(slot) = self.slots[id.idx()].get() else {
                continue;
            };
            if !matches!(slot, Slot::Reused { .. }) {
                derived.push((input.path)(input.collected.table.item[id.idx()]));
            }
            match slot {
                Slot::Unstored => {}
                Slot::Reused {
                    key,
                    from,
                    len,
                    tys,
                } => rows.push((*key, tys, &self.pack.bytes[*from..*from + *len])),
                Slot::Derived { key, body, tys } => rows.push((*key, tys, body)),
            }
        }
        let stale = (self.stale.into_inner()).unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(item) = stale {
            return Err(NotImplemented::bug(
                Stage::Link,
                format!(
                    "the stored loan facts of {item} differ from its facts derived again: their \
                     key or reads leave out an input the derivation reads"
                ),
            ));
        }
        let reused = (self.slots.iter())
            .filter(|s| matches!(s.get(), Some(Slot::Reused { .. })))
            .count();
        // The same entries as the pack holds: nothing to write.
        let same = reused == rows.len() && rows.len() == self.pack.at.len();
        if !same && !rows.is_empty() {
            // One write of each entry, at its place: the index first,
            // each entry's offset from the sizes before it.
            let size = |tys: &[Ty], body: &[u8]| 4 + 4 * tys.len() + body.len();
            let total: usize = rows
                .iter()
                .map(|&(_, tys, body)| 24 + size(tys, body))
                .sum();
            let mut w = Writer {
                bytes: Vec::with_capacity(8 + total),
            };
            w.u32(VERSION);
            w.len_of(&rows);
            let mut at = 0;
            for &(key, tys, body) in &rows {
                w.hash(key);
                w.u32(offset(at));
                w.u32(offset(size(tys, body)));
                at += size(tys, body);
            }
            let mut table = Types::default();
            for &(_, tys, body) in &rows {
                w.len_of(tys);
                for &t in tys {
                    w.u32(table.ty(t));
                }
                w.bytes.extend_from_slice(body);
            }
            self.units
                .put_loan_pack(self.pack_key, &w.bytes, &table.tys);
        }
        drop(hd_base::trace::span("phase", || {
            format!(
                "link: loan facts derived {}, reused {reused}",
                derived.len()
            )
        }));
        self.units.report_loans(derived, reused);
        Ok(())
    }
}

fn offset(n: usize) -> u32 {
    // ruled out: the store keeps no entry of 4 GiB.
    u32::try_from(n).expect("pack offset")
}

/// Types numbered in first-use order.
#[derive(Default)]
struct Types {
    at: HashMap<Ty, u32>,
    tys: Vec<Ty>,
}

impl Types {
    fn ty(&mut self, t: Ty) -> u32 {
        let next = offset(self.tys.len());
        *self.at.entry(t).or_insert_with(|| {
            self.tys.push(t);
            next
        })
    }
}
