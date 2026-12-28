//! The deep hashes of a program's declarations, which its stored bodies'
//! and units' keys hold (#2423, #3342, `docs/compiler/wasm.md` §23.41):
//! a unit's emission reads the program's declarations its code names (a
//! callee's signature, a type's fields, an impl's head), so its key holds
//! those, each by its deep hash, not one hash of every declaration. Adding
//! a function no unit names then re-emits no unit.
//!
//! hd makes them (`selfhost/src/program/declared.hd`): a job per thread
//! reads the records of its share of the modules, and one more joins what
//! they give. This gives the jobs the modules' bytes and answers by path
//! hash. A key's part is then one probe per declaration it names.

use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap, NotImplemented, SliceSort as _, StableHasher, Stage, StageResult};
use hd_cache::EntryKind;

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
            .map(|source| {
                let replaces = matches!(source, ItemSource::Check(_));
                (replaces, source.items().stored())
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
        let parts = divided(&sources, crate::sched::task_threads());
        let read = crate::sched::par_map(&parts, |part| self.fingerprints(part));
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
        (r.ok() && r.at_end()).then_some(Decls { deep, rows: 0 })
    }

    /// Each declaration, by path hash, with its deep hash.
    pub(crate) fn deep(&self) -> &HashMap<Hash128, Hash128> {
        &self.deep
    }

    /// The declarations among `paths`, stable path hashes that hold
    /// each one's ancestors already (a wire form's path table does): each one
    /// the program declares, by path hash and deep hash, in path order, the
    /// rows a stored owned form records of what its passes read (#3342). Cost:
    /// one probe per path named.
    pub(crate) fn rows(&self, mut paths: Vec<Hash128>) -> Vec<(Hash128, Hash128)> {
        paths.sort_stable_by_key(|h| h.0);
        paths.dedup();
        (paths.into_iter())
            .filter_map(|path| Some((path, self.deep_at(path)?)))
            .collect()
    }

    /// The deep hash of the declaration at path hash `path`, when the
    /// program declares one.
    pub(crate) fn deep_at(&self, path: Hash128) -> Option<Hash128> {
        self.deep.get(&path).copied()
    }
}
