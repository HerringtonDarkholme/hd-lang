//! The checks of several modules together (`selfhost/src/check/joint.hd`).
//! The check stage gives a part of each module, which its `check` entry keeps,
//! and a job judges the parts of the modules of a unit, a cycle or a package.
//! So a module taken from the cache is judged with the rest, and no verdict
//! is cached under one module's key.

use crate::check::ported::{Flow, Joint};
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, HashSet, SliceSort, Span, Stage};
use hd_iface::Names;

use crate::selfhost::Told;
use crate::{InitRun, Lines, Run, lock};

impl Run<'_> {
    /// Reports the errors of the units' modules together: a generic call that
    /// grows without end (`types.generic.polymorphic-recursion`), a hidden
    /// result that contains itself (`types.opaque.recursive`) and always-copied
    /// functions that call each other (`annot.inline.always-copyable.v3`).
    /// The stage judged a unit of one module with its bodies. Cost: nothing
    /// for a unit without a place for such an error; else one job on its
    /// modules' parts.
    pub(crate) fn unit_errors(&self) {
        for unit in &self.table.units {
            let parts: Vec<_> = (unit.modules.iter())
                .map(|m| m.idx())
                .filter(|&m| self.builds_module(m))
                .filter_map(|m| Some((m, &self.check[m].get()?.as_ref()?.joint)))
                .filter(|(_, joint)| !joint.part.is_empty())
                .collect();
            if parts.iter().all(|(_, joint)| joint.places.is_empty()) {
                continue;
            }
            let bytes: Vec<&[u8]> = parts.iter().map(|(_, j)| j.part.as_slice()).collect();
            self.tell("unit", &bytes, |part, place| {
                let (m, joint) = parts.get(part)?;
                Some((*m, *joint.places.get(place)?))
            });
        }
    }

    /// Reports the package's crossing closures that reach a top-level binding
    /// of one domain (`fn.crossing.global`), or of a type that threads may not
    /// share (`fn.crossing.global.send`), themselves or through what they call.
    /// Cost: a look at each module's count when the package has no crossing
    /// closure; else one job on its modules' flows.
    pub(crate) fn crossing_errors(&self) {
        let parts: Vec<(usize, &[u8])> = (0..self.table.modules.len())
            .filter(|&m| self.table.modules[m].package == 0 && self.builds_module(m))
            .filter_map(|m| Some((m, &*self.check[m].get()?.as_ref()?.summary)))
            .collect();
        if !parts.iter().any(|(_, bytes)| counts(bytes).1 > 0) {
            return;
        }
        let names = self.names();
        let flows: Option<Vec<Flow>> = (parts.iter())
            .map(|(m, bytes)| decode_flow(bytes, &names, &self.lines(*m)))
            .collect();
        let Some(flows) = flows else {
            self.torn(Stage::PackageResult);
            return;
        };
        let bytes: Vec<&[u8]> = flows.iter().map(|f| f.part.as_slice()).collect();
        self.tell("reach", &bytes, |part, root| {
            Some((parts.get(part)?.0, *flows.get(part)?.roots.get(root)?))
        });
    }

    /// Reports what the job `ask` finds of the modules whose parts are
    /// `parts`: `place` gives the module and the source bytes of an error.
    fn tell(
        &self,
        ask: &str,
        parts: &[&[u8]],
        place: impl Fn(usize, usize) -> Option<(usize, (u32, u32))>,
    ) {
        let found = match self
            .files
            .stages
            .hold(None, None)
            .and_then(|mut held| held.judge(ask, parts))
        {
            Ok(found) => found,
            Err(e) => {
                self.stage::<()>(Stage::PackageResult, Err(e));
                return;
            }
        };
        if found.is_empty() {
            return;
        }
        let mut diags = lock(&self.diags);
        // A module with a `tests:` block is judged alone too.
        let told: HashSet<_> = (diags.code.iter().zip(&diags.primary))
            .map(|(code, at)| (code.as_str(), at.file, at.lo, at.hi))
            .collect();
        for t in found {
            let Some((m, (lo, hi))) = place(t.part, t.place) else {
                continue;
            };
            let file = self.table.modules[m].file;
            if !told.contains(&(t.code.as_str(), file, lo, hi)) {
                diags.error(t.code, Span { file, lo, hi }, &t.message);
            }
        }
    }

    /// The runs of the statements of the module cycle `cycle`, each a module
    /// and its flow (`module.init.cycle.step`). `Err` after a report: where
    /// the statements wait on each other (`module.init.cycle.stuck`), `true`.
    pub(crate) fn cycle_runs(&self, cycle: &[(usize, &[u8])]) -> Result<Vec<InitRun>, bool> {
        let names = self.names();
        let flows: Option<Vec<Flow>> = (cycle.iter())
            .map(|(m, bytes)| decode_flow(bytes, &names, &self.lines(*m)))
            .collect();
        let Some(flows) = flows else {
            self.torn(Stage::InitOrder);
            return Err(false);
        };
        let parts: Vec<&[u8]> = flows.iter().map(|f| f.part.as_slice()).collect();
        let ordered = match self
            .files
            .stages
            .hold(None, None)
            .and_then(|mut held| held.order(&parts))
        {
            Ok(ordered) => ordered,
            Err(e) => {
                self.stage::<()>(Stage::InitOrder, Err(e));
                return Err(false);
            }
        };
        match ordered {
            Ok(runs) => Ok(runs
                .into_iter()
                .filter_map(|r| {
                    Some(InitRun {
                        module: self.table.modules[cycle.get(r.part)?.0].path.clone(),
                        start: r.stmts.start,
                        end: r.stmts.end,
                        insts: r.insts,
                    })
                })
                .collect()),
            Err(stuck) => {
                for Told {
                    part,
                    place,
                    code,
                    message,
                } in stuck
                {
                    if let Some((m, _)) = cycle.get(part)
                        && let Some(&(lo, hi)) = flows[part].stmts.get(place)
                    {
                        let file = self.table.modules[*m].file;
                        lock(&self.diags).error(code, Span { file, lo, hi }, &message);
                    }
                }
                Err(true)
            }
        }
    }

    /// Reports a module's flow that does not read, a compiler bug.
    fn torn(&self, stage: Stage) {
        let what = "a module's flow did not decode";
        self.stage::<()>(stage, Err(hd_base::NotImplemented::bug(stage, what)));
    }
}

/// A module's part of its unit's checks, in its `check` entry.
pub(crate) fn encode_joint(joint: &Joint, lines: &Lines<'_>) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(&joint.places);
    for (lo, hi) in &joint.places {
        lines.write(&mut w, *lo);
        lines.write(&mut w, *hi);
    }
    w.blob(&joint.part);
    w.bytes
}

/// Reads what [`encode_joint`] wrote.
pub(crate) fn decode_joint(bytes: &[u8], lines: &Lines<'_>) -> Option<Joint> {
    let mut r = Reader::new(bytes);
    let joint = Joint {
        places: (0..r.count())
            .map(|_| (lines.read(&mut r), lines.read(&mut r)))
            .collect(),
        part: r.blob().to_vec(),
    };
    r.ok().then_some(joint)
}

/// A module's flow in its `check` entry: the counts of its statements and of
/// its crossing closures first, which their readers peek ([`counts`]); then the
/// path table, the bindings that only their statement stores and `passed`,
/// what the passes ask of its bodies, which [`BodyFacts::read`] reads without
/// a line table; then where each statement and each closure is, and the part
/// that the jobs read.
pub(crate) fn encode_flow(
    (constants, passed): (&[DefId], &[u8]),
    flow: &Flow,
    names: &Names<'_>,
    lines: &Lines<'_>,
) -> Vec<u8> {
    let mut t = hd_types::wire::TableWriter::new(names.pool, names.paths, names.syms);
    let mut rows = Writer::default();
    rows.len_of(constants);
    for d in constants {
        rows.u32(t.def(*d));
    }
    rows.blob(passed);
    let mut w = Writer::default();
    w.len_of(&flow.stmts);
    w.len_of(&flow.roots);
    t.write(&mut w);
    w.bytes.extend_from_slice(&rows.bytes);
    for (lo, hi) in flow.stmts.iter().chain(&flow.roots) {
        lines.write(&mut w, *lo);
        lines.write(&mut w, *hi);
    }
    w.blob(&flow.part);
    w.bytes
}

/// How many statements and crossing closures an encoded flow has.
fn counts(bytes: &[u8]) -> (usize, usize) {
    if bytes.is_empty() {
        return (0, 0);
    }
    let mut r = Reader::new(bytes);
    (r.count(), r.count())
}

/// Reads what [`encode_flow`] wrote.
fn decode_flow(bytes: &[u8], names: &Names<'_>, lines: &Lines<'_>) -> Option<Flow> {
    let mut r = Reader::new(bytes);
    let (stmts, roots) = (r.count(), r.count());
    hd_types::wire::Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    for _ in 0..r.count() {
        r.u32();
    }
    r.blob();
    let mut places = |n: usize| -> Vec<(u32, u32)> {
        (0..n)
            .map(|_| (lines.read(&mut r), lines.read(&mut r)))
            .collect()
    };
    let flow = Flow {
        stmts: places(stmts),
        roots: places(roots),
        part: r.blob().to_vec(),
    };
    r.ok().then_some(flow)
}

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
    /// Reads them from a module's flow ([`encode_flow`]), `bytes`; none for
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
        // Its statements and its crossing closures.
        let _ = (r.count(), r.count());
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
