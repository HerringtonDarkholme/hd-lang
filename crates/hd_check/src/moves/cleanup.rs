//! Cleanup provenance (`cli.lint.unbound-disposable`, #2773): which
//! bindings hold a value that a `using` or `using!` registration owns.
//!
//! The move walk's value graph ([`Uses`]) carries each value on to where
//! it goes on: a whole store into a local and that local's whole reads, a
//! coercion, a block's tail into the instruction that runs the block (an
//! `if` or `match` result, a block value, the lowering of `?`), and a
//! `break` value into its loop. The move check follows the same edges, but
//! only for values that are not copied; a disposable value may be copied,
//! so provenance follows every value. A field or payload read, a call or a
//! construction makes a new value: the lint does not see through them.
//!
//! Each local and value gets one element of a two-point lattice per
//! direction, settled by one worklist over the graph's edges, so the cost
//! is linear in the body:
//!
//! - *Taken* (a must fact, forward): every value that reaches the node
//!   comes from a registration's local. A registration's local is taken
//!   whatever its initializer was; any other value with no edge into it
//!   is fresh, and fresh spreads forward until a registration stops it.
//! - *Registered* (a may fact, backward): on some path the node's value
//!   reaches a registration's initializer.
//!
//! A binding of a disposable value owns no cleanup of its own when it is
//! taken or registered. This follows the move paths of rustc's MIR borrow
//! checker (`rustc_mir_dataflow::move_paths`), where a value's ownership
//! moves with it through locals and control-flow joins, with one
//! difference: hd's disposable values may be copied, so a copy of a
//! registered value is an alias of the registration rather than a second
//! owner, and only the lint reads the fact.

use hd_base::LocalId;
use hd_tir::ir::{Body, NONE, Role, Tag};
use hd_types::Ty;

use super::{Uses, local_of, w};
use crate::body::Ck;

/// A body's value graph, as compressed adjacency in both directions:
/// nodes `0..n` are the instructions' values, `n..` the locals.
struct Graph {
    succ_at: Vec<u32>,
    succ: Vec<u32>,
    pred_at: Vec<u32>,
    pred: Vec<u32>,
}

impl Graph {
    fn new(nodes: usize, edges: &[(u32, u32)]) -> Self {
        let (succ_at, succ) = compress(nodes, edges.iter().copied());
        let (pred_at, pred) = compress(nodes, edges.iter().map(|&(a, b)| (b, a)));
        Self {
            succ_at,
            succ,
            pred_at,
            pred,
        }
    }

    fn succ(&self, x: u32) -> &[u32] {
        let x = x as usize;
        &self.succ[self.succ_at[x] as usize..self.succ_at[x + 1] as usize]
    }

    fn pred(&self, x: u32) -> &[u32] {
        let x = x as usize;
        &self.pred[self.pred_at[x] as usize..self.pred_at[x + 1] as usize]
    }
}

/// Edges `(from, to)` as each `from`'s list of `to`s, by a counting sort.
fn compress(nodes: usize, edges: impl Iterator<Item = (u32, u32)> + Clone) -> (Vec<u32>, Vec<u32>) {
    let mut at = vec![0u32; nodes + 1];
    for (a, _) in edges.clone() {
        at[a as usize + 1] += 1;
    }
    for i in 0..nodes {
        at[i + 1] += at[i];
    }
    let mut fill = at.clone();
    let mut out = vec![0u32; at[nodes] as usize];
    for (a, b) in edges {
        out[fill[a as usize] as usize] = b;
        fill[a as usize] += 1;
    }
    (at, out)
}

impl Ck<'_, '_> {
    /// For each local, whether a `using` or `using!` registration owns
    /// its value ([`self`]): the local is a registration's, takes its
    /// value only from one, or passes its value on to one.
    ///
    /// Cost: one pass over the body's values and their users to build the
    /// graph, then each node and edge at most once per direction.
    pub(crate) fn registered_locals(&self, cx: &mut Uses) -> Vec<bool> {
        let b = self.b.body();
        cx.follow(b, false);
        let n = b.len();
        let nodes = n + b.local_ty.len();
        let mut registration = vec![false; nodes];
        for l in self.spec.using_locals.iter() {
            if let Some(r) = registration.get_mut(n + l.idx()) {
                *r = true;
            }
        }
        let edges = value_edges(b, cx, |l| w(n + l.idx()));
        let g = Graph::new(nodes, &edges);
        let mut steps = nodes + edges.len();
        // Taken: fresh spreads from each node with no edge into it. A
        // value that never arrives (`return`, `break`) or holds nothing
        // (`void`, a loop body's or a cleanup suite's tail) brings nothing.
        let mut fresh = vec![false; nodes];
        let mut work: Vec<u32> = Vec::new();
        for x in 0..nodes {
            let arrives = x >= n || !matches!(b.ty[x], Ty::NEVER | Ty::VOID);
            if arrives && g.pred(w(x)).is_empty() && !registration[x] {
                fresh[x] = true;
                work.push(w(x));
            }
        }
        while let Some(x) = work.pop() {
            for &y in g.succ(x) {
                steps += 1;
                let y = y as usize;
                if !fresh[y] && !registration[y] {
                    fresh[y] = true;
                    work.push(w(y));
                }
            }
        }
        // Registered: back from each registration over the same edges.
        let mut registered = registration;
        work.extend((n..nodes).filter(|&x| registered[x]).map(w));
        while let Some(x) = work.pop() {
            for &y in g.pred(x) {
                steps += 1;
                if !std::mem::replace(&mut registered[y as usize], true) {
                    work.push(y);
                }
            }
        }
        crate::work::cleanup_provenance(steps);
        (n..nodes).map(|x| !fresh[x] || registered[x]).collect()
    }
}

/// The value graph's edges: where each value goes on whole.
fn value_edges(b: &Body, cx: &Uses, local: impl Fn(LocalId) -> u32) -> Vec<(u32, u32)> {
    let mut edges = Vec::new();
    for i in 0..b.len() {
        // A whole read of a local takes the local's value.
        if b.tags[i] == Tag::Read
            && let Some((l, true)) = local_of(b, b.data[i][0])
        {
            edges.push((local(l), w(i)));
        }
        for &(u, role) in &cx.users[i] {
            let k = u as usize;
            let to = match (b.tags[k], role) {
                (Tag::Coerce, _) if b.row_adaptation(k).is_none() => u,
                (Tag::Store, Role::Consume) => match local_of(b, b.data[k][0]) {
                    Some((h, true)) => local(h),
                    _ => continue,
                },
                (Tag::Break, Role::Consume) => match b.label_inst.get(b.data[k][0] as usize) {
                    Some(&target) if target != NONE => target,
                    _ => continue,
                },
                // A block's value is the value of the instruction that
                // runs it; a sub-body's root block gives it to the caller.
                (_, Role::Tail) => match cx.topo.owner[k] {
                    NONE => continue,
                    owner => owner,
                },
                _ => continue,
            };
            edges.push((w(i), to));
        }
    }
    edges
}
