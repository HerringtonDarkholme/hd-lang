//! The deep hashes of a program's declarations, which its stored bodies'
//! and units' keys hold (#2423, #3342, `crates/hd_wasm/DESIGN.md` §23.41):
//! a unit's emission reads the program's declarations its code names (a
//! callee's signature, a type's fields, an impl's head), so its key holds
//! those, each by its deep hash, not one hash of every declaration. Adding
//! a function no unit names then re-emits no unit.
//!
//! hd makes them (`selfhost/src/program/declared.hd`): a job per thread
//! reads the records of its share of the modules, and one more joins what
//! they give. This gives the jobs the modules' bytes and answers by path
//! hash. A key's part is then one probe per declaration it names.

use hd_base::sharded::Memo;
use hd_base::wire::Reader;
use hd_base::{
    DefId, Hash128, HashMap, NotImplemented, PathId, SliceSort as _, StableHasher, Stage,
    StageResult,
};
use hd_cache::EntryKind;
use hd_iface::Names;
use hd_types::part_sets::PartSets;
use hd_types::{InternPool, Ty, TyData};
use std::sync::Arc;

use super::{Env, ItemSource};

/// The deep hash of each of the program's non-std declarations.
#[derive(Default)]
pub(crate) struct Decls {
    /// By the declaration's path hash, which a stored owned form's recorded
    /// reads name ([`Decls::rows`]).
    deep: HashMap<Hash128, Hash128>,
    /// The type rows the fingerprints wrote, the graph's encoding work: none
    /// for hashes that an earlier build kept.
    pub(crate) rows: usize,
    /// Each type's declarations at any depth ([`TypeDefs`]), memoized for
    /// the run over every body's and unit's types.
    type_defs: TypeDefs,
}

/// Divides `sources` into at most `parts` runs of about as many bytes each.
fn divided<'s, 'i>(sources: &'s [(bool, &'i [u8])], parts: usize) -> Vec<&'s [(bool, &'i [u8])]> {
    let bytes = |s: &[(bool, &[u8])]| s.iter().map(|(_, items)| items.len()).sum::<usize>();
    let share = bytes(sources).div_ceil(parts.max(1));
    let mut left = sources;
    let mut out = Vec::new();
    while !left.is_empty() {
        let mut held = 0;
        let more = left.iter().take_while(|(_, items)| {
            let room = held < share;
            held += items.len();
            room
        });
        let (part, rest) = left.split_at(more.count().max(1));
        out.push(part);
        left = rest;
    }
    out
}

impl Env<'_> {
    /// The deep hashes of what `sources` declare, later ones replacing what
    /// earlier ones say but for an interface, which fills gaps.
    ///
    /// # Errors
    /// The stage failed, a compiler bug.
    pub(super) fn declared<'s>(
        &self,
        sources: impl Iterator<Item = &'s ItemSource>,
    ) -> StageResult<Decls> {
        let sources: Vec<(bool, &[u8])> = sources
            .filter_map(|source| {
                let replaces = matches!(source, ItemSource::Check(_));
                Some((replaces, source.items().stored()?))
            })
            .collect();
        if sources.is_empty() {
            return Ok(Decls::default());
        }
        let mut key = StableHasher::new("program-declarations-v1");
        key.len(sources.len());
        for (replaces, items) in &sources {
            key.u8(u8::from(*replaces));
            key.hash(hd_base::hash128(items));
        }
        // An edit in a body leaves what the modules declare.
        let owed = match self.run.lookup_owed(EntryKind::Decls, key.finish()) {
            Ok(sections) => {
                if let Some(kept) = sections.first().and_then(|made| Decls::read(made)) {
                    return Ok(kept);
                }
                None
            }
            Err(owed) => Some(owed),
        };
        let parts = divided(&sources, hd_sched::task_threads());
        let read = hd_sched::par_map(&parts, |part| self.fingerprints(part));
        let read = read.into_iter().collect::<StageResult<Vec<_>>>()?;
        let (rows, made) = self.deep_hashes(&read)?;
        if let Some(owed) = &owed {
            self.run.put(owed.kind, owed.key, &[&made]);
        }
        let made = Decls::read(&made).ok_or_else(|| {
            NotImplemented::bug(Stage::Collect, "the declarations' hashes do not read")
        })?;
        Ok(Decls { rows, ..made })
    }
}

impl Decls {
    /// Reads the hashes that the stage gives (`pkg.program.job`).
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        let deep = (0..r.count()).map(|_| (r.hash(), r.hash())).collect();
        (r.ok() && r.at_end()).then(|| Decls {
            deep,
            rows: 0,
            type_defs: TypeDefs::default(),
        })
    }

    /// The declarations among `paths`, stable path hashes that hold
    /// each one's ancestors already (a wire form's path table does), and
    /// those `tys` name with their ancestors, as [`Decls::of`] reads them:
    /// each one the program declares, by path hash and deep hash, in path
    /// order, the rows a stored owned form records of what its passes
    /// read (#3342). Cost: one probe per path named and per ancestor of a
    /// type's declaration.
    pub(crate) fn rows(
        &self,
        names: &Names<'_>,
        paths: impl IntoIterator<Item = Hash128>,
        tys: &[Ty],
    ) -> Vec<(Hash128, Hash128)> {
        let mut all: Vec<Hash128> = paths.into_iter().collect();
        self.ancestors(names, &[], tys, |path| all.push(path));
        all.sort_stable_by_key(|h| h.0);
        all.dedup();
        all.into_iter()
            .filter_map(|path| Some((path, self.deep_at(path)?)))
            .collect()
    }

    /// Whether each row [`Decls::rows`] gave still holds: the declaration
    /// at its path has the same deep hash. Cost: one probe per row.
    pub(crate) fn unchanged(&self, rows: impl IntoIterator<Item = (Hash128, Hash128)>) -> bool {
        rows.into_iter()
            .all(|(path, then)| self.deep_at(path) == Some(then))
    }

    /// The deep hash of the declaration at path hash `path`, when the
    /// program declares one.
    pub(crate) fn deep_at(&self, path: Hash128) -> Option<Hash128> {
        self.deep.get(&path).copied()
    }

    /// The hash of the declarations `defs` and `tys` name, with every
    /// ancestor of each (a method's impl, a variant's enum), by their deep
    /// hashes. Cost: one probe per path named and per ancestor.
    pub(crate) fn of(&self, names: &Names<'_>, defs: &[DefId], tys: &[Ty]) -> Hash128 {
        let mut deep = Vec::new();
        self.ancestors(names, defs, tys, |path| deep.extend(self.deep_at(path)));
        deep.sort_stable();
        deep.dedup();
        let mut h = StableHasher::new("unit-decls-v1");
        h.len(deep.len());
        for d in deep {
            h.hash(d);
        }
        h.finish()
    }

    /// Gives `each` the path hash of every declaration `defs` and `tys`
    /// name and of its ancestors, each once.
    fn ancestors(
        &self,
        names: &Names<'_>,
        defs: &[DefId],
        tys: &[Ty],
        mut each: impl FnMut(Hash128),
    ) {
        let mut seen = hd_base::HashSet::default();
        let of_types = self.type_defs.of(names.pool, tys);
        for d in defs.iter().copied().chain(of_types) {
            let mut p = PathId::from_raw(d.raw());
            while p.get().is_some() && seen.insert(p) {
                each(names.paths.hash(p));
                p = names.paths.parent(p);
            }
        }
    }
}

/// Each interned type's declarations at any depth: its own, its
/// arguments', an opaque result's function, an associated type and its
/// trait, a trait value's bindings. One [`PartSets`] for the run, so the
/// types of all the bodies and units of a program cost one visit per
/// distinct type, where a walk per body visited a type nested n deep n
/// times for each body that names it (#3342). rustc's `EncodeContext`
/// shares a type's encoding by its interned id within its output, as
/// this shares a type's declarations within a run.
/// Each type's set is kept in shards by type (`hd_base::sharded`), so
/// the link's threads read the sets made before without waiting on each
/// other; a type no thread asked about yet takes the whole memo's lock.
/// Cost: [`PartSets`], then per call a merge of the sets `tys` name.
struct TypeDefs(Memo<Ty, Arc<[DefId]>, PartSets<DefId>>);

impl Default for TypeDefs {
    fn default() -> Self {
        TypeDefs(Memo::new(hd_sched::map_width()))
    }
}

impl TypeDefs {
    /// The declarations `tys` name, at any depth, each once, by id.
    fn of(&self, pool: &InternPool, tys: &[Ty]) -> Vec<DefId> {
        let mut out = Vec::new();
        for &t in tys {
            let set = self.0.get(t, u64::from(t.0), |sets| {
                let before = sets.made();
                let set = sets.of(pool, t, own_defs);
                crate::work::type_def_visits(sets.made() - before);
                set
            });
            out.extend_from_slice(&set);
        }
        out.sort_stable_by_key(|d| d.raw());
        out.dedup();
        out
    }
}

/// `t`'s own declarations and its parts, for [`TypeDefs`].
fn own_defs(pool: &InternPool, t: Ty, defs: &mut Vec<DefId>, parts: &mut Vec<Ty>) {
    match pool.get(t) {
        TyData::Opaque { owner, .. } => defs.push(owner),
        TyData::Assoc { assoc, .. } => defs.push(assoc),
        TyData::TraitValue { bindings, .. } => defs.extend(bindings.iter().map(|b| b.0)),
        // `ty_parts` reaches each of these one's declarations.
        TyData::Adt(..)
        | TyData::Ref { .. }
        | TyData::Fn { .. }
        | TyData::Closure { .. }
        | TyData::Row(_)
        | TyData::Context(_)
        | TyData::Param(_)
        | TyData::Prim(_)
        | TyData::Never
        | TyData::Poison
        | TyData::Const(_)
        | TyData::Infer(_)
        | TyData::Canon(_) => {}
    }
    hd_iface::ty_parts(pool, t, defs, parts);
}
