//! What the checker tells of a module's bodies beside them, which its `check`
//! entry holds after the module's flow (`selfhost/src/check/kept.hd`).

use hd_base::wire::Reader;
use hd_base::{DefId, Hash128, HashMap, HashSet, SliceSort};
use hd_iface::Names;

/// What the checker tells of a module's bodies, by path hash, so that no
/// pass and no later build decodes them to answer (`pkg.check.passed`).
#[derive(Default)]
pub(crate) struct BodyFacts {
    /// The bindings that only their statement stores, and the set's digest,
    /// which a fold's recorded reads compare across builds.
    pub(crate) constants: (HashSet<DefId>, Hash128),
    /// The place of the parameter that every return of a body forwards.
    pub(crate) returned: HashMap<Hash128, (DefId, u32)>,
    /// The bodies that hand on a loan they hold.
    pub(crate) guards: HashSet<Hash128>,
    /// The one caller of each private function that has one, in a loop.
    pub(crate) callers: HashMap<Hash128, DefId>,
    /// The initializations that await.
    pub(crate) awaits: HashSet<Hash128>,
}

impl BodyFacts {
    /// Reads them from a module's flow ([`crate::CheckOut::flow`]), `bytes`; none for
    /// one that does not read.
    ///
    /// cost: linear in what they tell.
    pub(crate) fn read(bytes: &[u8], names: &Names<'_>) -> BodyFacts {
        let mut out = Self::rows(bytes, names).unwrap_or_default();
        let mut paths: Vec<Hash128> = (out.constants.0.iter())
            .map(|&d| names.path_hash(d))
            .collect();
        paths.sort_stable_by_key(|h| h.0);
        let mut h = hd_base::StableHasher::new("module-constants");
        h.len(paths.len());
        for p in paths {
            h.hash(p);
        }
        out.constants.1 = h.finish();
        out
    }

    fn rows(bytes: &[u8], names: &Names<'_>) -> Option<BodyFacts> {
        let mut out = BodyFacts::default();
        if bytes.is_empty() {
            return Some(out);
        }
        let tables = |r: &mut Reader<'_>| {
            hd_types::wire::Tables::read(r, names.pool, names.paths, names.syms)
        };
        let mut r = Reader::new(bytes);
        // The places of its statements and its crossing closures, and its flow.
        let places = r.count() + r.count();
        for _ in 0..places * 4 {
            r.u32();
        }
        r.blob();
        let t = tables(&mut r)?;
        for _ in 0..r.count() {
            out.constants.0.insert(t.def(r.u32())?);
        }
        let mut r = Reader::new(r.blob());
        if r.at_end() {
            return Some(out);
        }
        let t = tables(&mut r)?;
        for _ in 0..r.count() {
            let (def, param) = (t.def(r.u32())?, r.u32());
            out.returned.insert(names.path_hash(def), (def, param));
        }
        for _ in 0..r.count() {
            out.guards.insert(names.path_hash(t.def(r.u32())?));
        }
        for _ in 0..r.count() {
            let (def, caller) = (t.def(r.u32())?, t.def(r.u32())?);
            out.callers.insert(names.path_hash(def), caller);
        }
        for _ in 0..r.count() {
            out.awaits.insert(names.path_hash(t.def(r.u32())?));
        }
        (r.ok() && r.at_end()).then_some(out)
    }
}
