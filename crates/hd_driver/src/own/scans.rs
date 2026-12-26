//! What collection's scan of each instance asked for, kept beside the
//! instance's owned form (#3384), so that a rebuild makes the requests of an
//! unchanged instance again without its body (`selfhost/src/mono/trace.hd`
//! says what a scan asks for and which scans keep none).
//!
//! A scan reads its instance's owned form and what the declarations that
//! form reaches say. So an entry is keyed by the owned form's key and holds
//! what that form was made from ([`Scans::of`]): a form taken from the store
//! is proved unchanged with everything it reached, and then its scans are
//! too. A scan reads a few more bodies, the defaults of omitted arguments
//! and those that make the closures its types name; the entry holds each
//! one's owned hash.
//!
//! Precedent: rustc's `items_of_instance` is a query whose result its
//! dependency graph keeps, so a rebuild loads an unchanged instance's
//! mentioned items and never its MIR.
//!
//! Cost: linear in what the scans asked for.

use std::collections::BTreeMap;

use hd_base::stable::StableHasher;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, HashSet, InstId, PathId, SliceSort as _};
use hd_cache::EntryKind;
use hd_mono::layout::Sub;
use hd_mono::told::Trace;
use hd_tir::{Body, u32_of};
use hd_types::wire::{TableWriter, Tables, with_parts};
use hd_types::{Ty, TyData, TyList};

use super::super::{CacheSection, ProgramTables, Run, lock};
use super::{Node, hash_rows};

/// An instance's scans by sub-body, and the owned hash of each body they
/// read.
#[derive(Default)]
pub(crate) struct Kept {
    pub(crate) subs: HashMap<u32, Trace>,
    pub(crate) reads: Vec<(DefId, Hash128)>,
}

/// Where an instance's scans are kept, and those an earlier build kept.
pub(crate) struct Scans {
    key: Hash128,
    /// The digest of what its owned form is and was made from.
    of: Hash128,
    pub(crate) kept: Option<Kept>,
    /// Whether the compiler writes the instance's body ([`Run::keep_written_scans`]).
    written: bool,
}

impl Run<'_> {
    /// Where the scans of the instance whose owned form has the store key
    /// `owned` and the sections `form` are kept: itself or its hash, and what
    /// it was made from.
    pub(super) fn scans_at(owned: Hash128, form: [&[u8]; 2]) -> Scans {
        let mut key = StableHasher::new("scans-v4");
        key.hash(owned);
        let mut of = StableHasher::new("scans-of-v1");
        for section in form {
            of.len(section.len());
            of.bytes(section);
        }
        Scans {
            key: key.finish(),
            of: of.finish(),
            kept: None,
            written: false,
        }
    }

    /// [`Run::scans_at`] with what the store holds there.
    pub(super) fn stored_scans(&self, owned: Hash128, form: [&[u8]; 2]) -> Scans {
        let mut scans = Self::scans_at(owned, form);
        let sections = self.fetch(EntryKind::Scans, scans.key);
        scans.kept = sections.and_then(|sections| self.read_scans(&sections, scans.of));
        scans
    }

    /// Where the scans of `n`, whose body the compiler writes, are kept,
    /// with what the store holds there: `form` is the entry of its owned
    /// form `body`. A body made for no type (a function reference's call) is
    /// another than its item's, whose scans have that name, so none of its
    /// own are kept.
    pub(super) fn keep_written_scans(
        &self,
        p: &ProgramTables,
        n: Node,
        owned: Hash128,
        form: [&[u8]; 2],
        body: &Body,
    ) {
        if n.1 != TyList::EMPTY && !self.hides(body) {
            let mut scans = self.stored_scans(owned, form);
            scans.written = true;
            lock(&p.scans).insert(n, scans.into());
        }
    }

    fn read_scans(&self, sections: &[CacheSection], of: Hash128) -> Option<Kept> {
        let [then, reads, subs] = sections else {
            return None;
        };
        if **then != of.0.to_le_bytes() {
            return None;
        }
        let r = &mut Reader::new(subs);
        let t = Tables::read(r, &self.pool, &self.paths, &self.syms)?;
        let mut kept = Kept::default();
        for (_, hash) in hash_rows(reads)? {
            kept.reads.push((t.def(r.u32())?, hash));
        }
        for _ in 0..r.count() {
            let sub = r.u32();
            kept.subs.insert(sub, Trace::read(r, &t)?);
        }
        (r.ok() && r.at_end()).then_some(kept)
    }

    /// Stores each of `traces` beside its instance's owned form, with those
    /// an earlier build kept of the instance's other sub-bodies.
    pub(crate) fn keep_scans(
        &self,
        p: &ProgramTables,
        table: &hd_mono::layout::InstanceTable,
        traces: Vec<(InstId, Trace)>,
    ) {
        let mut nodes: HashMap<Node, Vec<(u32, Trace)>> = HashMap::default();
        for (id, trace) in traces {
            let k = id.raw() as usize;
            if let Sub::Body(sub) = table.sub[k] {
                let node = (table.item[k], table.args[k]);
                nodes.entry(node).or_default().push((u32::from(sub), trace));
            }
        }
        let nodes: Vec<_> = nodes.into_iter().collect();
        hd_sched::par_map(&nodes, |(n, traces)| self.store_scans(p, *n, traces));
    }

    /// `None` where instance `n`'s are not stored.
    fn store_scans(&self, p: &ProgramTables, n: Node, traces: &[(u32, Trace)]) -> Option<()> {
        let scans = lock(&p.scans).get(&n).cloned()?;
        let kept = scans.kept.as_ref().map(|kept| &kept.subs);
        let mut subs: BTreeMap<u32, &Trace> =
            kept.into_iter().flatten().map(|(k, t)| (*k, t)).collect();
        for (sub, now) in traces {
            if let Some(had) = subs.insert(*sub, now)
                && !had.asks_as(now)
                && self.verifies_cache_hits()
                && self.unread(p, scans.kept.as_ref()?)
            {
                self.stale(p, "scan", n);
            }
        }
        if !scans.written && self.reads_hidden(p, n) {
            return None;
        }
        let mut t = TableWriter::new(&self.pool, &self.paths, &self.syms);
        let mut w = Writer::default();
        w.u32(u32_of(subs.len()));
        for (sub, trace) in &subs {
            w.u32(*sub);
            trace.write(&mut t, &mut w)?;
        }
        let mut read: Vec<DefId> = subs.values().flat_map(|t| &t.reads).copied().collect();
        for ty in t.made_types() {
            // Its run-time tuple is what its maker captures.
            if let TyData::Closure { item, args, .. } = self.pool.get(*ty)
                && args == TyList::EMPTY
            {
                read.push(item);
            }
        }
        let mut reads = Vec::new();
        for def in read {
            // The toolchain's hash covers std's, and the owned form's own.
            if def != n.0 && !self.is_std_def(def) {
                let path = self.paths.hash(PathId::from_raw(def.raw()));
                reads.push((path, def, self.body_of(p, def)?.1));
            }
        }
        reads.sort_stable_by_key(|(path, ..)| path.0);
        reads.dedup_by_key(|(path, ..)| *path);
        let mut head = Writer::default();
        let mut rows = Vec::with_capacity(reads.len() * 32);
        for (path, def, hash) in reads {
            head.u32(t.def(def));
            rows.extend_from_slice(&path.0.to_le_bytes());
            rows.extend_from_slice(&hash.0.to_le_bytes());
        }
        let mut out = Writer::default();
        t.write(&mut out);
        out.bytes.extend_from_slice(&head.bytes);
        out.bytes.extend_from_slice(&w.bytes);
        let of = scans.of.0.to_le_bytes();
        self.put(EntryKind::Scans, scans.key, &[&of, &rows, &out.bytes]);
        Some(())
    }

    /// Whether each body that the scans of `kept` read is as it was.
    pub(crate) fn unread(&self, p: &ProgramTables, kept: &Kept) -> bool {
        let same = |&(def, then)| self.body_of(p, def).is_some_and(|(_, now)| *now == then);
        kept.reads.iter().all(same)
    }

    /// [`Run::hides`] of instance `n`'s body.
    fn reads_hidden(&self, p: &ProgramTables, n: Node) -> bool {
        let instance;
        let body = if n.1 == TyList::EMPTY {
            self.lazy_body(p, n.0)
                .and_then(|lazy| lazy.owned.get()?.as_ref().ok())
                .map(|(body, _)| body)
        } else {
            instance = lock(&self.instances)
                .get(&n)
                .cloned()
                .and_then(|made| made.ok().flatten());
            instance.as_deref()
        };
        body.is_none_or(|body| self.hides(body))
    }

    /// Whether a value of `body` has a type that a function outside std
    /// hides (`types.opaque`): that function's body, which no declaration
    /// holds, says what it is.
    fn hides(&self, body: &Body) -> bool {
        let mut types: Vec<Ty> = body.values().to_vec();
        let mut seen = HashSet::default();
        while let Some(t) = types.pop() {
            if !self.pool.has_opaque(t) || !seen.insert(t) {
                continue;
            }
            if let TyData::Opaque { owner, .. } = self.pool.get(t)
                && !self.is_std_def(owner)
            {
                return true;
            }
            types.extend(with_parts(&self.pool, t).into_iter().skip(1));
        }
        false
    }
}
