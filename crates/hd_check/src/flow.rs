//! What the code of a module that this checker took reads and runs, in the
//! form of `selfhost/src/check/joined.hd` (`write_flow`), so that the jobs
//! about several modules take it beside those of the check stage. It goes with
//! this checker.

use hd_base::wire::Writer;
use hd_base::{DefId, HashMap, HashSet, SliceSort as _};

use crate::body::BodyCx;
use crate::init::{InitFacts, StmtSummary};
use crate::ported::Flow;

const SHORT: u8 = 1;
const MUTABLE: u8 = 2;
const CONSTANT: u8 = 4;
const UNSHARED: u8 = 16;

/// The flow of the module `cx` checked, whose statements are `stmts`. Cost:
/// what its facts hold.
#[must_use]
pub fn of(cx: &BodyCx<'_>, stmts: &[StmtSummary]) -> Flow {
    let init = cx.init.borrow();
    let package = (cx.lookup.own.first()).map(|it| cx.names.package_node(it.def));
    let ours = |d: &DefId| Some(cx.names.package_node(*d)) == package;
    let unshared = crate::crossing::unshared(cx);
    let mut keys: HashSet<DefId> = HashSet::default();
    for f in (init.facts.values())
        .chain(stmts.iter().map(|s| &s.facts))
        .chain(init.crossing_roots.iter().map(|r| &r.facts))
    {
        keys.extend(f.dispatch.iter().copied());
    }
    let answers = init.dispatch_reach(cx, &keys);
    let mut names = Names {
        cx,
        number: HashMap::default(),
        list: Writer::default(),
        len: 0,
    };
    let mut w = Writer::default();
    let mut globals: Vec<_> = init.globals.values().collect();
    globals.sort_stable_by_cached_key(|g| (g.stmt, cx.names.path(g.def)));
    w.len_of(&globals);
    for g in &globals {
        w.u32(names.of(g.def));
        w.u32(g.stmt);
        let flag = |on: bool, bit: u8| if on { bit } else { 0 };
        w.u8(flag(g.short, SHORT)
            | flag(g.mutable, MUTABLE)
            | flag(init.constant.contains(&g.def), CONSTANT)
            | flag(unshared.contains(&g.def), UNSHARED));
    }
    w.len_of(stmts);
    for (k, s) in stmts.iter().enumerate() {
        w.u32(s.first_inst);
        // Its own bindings are there once it has run.
        let own = |d: &DefId| (globals.iter()).any(|g| g.def == *d && g.stmt as usize == k);
        names.does(&mut w, &s.facts, &|d| ours(d) && !own(d));
    }
    let mut fns: Vec<_> = init.facts.iter().collect();
    fns.sort_stable_by_cached_key(|(d, _)| cx.names.path(**d));
    w.len_of(&fns);
    for (d, f) in fns {
        w.u32(names.of(*d));
        names.does(&mut w, f, &ours);
    }
    let mut answers: Vec<_> = answers.into_iter().collect();
    answers.sort_stable_by_cached_key(|(d, _)| cx.names.path(*d));
    w.len_of(&answers);
    for (key, methods) in &answers {
        w.u32(names.of(*key));
        names.list(&mut w, methods.clone());
    }
    w.len_of(&init.crossing_roots);
    for r in &init.crossing_roots {
        w.u8(u8::from(r.send));
        names.does(&mut w, &r.facts, &ours);
    }
    let mut part = Writer::default();
    part.u32(names.len);
    part.bytes.extend_from_slice(&names.list.bytes);
    part.bytes.extend_from_slice(&w.bytes);
    Flow {
        stmts: stmts.iter().map(|s| (s.lo, s.hi)).collect(),
        roots: (init.crossing_roots.iter())
            .map(|r| {
                let at = cx.src.span(cx.src.parse.tree.node(r.node));
                (at.lo, at.hi)
            })
            .collect(),
        part: part.bytes,
    }
}

/// The paths named so far, each once.
struct Names<'a, 'b> {
    cx: &'a BodyCx<'b>,
    number: HashMap<DefId, u32>,
    list: Writer,
    len: u32,
}

impl Names<'_, '_> {
    fn of(&mut self, def: DefId) -> u32 {
        if let Some(&k) = self.number.get(&def) {
            return k;
        }
        self.number.insert(def, self.len);
        self.list.str(&self.cx.names.path(def));
        self.len += 1;
        self.len - 1
    }

    fn list(&mut self, w: &mut Writer, mut defs: Vec<DefId>) {
        defs.sort_stable_by_cached_key(|d| self.cx.names.path(*d));
        w.len_of(&defs);
        for d in defs {
            w.u32(self.of(d));
        }
    }

    fn does(&mut self, w: &mut Writer, f: &InitFacts, keep: &dyn Fn(&DefId) -> bool) {
        self.list(w, f.reads.iter().copied().filter(keep).collect());
        self.list(w, f.calls.iter().copied().filter(keep).collect());
        self.list(w, f.dispatch.iter().copied().collect());
    }
}
