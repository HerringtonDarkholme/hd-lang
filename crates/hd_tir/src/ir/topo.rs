//! A body's block structure, built again only when its blocks change and
//! shared by reference by the ownership passes, the verifier and the
//! backend (`docs/compiler/tir-v2.md`, "Data layout of the passes"):
//! which block lists each instruction, which instruction runs each
//! block, and what follows from the two. Lowering may append a block
//! after its owner; inheritance follows parent links in memoized order.

use super::{Body, NONE, Nest, Tag, Word, slots, u32_of};
use crate::own::fill;
use hd_base::SliceSort as _;

/// The block structure of a body, a column per instruction.
#[derive(Default)]
pub struct Topology {
    /// The block whose list holds each instruction, or `NONE`, and the
    /// instruction's position there. A child block is listed too, in the
    /// block around the instruction that runs it, so of the blocks only
    /// the body's root has `NONE`.
    pub blk: Vec<u32>,
    pub pos: Vec<u32>,
    /// The instruction that runs each block, or `NONE`: it names the
    /// block in an operand, while `blk` holds the block that lists it.
    /// A cleanup scope owns its suites, since it runs them, not the
    /// `Defer` that registers one. A block several instructions run
    /// ([`Self::shared`]) has the innermost one around them all, so what
    /// encloses a block always runs before it.
    pub owner: Vec<u32>,
    /// The blocks more than one instruction runs, ascending: the condition
    /// of a guarded `match` row that several paths of the decision reach.
    /// Their owner is around their runners and does not name them.
    pub shared: Vec<u32>,
    /// The lowest instruction inside each instruction: its own index, or
    /// the first of the blocks it lists or runs.
    pub first: Vec<u32>,
    /// Each instruction's sub-body: a root's own, else its block's, else
    /// its owner's; 0 for one in no block.
    pub sub: Vec<u32>,
    /// Whether each instruction is a sub-body's root block.
    pub is_root: Vec<bool>,
    /// The label each instruction is the target of, or `NONE`.
    pub label_of: Vec<u32>,
    /// The innermost loop whose body holds each instruction, or `NONE`.
    pub loop_of: Vec<u32>,
}

impl Topology {
    #[must_use]
    pub fn new(b: &Body) -> Self {
        let mut t = Self::default();
        t.build(b);
        t
    }

    /// Rebuilds every column for `b`, reusing their storage.
    pub fn build(&mut self, b: &Body) {
        let n = b.len();
        fill(&mut self.blk, n, NONE);
        fill(&mut self.pos, n, 0);
        fill(&mut self.owner, n, NONE);
        fill(&mut self.sub, n, NONE);
        fill(&mut self.is_root, n, false);
        fill(&mut self.label_of, n, NONE);
        fill(&mut self.loop_of, n, NONE);
        self.first.clear();
        self.shared.clear();
        // Each runner of a block after its first, with that block.
        let mut again = Vec::new();
        for i in 0..n {
            let mut f = u32_of(i);
            if b.tags[i] == Tag::Block {
                for (p, &m) in b.record(b.data[i][0]).iter().enumerate() {
                    if (m as usize) < n {
                        self.blk[m as usize] = u32_of(i);
                        self.pos[m as usize] = u32_of(p);
                        if (m as usize) < i {
                            f = f.min(self.first[m as usize]);
                        }
                    }
                }
            }
            let defer = b.tags[i] == Tag::Defer;
            let (owner, first) = (&mut self.owner, &self.first);
            for_blocks(b, i, |x| {
                if (x as usize) < i {
                    f = f.min(first[x as usize]);
                }
                let before = owner[x as usize];
                if before == NONE || !defer {
                    if before != NONE
                        && before != u32_of(i)
                        && b.tags[before as usize] != Tag::Defer
                    {
                        again.push((x, before));
                    }
                    owner[x as usize] = u32_of(i);
                }
            });
            self.first.push(f);
        }
        // A cancel block no list holds; its point runs it.
        for &(at, blk) in &b.cancel {
            if let Some(o) = self.owner.get_mut(blk as usize) {
                *o = at;
            }
        }
        // An exit chain's node no list holds either; its sub-body's root
        // runs it, after the way out that enters it.
        for &[sub, blk, _] in &b.exit_tree {
            if let (Some(o), Some(&root)) = (
                self.owner.get_mut(blk as usize),
                b.sub_root.get(sub as usize),
            ) {
                *o = root;
            }
        }
        for (s, &r) in b.sub_root.iter().enumerate() {
            if (r as usize) < n {
                self.is_root[r as usize] = true;
                self.sub[r as usize] = u32_of(s);
            }
        }
        for (l, &x) in b.label_inst.iter().enumerate() {
            if let Some(slot) = self.label_of.get_mut(x as usize) {
                *slot = u32_of(l);
            }
        }
        if !again.is_empty() {
            self.meet(b, again, || {});
        }
        self.inherit(b, || {});
    }

    /// Gives each block several instructions run the innermost instruction
    /// around them all, its immediate dominator in the block tree. `again`
    /// pairs each such block with its runners but the last, which `owner`
    /// has.
    ///
    /// The common ancestor of a set is that of its first and last member
    /// in preorder. When the walk is at the last, the path to it holds the
    /// answer: the deepest instruction on it numbered no later than the
    /// first. No path between a block's runners goes through another shared
    /// block, so the tree with the last runner as each owner answers for
    /// all of them. Reference: Bender and Farach-Colton, "The LCA Problem
    /// Revisited", for the reduction to preorder; a shared block is LLVM's
    /// `DominatorTree::findNearestCommonDominator` of its predecessors.
    ///
    /// Cost: the instructions and block operands once, and a binary search
    /// of a path per shared block; none when no block is shared.
    fn meet(&mut self, b: &Body, mut again: Vec<(u32, u32)>, mut visit: impl FnMut()) {
        let nest = Nest::new(b, self);
        // Per shared block, its last runner in preorder, the number of its
        // first, and the block.
        let mut ends = Vec::new();
        again.sort_stable();
        for runs in again.chunk_by(|x, y| x.0 == y.0) {
            let blk = runs[0].0;
            self.shared.push(blk);
            let last = self.owner[blk as usize];
            let runners = || runs.iter().map(|r| r.1).chain([last]);
            let (mut lo, mut hi) = (NONE, last);
            for r in runners().filter(|&r| nest.entry(r) != NONE) {
                visit();
                lo = lo.min(nest.entry(r));
                if nest.entry(hi) == NONE || nest.entry(r) > nest.entry(hi) {
                    hi = r;
                }
            }
            // One in no block that runs keeps its last runner.
            if lo != NONE {
                ends.push((nest.entry(hi), lo, blk));
            }
        }
        ends.sort_stable();
        let mut ends = ends.into_iter().peekable();
        let mut path: Vec<u32> = Vec::new();
        for (p, &x) in nest.preorder().iter().enumerate() {
            visit();
            let p = u32_of(p);
            while path.last().is_some_and(|&y| nest.exit(y) < p) {
                visit();
                path.pop();
            }
            path.push(x);
            while let Some((_, lo, blk)) = ends.next_if(|e| e.0 == p) {
                let k = path.partition_point(|&y| nest.entry(y) <= lo) - 1;
                // Two statements of one block that run it: what runs that
                // block is around both.
                let mut around = path[..=k].iter().rev().copied();
                self.owner[blk as usize] = around
                    .find(|&y| b.tags[y as usize] != Tag::Block)
                    .unwrap_or(path[0]);
            }
        }
    }

    /// Resolve parents before children, independently of instruction
    /// numbering. Like rustc's iterative graph postorder, each node is
    /// pushed and popped once; the heap stack handles input-sized depth.
    /// Provisional zero also terminates malformed parent cycles.
    fn inherit(&mut self, b: &Body, mut visit: impl FnMut()) {
        let parent = |i: usize| {
            // A child block inherits from the instruction that runs it,
            // so a loop body sees its Loop rather than the listing block.
            if self.owner[i] == NONE {
                self.blk[i]
            } else {
                self.owner[i]
            }
        };
        let mut pending = Vec::new();
        for start in (0..b.len()).rev() {
            visit();
            let mut i = start;
            while i < b.len() && self.sub[i] == NONE {
                visit();
                self.sub[i] = 0;
                pending.push(i);
                i = parent(i) as usize;
            }
            while let Some(i) = pending.pop() {
                visit();
                let p = parent(i) as usize;
                if p >= b.len() {
                    continue;
                }
                self.sub[i] = self.sub[p];
                self.loop_of[i] = if b.tags[i] == Tag::Block
                    && b.tags[p] == Tag::Loop
                    && b.data[p][0] == u32_of(i)
                {
                    u32_of(p)
                } else {
                    self.loop_of[p]
                };
            }
        }
    }

    /// The statement that holds block `blk`: its owner's block and
    /// position, or `None` at a sub-body's root.
    #[must_use]
    pub fn up(&self, blk: u32) -> Option<(u32, u32)> {
        let o = self.owner[blk as usize];
        if self.is_root[blk as usize] || o == NONE || self.blk[o as usize] == NONE {
            return None;
        }
        Some((self.blk[o as usize], self.pos[o as usize]))
    }

    /// The blocks that enclose instruction `i` in its own sub-body,
    /// innermost first. A sub-body's root block ends the walk, so a
    /// closure's instructions are never inside the blocks around it.
    pub fn enclosing(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(Some(i), |&x| {
            let x = x as usize;
            (x < self.blk.len() && !self.is_root[x] && self.blk[x] != NONE).then(|| self.blk[x])
        })
        .skip(1)
        .take(self.blk.len())
    }
}

/// The blocks instruction `i` runs, without allocating: its
/// [`Word::Block`]s, a block operand, a block list, a switch's arms, a
/// `Defer`'s suite.
pub(crate) fn for_blocks(b: &Body, i: usize, mut f: impl FnMut(u32)) {
    if !super::slots::RUNS_BLOCKS[b.tags[i] as usize] {
        return;
    }
    slots(b, i, |_, x, s| {
        if s == Word::Block && b.tags.get(x as usize) == Some(&Tag::Block) {
            f(x);
        }
    });
}

/// Walks every instruction the blocks `roots` hold, nested blocks
/// included, depth first through `stack`: calls `f` on each, and goes into
/// its blocks when `f` returns true.
pub(crate) fn inside(
    b: &Body,
    roots: &[u32],
    stack: &mut Vec<u32>,
    mut f: impl FnMut(usize) -> bool,
) {
    stack.clear();
    stack.extend_from_slice(roots);
    while let Some(x) = stack.pop() {
        let i = x as usize;
        if i >= b.len() || !f(i) {
            continue;
        }
        if b.tags[i] == Tag::Block {
            stack.extend_from_slice(b.record(b.data[i][0]));
        }
        for_blocks(b, i, |blk| stack.push(blk));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, PrimOp, TirBuilder};
    use hd_base::{DefId, NodeIdx};
    use hd_types::Ty;

    /// The decision of `match b: 0 if g => ..., 1 if g => ..., _ if g => ...`
    /// over `tests` literals: a chain of `If`s, each in the last one's else
    /// block, whose arms all run the one condition block. The condition, the
    /// first test's value, the first `If`, and a statement in its `then`.
    fn guarded_chain(tests: usize) -> (Body, [u32; 4]) {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let one = b.const_value(Ty::I32, 1);
        let truth = b.const_value(Ty::BOOL, 1);
        let cond = b.open_block();
        let cond = b.close_block(cond, Some(truth), Ty::BOOL, n);
        let arm = b.open_block();
        let arm = b.close_block(arm, None, Ty::VOID, n);
        let decision = b.open_block();
        let guard = |b: &mut TirBuilder| {
            let to = b.open_block();
            b.emit(Tag::ToArm, 0, NONE, Ty::NEVER, n);
            let to = b.close_block(to, None, Ty::NEVER, n);
            let fail = b.open_block();
            b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, n);
            let fail = b.close_block(fail, None, Ty::NEVER, n);
            let arms = b.refs_record(&[to, fail]);
            b.emit(Tag::Guard, cond.0, arms, Ty::NEVER, n);
        };
        let mut open = Vec::new();
        let mut inside = NONE;
        for _ in 0..tests {
            let test = b.prim(PrimOp::Eq as u32, &[one, one], Ty::BOOL, n);
            let then = b.open_block();
            let x = b.prim(PrimOp::Add as u32, &[one, one], Ty::I32, n);
            if inside == NONE {
                inside = x.0;
            }
            guard(&mut b);
            let then = b.close_block(then, None, Ty::NEVER, n);
            open.push((test, then, b.open_block()));
        }
        guard(&mut b);
        let mut first = [NONE; 2];
        while let Some((test, then, other)) = open.pop() {
            let other = b.close_block(other, None, Ty::NEVER, n);
            let arms = b.refs_record(&[then, other]);
            first = [test.0, b.emit(Tag::If, test.0, arms, Ty::NEVER, n).0];
        }
        let decision = b.close_block(decision, None, Ty::NEVER, n);
        let blocks = b.refs_record(&[decision, arm]);
        b.emit(Tag::Match, one.0, blocks, Ty::VOID, n);
        let root = b.close_block(root, None, Ty::VOID, n);
        // ruled out: the match is well formed.
        let b = b.finish(root, &[]).expect("the match builds");
        (b, [cond.0, first[0], first[1], inside])
    }

    /// A row's guard is one block that every path to the row runs. It sits
    /// under the test those paths split at: what one side establishes does
    /// not hold in it, what runs before the test does.
    #[test]
    fn a_guard_that_several_paths_run_sits_under_the_test_they_split_at() {
        let (b, [cond, test, split, inside]) = guarded_chain(3);
        let t = Topology::new(&b);
        assert_eq!(t.shared, [cond]);
        assert_eq!(t.owner[cond as usize], split);
        let nest = Nest::in_operand_order(&b, &t);
        assert!(nest.dominates(&t, test, cond) && !nest.dominates(&t, inside, cond));
        assert!(nest.holds(split, cond) && !nest.holds(t.blk[inside as usize], cond));
        // It is numbered after the blocks the test names.
        let named = b.record(b.data[split as usize][1]);
        assert!(named.iter().all(|&x| nest.exit(x) < nest.entry(cond)));
        // One path runs it: its `Guard` owns it.
        let (b, [cond, ..]) = guarded_chain(0);
        let t = Topology::new(&b);
        assert!(t.shared.is_empty());
        assert_eq!(b.tags[t.owner[cond as usize] as usize], Tag::Guard);
    }

    #[test]
    fn a_shared_guards_owner_costs_its_runners_and_the_instructions_once() {
        for tests in [100, 10_000] {
            let (b, [cond, _, split, _]) = guarded_chain(tests);
            let mut t = Topology::new(&b);
            assert_eq!(t.owner[cond as usize], split);
            let last = u32_of(b.len());
            let mut runners: Vec<u32> = (0..last)
                .filter(|&i| b.tags[i as usize] == Tag::Guard)
                .collect();
            assert_eq!(runners.len(), tests + 1);
            t.owner[cond as usize] = runners.pop().unwrap_or(NONE);
            t.shared.clear();
            let mut visits = 0;
            t.meet(&b, runners.iter().map(|&r| (cond, r)).collect(), || {
                visits += 1;
            });
            assert_eq!(t.owner[cond as usize], split);
            assert!(visits <= 2 * b.len() + tests + 1, "{visits} visits");
        }
    }

    /// Owners precede their blocks, as deferred propagation lowering can
    /// produce. Each sub-body has its own chain of nested loops.
    fn appended_blocks(width: usize, depth: usize) -> Body {
        let mut b = Body::new(DefId::from_raw(1), BodyKind::Fn);
        let n = 1 + width * (1 + 2 * depth);
        b.tags.resize(n, Tag::Block);
        b.data.resize(n, [0, NONE]);
        b.ty.resize(n, Ty::VOID);
        b.syn.resize(n, NodeIdx::NONE);
        b.extra.push(0);
        b.sub_root.push(0);
        for group in 0..width {
            let root = 1 + group * (1 + 2 * depth);
            b.sub_root.push(u32_of(root));
            for level in 0..depth {
                let lp = root + 1 + 2 * level;
                let block = lp + 1;
                b.tags[lp] = Tag::Loop;
                b.data[lp] = [u32_of(block), NONE];
                let parent = if level == 0 { root } else { lp - 1 };
                b.data[parent][0] = u32_of(b.extra.len());
                b.extra.extend([1, u32_of(lp)]);
                b.label_inst.push(u32_of(lp));
            }
        }
        b
    }

    #[test]
    fn inheritance_resolves_appended_blocks_once_at_width_and_depth() {
        for depth in [1, 20] {
            let mut costs = Vec::new();
            for width in [100, 1_000] {
                let b = appended_blocks(width, depth);
                let mut t = Topology::new(&b);
                for group in 0..width {
                    let root = 1 + group * (1 + 2 * depth);
                    for level in 0..depth {
                        let lp = root + 1 + 2 * level;
                        assert_eq!(t.sub[lp], u32_of(group + 1));
                        assert_eq!(t.sub[lp + 1], u32_of(group + 1));
                        assert_eq!(t.loop_of[lp + 1], u32_of(lp));
                        assert_eq!(
                            t.loop_of[lp],
                            if level == 0 { NONE } else { u32_of(lp - 2) }
                        );
                    }
                }
                t.sub.fill(NONE);
                t.loop_of.fill(NONE);
                for (sub, &root) in b.sub_root.iter().enumerate() {
                    t.sub[root as usize] = u32_of(sub);
                }
                let mut visits = 0;
                t.inherit(&b, || visits += 1);
                assert_eq!(visits, b.len() + 4 * width * depth);
                costs.push(visits - 1);
            }
            assert_eq!(costs[1], 10 * costs[0], "depth={depth}");
        }
    }
}
