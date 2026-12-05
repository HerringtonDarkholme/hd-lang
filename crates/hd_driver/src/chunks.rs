//! A test program's chunks (#2035, `docs/compiler/engines-and-test-runner.md`
//! §19.1): the package's running test cases, split into programs whose
//! defined functions are close to what their own cases reach.
//!
//! On V8 each case's fresh instance allocates arrays sized by its program's
//! defined functions, so one program of K cases and F functions does
//! O(K x F) work. A chunk bounds the F a case pays for; each chunk costs a
//! collection, a link and an engine compile of its own copy of the code its
//! cases share. [`ChunkPrice`] weighs the two, and [`partition`] cuts the cases,
//! in content order, where one more case would cost its chunk more than a
//! new chunk costs.

use hd_base::{Hash128, HashMap};
use hd_mono::{CallTarget, Collected, Target};

/// What a chunk is worth, in function-instances: one defined function in
/// one case's fresh instance, the unit of per-instance work that grows with
/// a program ([`Packages::test_chunks`](crate::Packages::test_chunks)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkPrice {
    /// One more chunk's fixed cost: its collection and link, its engine
    /// compile and the worker thread that runs it.
    pub page: u64,
    /// One function every chunk links again: its collection and emission.
    pub relink: u64,
}

impl ChunkPrice {
    /// Measured on Node 26.13.1 (Apple arm64, #2035). An instance costs
    /// about 4 ns per defined function: 1.9 ns in `instantiate`, 2.1 ns in
    /// collecting its arrays. A chunk costs about 80 ms: 25 ms to collect
    /// and link it cold, 50 ms for its worker thread, 1 ms of V8 compile.
    /// A function a chunk links again costs about 30 µs: 5 µs to collect,
    /// 25 µs to emit in a build that stores no emitted unit. Wasmtime's
    /// instantiate does no work per function (50 µs a case at 2,600
    /// functions, 55 µs at 25,000), and runs the same chunks.
    pub const MEASURED: Self = Self {
        page: 80_000_000 / 4,
        relink: 30_000 / 4,
    };

    /// Whether a program of `cases` running cases and `functions`
    /// instances can save a chunk's cost at all: only when every case
    /// paying for every function costs more than one more chunk.
    pub(crate) fn may_split(self, cases: usize, functions: usize) -> bool {
        (cases as u64).saturating_mul(functions as u64) >= self.page
    }
}

/// A directed graph in compressed rows: node `n`'s successors are
/// `edges[start[n]..start[n + 1]]`. Nodes below `functions` are the
/// program's instances, which a chunk defines; the rest (vtables, init
/// units, groups) only lead to them.
pub(crate) struct Reach {
    pub(crate) start: Vec<u32>,
    pub(crate) edges: Vec<u32>,
    pub(crate) functions: u32,
}

impl Reach {
    /// The graph of `nodes` nodes with `edges` given as `(from, to)` pairs.
    /// Cost: O(nodes + edges), one counting pass and one fill.
    pub(crate) fn new(nodes: usize, functions: u32, pairs: &[(u32, u32)]) -> Self {
        let mut start = vec![0u32; nodes + 1];
        for &(from, _) in pairs {
            start[from as usize + 1] += 1;
        }
        for n in 0..nodes {
            start[n + 1] += start[n];
        }
        let mut at = start.clone();
        let mut edges = vec![0u32; pairs.len()];
        for &(from, to) in pairs {
            let slot = &mut at[from as usize];
            edges[*slot as usize] = to;
            *slot += 1;
        }
        Self {
            start,
            edges,
            functions,
        }
    }

    fn nodes(&self) -> usize {
        self.start.len() - 1
    }
}

/// The reach graph of a test program's collection: its instances, then its
/// vtables, its init units and its groups (one per module with a running
/// case, `hd.test.init`'s numbers). An instance leads to each instance its
/// code calls, makes a closure of or builds a vtable of, and to each one it
/// first requested (`InstanceTable::parent`), which covers what collection
/// reaches beside calls: drop glue, host codecs. A vtable leads to its slots'
/// targets and its parents, a unit to its init bodies and the units it
/// depends on, a group to its units.
pub(crate) struct Program {
    pub(crate) reach: Reach,
    index: HashMap<Hash128, u32>,
    first_group: u32,
}

impl Program {
    /// Cost: O(instances + calls + vtable slots + units + groups), with one
    /// hash probe per call target.
    pub(crate) fn new(
        c: &Collected,
        units: &[Vec<Hash128>],
        deps: &[Vec<u32>],
        groups: &[Vec<u32>],
    ) -> Self {
        let n = u32_of(c.table.key.len());
        let index: HashMap<Hash128, u32> = c.table.key.iter().copied().zip(0..).collect();
        let vtable = |v: usize| n + u32_of(v);
        let first_unit = n + u32_of(c.vtables.len());
        let first_group = first_unit + u32_of(units.len());
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let call = |from: u32, t: &CallTarget, pairs: &mut Vec<(u32, u32)>| {
            if let Some(&to) = index.get(&t.key) {
                pairs.push((from, to));
            }
        };
        for (i, calls) in (0..n).zip(&c.calls) {
            for t in calls.values() {
                match t {
                    Target::Call(t)
                    | Target::CrossingNumber { call: t, .. }
                    | Target::Default { call: t, .. }
                    | Target::MapInline(t) => call(i, t, &mut pairs),
                    Target::MapKey { hash, eq } => {
                        call(i, hash, &mut pairs);
                        call(i, eq, &mut pairs);
                    }
                    Target::Closure(k) | Target::KnownClosure(k) => {
                        if let Some(&to) = index.get(k) {
                            pairs.push((i, to));
                        }
                    }
                    Target::VTable(v) => pairs.push((i, vtable(v.0))),
                    Target::Dyn | Target::Dead | Target::ConstDefault(_) => {}
                }
            }
        }
        for (i, parent) in (0..n).zip(&c.table.parent) {
            if let Some(parent) = parent.get() {
                pairs.push((parent.raw(), i));
            }
        }
        for (v, table) in c.vtables.iter().enumerate() {
            for t in table.slots.iter().flatten() {
                call(vtable(v), t, &mut pairs);
            }
            for parent in &table.parents {
                pairs.push((vtable(v), vtable(parent.0)));
            }
        }
        for (u, (bodies, deps)) in units.iter().zip(deps).enumerate() {
            let unit = first_unit + u32_of(u);
            for k in bodies {
                if let Some(&to) = index.get(k) {
                    pairs.push((unit, to));
                }
            }
            for d in deps {
                pairs.push((unit, first_unit + d));
            }
        }
        for (j, g) in groups.iter().enumerate() {
            for u in g {
                pairs.push((first_group + u32_of(j), first_unit + u));
            }
        }
        let nodes = first_group as usize + groups.len();
        Self {
            reach: Reach::new(nodes, n, &pairs),
            index,
            first_group,
        }
    }

    /// The node of the instance keyed `key`.
    pub(crate) fn instance(&self, key: Hash128) -> Option<u32> {
        self.index.get(&key).copied()
    }

    /// The node of group `j`, module `j`'s `hd.test.init(j)`.
    pub(crate) fn group(&self, j: usize) -> u32 {
        self.first_group + u32_of(j)
    }
}

fn u32_of(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

/// A walk over [`Reach`] that marks each node with the chunk that reached
/// it, so a node is visited once per chunk however many cases reach it.
struct Walk {
    mark: Vec<u32>,
    chunk: u32,
    stack: Vec<u32>,
}

impl Walk {
    /// The functions `roots` reach that the current chunk had not reached.
    /// Cost: the newly reached nodes and their out-edges.
    fn visit(&mut self, g: &Reach, roots: &[u32]) -> u64 {
        let mut new = 0;
        for &r in roots {
            if self.mark[r as usize] != self.chunk {
                self.mark[r as usize] = self.chunk;
                self.stack.push(r);
            }
        }
        while let Some(n) = self.stack.pop() {
            new += u64::from(n < g.functions);
            let (lo, hi) = (g.start[n as usize], g.start[n as usize + 1]);
            for &m in &g.edges[lo as usize..hi as usize] {
                if self.mark[m as usize] != self.chunk {
                    self.mark[m as usize] = self.chunk;
                    self.stack.push(m);
                }
            }
        }
        new
    }
}

/// One running case: its module's number and its roots in the graph.
pub(crate) struct Case<'r> {
    pub(crate) module: u32,
    pub(crate) roots: &'r [u32],
}

/// The cases' chunks, as the index of each chunk's first case after the
/// first chunk's; empty for one program. `base` is what every chunk holds
/// (the runtime and its providers).
///
/// The cases are walked in content order. A chunk of k cases that reach F
/// functions, of which its first case alone reaches S (the code every chunk
/// shares, which a new chunk links again), costs each case F, and the chunk
/// `page + relink x S`. The rule closes the chunk once k x (F - S) reaches
/// that cost: per case, b x (F - S) + cost / k is least where the two terms
/// are equal when F grows linearly in k, the page-size balance. A chunk ends
/// before the module of the case that closes it, so a module's cases stay
/// together, unless that module began the chunk: then the module is split
/// after that case.
///
/// Cost: each chunk's walk visits each node it reaches once, and a case is
/// walked at most twice (once more when its module moves to the next
/// chunk), so the work is linear in the chunks' reach sets, never in the
/// cases times the program.
pub(crate) fn partition(
    g: &Reach,
    base: &[u32],
    cases: &[Case<'_>],
    price: ChunkPrice,
) -> Vec<usize> {
    let mut walk = Walk {
        mark: vec![0; g.nodes()],
        chunk: 1,
        stack: Vec::new(),
    };
    let mut cuts = Vec::new();
    let (mut first, mut module_first) = (0, 0);
    let (mut reached, mut shared, mut k) = (0u64, 0u64, 0u64);
    let mut i = 0;
    while i < cases.len() {
        if k == 0 {
            reached = walk.visit(g, base);
        }
        if i == first || cases[i].module != cases[i - 1].module {
            module_first = i;
        }
        reached += walk.visit(g, cases[i].roots);
        k += 1;
        if k == 1 {
            shared = reached;
        }
        let worth = price
            .page
            .saturating_add(price.relink.saturating_mul(shared));
        if k > 1 && k.saturating_mul(reached - shared) >= worth && i + 1 < cases.len() {
            let cut = if module_first > first {
                module_first
            } else {
                i + 1
            };
            cuts.push(cut);
            (first, i, k) = (cut, cut, 0);
            walk.chunk += 1;
            continue;
        }
        i += 1;
    }
    cuts
}

#[cfg(test)]
mod tests {
    use super::{Case, ChunkPrice, Reach, partition};

    /// A program of `modules` test modules of `per` cases: one shared
    /// function every case calls (node 0), and per case one body. Each
    /// case's root is its body, which calls the shared function.
    fn program(modules: u32, per: u32) -> (Reach, Vec<(u32, Vec<u32>)>) {
        let n = modules * per;
        let pairs: Vec<(u32, u32)> = (1..=n).map(|b| (b, 0)).collect();
        let g = Reach::new(n as usize + 1, n + 1, &pairs);
        let cases = (0..n).map(|c| (c / per, vec![c + 1])).collect();
        (g, cases)
    }

    fn cut(g: &Reach, cases: &[(u32, Vec<u32>)], price: ChunkPrice) -> Vec<usize> {
        let cases: Vec<Case<'_>> = cases
            .iter()
            .map(|(m, r)| Case {
                module: *m,
                roots: r,
            })
            .collect();
        partition(g, &[], &cases, price)
    }

    const PRICE: ChunkPrice = ChunkPrice {
        page: 10_000,
        relink: 0,
    };

    #[test]
    fn a_small_suite_is_one_program() {
        let (g, cases) = program(10, 5);
        assert!(cut(&g, &cases, PRICE).is_empty());
    }

    /// Chunks end at module boundaries, and their size is set by the price,
    /// not by the suite's: at 10 times the cases, 10 times the chunks.
    #[test]
    fn chunks_are_whole_modules_of_a_size_the_price_sets() {
        let (g, cases) = program(100, 20);
        let small = cut(&g, &cases, PRICE);
        let (g10, cases10) = program(1_000, 20);
        let large = cut(&g10, &cases10, PRICE);
        assert!(small.iter().all(|c| c % 20 == 0), "{small:?}");
        assert!(large.iter().all(|c| c % 20 == 0));
        // k x (F - S) = k x (k - 1) reaches 10,000 at k = 101: a chunk of
        // five modules closes on the sixth, which starts the next.
        assert_eq!(small[..3], [100, 200, 300]);
        assert_eq!(small.len() + 1, 20);
        assert_eq!(large.len() + 1, 200);
    }

    /// One module larger than a chunk is split inside, at the price's size.
    #[test]
    fn a_module_larger_than_a_chunk_is_split() {
        let (g, cases) = program(1, 1_000);
        assert_eq!(cut(&g, &cases, PRICE)[..2], [101, 202]);
    }

    /// Code every case shares raises the chunk: a new chunk links it again.
    #[test]
    fn shared_code_raises_the_chunk() {
        let (g, cases) = program(1, 1_000);
        let price = ChunkPrice {
            page: 10_000,
            relink: 10_000,
        };
        // S = 2 (the body and the shared function): k x (k - 1) >= 30,000.
        assert_eq!(cut(&g, &cases, price)[0], 174);
    }

    /// Each chunk's walk visits a node once however many cases reach it.
    #[test]
    fn a_case_walks_only_what_its_chunk_had_not_reached() {
        let (g, cases) = program(1, 50);
        let price = ChunkPrice {
            page: u64::MAX,
            relink: 0,
        };
        let cases: Vec<Case<'_>> = cases
            .iter()
            .map(|(m, r)| Case {
                module: *m,
                roots: r,
            })
            .collect();
        let mut walk = super::Walk {
            mark: vec![0; 51],
            chunk: 1,
            stack: Vec::new(),
        };
        let reached: u64 = cases.iter().map(|c| walk.visit(&g, c.roots)).sum();
        assert_eq!(reached, 51);
        assert!(partition(&g, &[], &cases, price).is_empty());
    }
}
