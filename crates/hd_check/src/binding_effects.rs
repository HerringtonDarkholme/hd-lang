//! Binding effects on typed bodies. The side table records source edges
//! lost in lowering (parentheses, reads of places, and the chosen `FnMut`
//! bound). Trial rollback truncates it like the TIR instruction stream.
use crate::body::{Ck, LocalSet};
use hd_base::{LocalId, NodeIdx};
use hd_tir::ir::{NONE, Ref, Tag, ref_word};
use hd_types::Ty;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Edge {
    Callee(Ref),
    Read(LocalId, NodeIdx),
    Wrap(NodeIdx, NodeIdx, bool),
    Right(NodeIdx, bool, usize),
    Short(Ref, usize),
    Then(NodeIdx),
    Else,
    Merge(Ref),
    LoopExit,
}
// Checker-only declaration bits. Strip them before publishing the body.
pub(crate) const DECLARED: u16 = 1 << 11;
pub(crate) const WRITTEN: u16 = 1 << 12;
pub(crate) const PRIMITIVE: u16 = 1 << 13;
pub(crate) const TRANSIENT: u16 = DECLARED | WRITTEN | PRIMITIVE;

/// A persistent bitmap of locals a path may skip. A branch copies one
/// root. Uniform subtrees need no storage. The two boundaries of a skipped
/// range cost at most two paths of 32 bits, even for a nested RHS with
/// thousands of locals. A join stops at shared or uniform subtrees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Set(usize);

#[derive(Default)]
struct Sets(Vec<[Set; 2]>);
impl Sets {
    fn pair(&mut self, a: Set, b: Set) -> Set {
        if a == b && a.0 < 2 {
            return a;
        }
        self.0.push([a, b]);
        Set(self.0.len() + 1)
    }
    fn interval(&mut self, start: usize, end: usize, lo: usize, hi: usize) -> Set {
        crate::work::local_probes(1);
        if start >= end || end <= lo || start >= hi {
            return Set(0);
        }
        if start <= lo && hi <= end {
            return Set(1);
        }
        let mid = lo + (hi - lo) / 2;
        let a = self.interval(start, end, lo, mid);
        let b = self.interval(start, end, mid, hi);
        self.pair(a, b)
    }
    fn union(&mut self, a: Set, b: Set) -> Set {
        crate::work::local_probes(1);
        if a == b || a.0 == 1 || b.0 == 0 {
            return a;
        }
        if a.0 == 0 || b.0 == 1 {
            return b;
        }
        let [al, ar] = self.0[a.0 - 2];
        let [bl, br] = self.0[b.0 - 2];
        let l = self.union(al, bl);
        let r = self.union(ar, br);
        if [l, r] == [al, ar] {
            a
        } else if [l, r] == [bl, br] {
            b
        } else {
            self.pair(l, r)
        }
    }
    fn contains(&self, mut set: Set, local: usize, mut width: usize) -> bool {
        crate::work::local_probes(1);
        while set.0 >= 2 {
            crate::work::local_probes(1);
            width /= 2;
            set = self.0[set.0 - 2][usize::from(local & width != 0)];
        }
        set.0 == 1
    }
}

#[derive(Default)]
struct Paths {
    current: Set,
    condition: Option<(NodeIdx, Set, Set)>,
    skipped: Vec<(Set, usize)>,
    branches: Vec<Set>,
}
impl Paths {
    fn split(&mut self, at: NodeIdx) -> (Set, Set) {
        crate::work::local_probes(1);
        if let Some((node, t, f)) = self.condition.take()
            && node == at
        {
            return (t, f);
        }
        (self.current, self.current)
    }
}

impl Ck<'_, '_> {
    pub(crate) fn declared_mut(&self, l: LocalId) -> bool {
        crate::work::local_probes(1);
        self.b.body().local_flags[l.idx()] & DECLARED != 0
    }
    pub(crate) fn edge(&mut self, edge: Edge) {
        self.spec.edges_mut().push(edge);
    }
    pub(crate) fn binding_effects(&mut self) -> (LocalSet, LocalSet) {
        let mut changed = LocalSet::default();
        let mut addressed = LocalSet::default();
        let mut flow = Paths::default();
        let mut sets = Sets::default();
        let width = self.b.body().local_flags.len().next_power_of_two();
        let mut reported = LocalSet::default();
        for edge in self.spec.edges_mut().take() {
            let body = self.b.body();
            match edge {
                Edge::Callee(value) => {
                    if let Some(l) = self.place_root_local(value) {
                        changed.push(l);
                    }
                }
                Edge::Read(local, node) => {
                    if sets.contains(flow.current, local.idx(), width) && !reported.contains(local)
                    {
                        reported.push(local);
                        self.err(
                            hd_diag::Code::PossiblyUninitializedBinding,
                            self.cx.src.parse.tree.node(node),
                            "this binding may not have been initialized on every path to here",
                        );
                    }
                }
                Edge::Wrap(child, parent, negate) => {
                    if let Some((at, t, f)) = &mut flow.condition
                        && *at == child
                    {
                        *at = parent;
                        if negate {
                            std::mem::swap(t, f);
                        }
                    }
                }
                Edge::Right(left, and, start) => {
                    let (t, f) = flow.split(left);
                    let (run, skip) = if and { (t, f) } else { (f, t) };
                    flow.current = run;
                    flow.skipped.push((skip, start));
                }
                Edge::Short(value, end) => {
                    let i = value.0 as usize;
                    let right = body.data[i][1] as usize;
                    let (mut t, mut f) = flow.split(body.syn[right]);
                    if let Some((skip, start)) = flow.skipped.pop() {
                        // Source reads only name visible short bindings. Inner
                        // locals in this range cannot escape their scopes.
                        let rhs = sets.interval(start, end, 0, width);
                        let skipped = sets.union(skip, rhs);
                        if body.tags[i] == Tag::And {
                            f = sets.union(f, skipped);
                        } else {
                            t = sets.union(t, skipped);
                        }
                    }
                    flow.current = sets.union(t, f);
                    flow.condition = Some((body.syn[i], t, f));
                }
                Edge::Then(cond) => {
                    let (t, f) = flow.split(cond);
                    flow.current = t;
                    flow.branches.push(f);
                }
                Edge::Else => {
                    if let Some(other) = flow.branches.last_mut() {
                        std::mem::swap(&mut flow.current, other);
                    }
                }
                Edge::LoopExit => {
                    if let Some(exit) = flow.branches.pop() {
                        flow.current = sets.union(flow.current, exit);
                    }
                }
                Edge::Merge(value) => {
                    let arms = body.record(body.data[value.0 as usize][1]);
                    if let [t, f] = *arms
                        && let Some(then) = flow.branches.pop()
                    {
                        if f != NONE && body.ty[f as usize] == Ty::NEVER {
                            flow.current = Set(0);
                        }
                        if body.ty[t as usize] != Ty::NEVER {
                            flow.current = sets.union(flow.current, then);
                        }
                    }
                }
            }
        }
        let body = self.b.body();
        if self.cx.source_facts.is_some() {
            for (&tag, &[word, mode]) in body.tags.iter().zip(&body.data) {
                if tag == Tag::Ref
                    && mode & ref_word::MUT != 0
                    && let Some(id) = body.view(word).local()
                {
                    addressed.push(LocalId::from_raw(id));
                }
            }
        }
        (changed, addressed)
    }
}

#[cfg(feature = "testing")]
pub fn nested_skips_share_the_unchanged_prefix() {
    let mut sets = Sets::default();
    let width = 32768;
    let mut root = Set::default();
    for depth in 0..20 {
        let before = sets.0.len();
        let start = depth * 1001;
        let rhs = sets.interval(start, start + 1000, 0, width);
        let old = root;
        root = sets.union(old, rhs);
        assert!(sets.0.len() - before <= 3 * 15);
        assert_eq!(sets.union(root, old), root);
        assert!(!sets.contains(old, start, width));
        for i in 0..1000 {
            assert!(sets.contains(root, start + i, width));
        }
        assert!(!sets.contains(root, start + 1000, width));
    }
}
