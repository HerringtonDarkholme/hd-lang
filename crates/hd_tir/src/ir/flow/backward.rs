//! Backward generated/keep dataflow. Structural control builds edges once;
//! loop convergence schedules predecessors instead of re-entering children.

use hd_base::HashMap;
use std::collections::VecDeque;

use super::{Backward, Flow, Role, charge, operands};
use crate::ir::{Body, NONE, Ref, Tag, halts};

#[derive(Clone, Copy)]
enum Action {
    None,
    /// A block's start, which observes and changes nothing.
    Enter(u32),
    Stmt(u32),
    Finish(u32),
    Tail(u32),
    /// A root block's end, where its sub-body is left.
    End(u32),
}

enum Task {
    Block(u32, Option<u32>),
    Inst(u32, Option<u32>),
    Finish(u32),
}

/// Nearly every action falls through to just one successor. As in
/// LLVM `SmallVector`, keep that edge inline and spill only at a fork.
/// Cost: amortized O(1) per edge, no heap allocation per straight-line
/// action. The slice keeps branch order (including repeated targets).
#[derive(Default)]
enum Edges {
    #[default]
    Empty,
    One(usize),
    Many(Vec<usize>),
}

impl Edges {
    fn push(&mut self, to: usize) {
        match self {
            Self::Empty => *self = Self::One(to),
            Self::One(first) => *self = Self::Many(vec![*first, to]),
            Self::Many(rest) => rest.push(to),
        }
    }

    fn slice(&self) -> &[usize] {
        match self {
            Self::Empty => &[],
            Self::One(to) => std::slice::from_ref(to),
            Self::Many(rest) => rest,
        }
    }
}

#[derive(Default)]
struct Graph {
    index: Vec<usize>,
    visited: Vec<bool>,
    outside: HashMap<u32, usize>,
    actions: Vec<Action>,
    next: Vec<Edges>,
    catalog: Vec<usize>,
}

impl Graph {
    fn known(&self, x: u32) -> Option<usize> {
        match self.index.get(x as usize) {
            Some(&usize::MAX) => None,
            Some(&node) => Some(node),
            None => self.outside.get(&x).copied(),
        }
    }

    fn node(&mut self, b: &Body, x: u32) -> usize {
        if let Some(node) = self.known(x) {
            return node;
        }
        let node = self.actions.len();
        let block = b.tags.get(x as usize) == Some(&Tag::Block);
        self.actions.extend(if block {
            [Action::Enter(x), Action::None]
        } else {
            [Action::Finish(x), Action::Stmt(x)]
        });
        self.next.extend([Edges::Empty, Edges::Empty]);
        if !block {
            self.next[node].push(node + 1);
        }
        if let Some(slot) = self.index.get_mut(x as usize) {
            *slot = node;
        } else {
            // Malformed targets must not size the dense table.
            self.outside.insert(x, node);
        }
        node
    }

    fn build(&mut self, b: &Body, roots: &[u32], tasks: &mut Vec<Task>) {
        // Cost: initialize the index once per body, then reset only
        // entries touched by the previous sub-body. Walking many closures
        // must not clear a whole body's worth of slots for each one.
        // Enter and Stmt keep their keys even when ToArm suppresses Finish.
        for &action in &self.actions {
            if let Action::Enter(x) | Action::Stmt(x) = action
                && let Some(slot) = self.index.get_mut(x as usize)
            {
                *slot = usize::MAX;
                self.visited[x as usize] = false;
            }
        }
        self.index.resize(b.len(), usize::MAX);
        self.visited.resize(b.len(), false);
        self.outside = HashMap::default();
        self.actions.clear();
        self.next.clear();
        self.catalog.clear();
        let graph = self;
        tasks.clear();
        tasks.extend(roots.iter().rev().map(|&r| Task::Block(r, None)));
        while let Some(task) = tasks.pop() {
            charge(1);
            match task {
                Task::Finish(x) => {
                    let node = graph.node(b, x);
                    graph.catalog.push(node);
                }
                Task::Block(blk, arms) => {
                    let i = blk as usize;
                    if b.tags.get(i) != Some(&Tag::Block)
                        || std::mem::replace(&mut graph.visited[i], true)
                    {
                        continue;
                    }
                    let node = graph.node(b, blk);
                    if roots.contains(&blk) {
                        graph.actions[node + 1] = Action::End(blk);
                    }
                    graph.catalog.push(node + 1);
                    tasks.push(Task::Finish(blk));
                    let tail = b.data[i][1];
                    let mut end = node + 1;
                    if tail != NONE && Ref(tail).as_inst().is_some() {
                        end = graph.actions.len();
                        graph.actions.push(Action::Tail(tail));
                        graph.next.push(Edges::One(node + 1));
                        graph.catalog.push(end);
                    }
                    for &x in b.record(b.data[i][0]).iter().rev() {
                        if b.tags[x as usize] != Tag::Block {
                            let inst = graph.node(b, x);
                            graph.next[inst + 1].push(end);
                            end = inst;
                        }
                    }
                    graph.next[node].push(end);
                    for &x in b.record(b.data[i][0]) {
                        if b.tags[x as usize] != Tag::Block {
                            tasks.push(Task::Inst(x, arms));
                        }
                    }
                }
                Task::Inst(x, arms) => {
                    let i = x as usize;
                    let node = graph.node(b, x);
                    let [p, w] = b.data[i];
                    graph.catalog.push(node + 1);
                    tasks.push(Task::Finish(x));
                    match b.tags[i] {
                        Tag::If => {
                            let r = b.record(w);
                            let children = [0, 1].map(|k| r.get(k).copied().unwrap_or(NONE));
                            graph.branches(b, x, &children);
                            for child in children.into_iter().rev() {
                                tasks.push(Task::Block(child, arms));
                            }
                        }
                        Tag::And | Tag::Or => {
                            graph.branches(b, x, &[w, NONE]);
                            tasks.push(Task::Block(w, arms));
                        }
                        Tag::With | Tag::RefDyn | Tag::Scope => {
                            let child = if b.tags[i] == Tag::With { w } else { p };
                            graph.branches(b, x, &[child]);
                            tasks.push(Task::Block(child, arms));
                        }
                        Tag::Loop => {
                            graph.next[node] = Edges::Empty;
                            if b.tags.get(p as usize) == Some(&Tag::Block) {
                                let child = graph.node(b, p);
                                graph.next[node].push(child);
                                graph.next[child + 1].push(child);
                            }
                            tasks.push(Task::Block(p, arms));
                        }
                        Tag::Match => {
                            let r = b.record(w);
                            if let Some((&decision, children)) = r.split_first() {
                                graph.next[node] = Edges::Empty;
                                if b.tags.get(decision as usize) == Some(&Tag::Block) {
                                    let decision = graph.node(b, decision);
                                    graph.next[node].push(decision);
                                }
                                for &child in children {
                                    let child = graph.node(b, child);
                                    graph.next[child + 1].push(node + 1);
                                }
                                tasks.push(Task::Block(decision, Some(x)));
                                for &child in children.iter().rev() {
                                    tasks.push(Task::Block(child, arms));
                                }
                            }
                        }
                        Tag::SwitchTag | Tag::SwitchInt => {
                            let children: Vec<_> = super::cases(b, w).collect();
                            graph.branches(b, x, &children);
                            for child in children.into_iter().rev() {
                                tasks.push(Task::Block(child, arms));
                            }
                        }
                        Tag::Guard => {
                            graph.branches(b, x, b.record(w));
                            let children = std::mem::take(&mut graph.next[node]);
                            if b.tags.get(p as usize) == Some(&Tag::Block) {
                                let child = graph.node(b, p);
                                graph.next[node].push(child);
                                for &to in children.slice() {
                                    graph.next[child + 1].push(to);
                                }
                            } else {
                                graph.next[node] = children;
                            }
                            tasks.push(Task::Block(p, arms));
                            for &child in b.record(w).iter().rev() {
                                tasks.push(Task::Block(child, arms));
                            }
                        }
                        Tag::Break | Tag::Continue => {
                            graph.next[node + 1] = Edges::Empty;
                            if let Some(&target) = b.label_inst.get(p as usize) {
                                if b.tags[i] == Tag::Continue {
                                    if b.tags.get(target as usize) == Some(&Tag::Loop) {
                                        let body = b.data[target as usize][0];
                                        if b.tags.get(body as usize) == Some(&Tag::Block) {
                                            let to = graph.node(b, body);
                                            graph.next[node + 1].push(to);
                                        }
                                    }
                                } else if (target as usize) < b.len() {
                                    let to = graph.node(b, target);
                                    graph.next[node + 1].push(to + 1);
                                }
                            }
                        }
                        // A point's cancel exit leaves after its operands,
                        // before its value is made (`pkg.own.scopes`).
                        tag if tag.is_await() => {
                            if halts(b, x) {
                                graph.next[node + 1] = Edges::Empty;
                            }
                            if let Some(c) = b.cancel_block(x) {
                                let to = graph.node(b, c);
                                graph.next[node].push(to);
                                tasks.push(Task::Block(c, arms));
                            }
                        }
                        Tag::ToArm => {
                            graph.actions[node] = Action::None;
                            graph.next[node + 1] = Edges::Empty;
                            if let Some(owner) = arms {
                                let r = b.record(b.data[owner as usize][1]);
                                if let Some(&arm) = r.get(p as usize + 1) {
                                    let to = graph.node(b, arm);
                                    graph.next[node + 1].push(to);
                                }
                            }
                        }
                        // A `Return` that leaves through its exit chain
                        // runs the chain's nodes first (`Body::exit_tree`),
                        // each linked once: a node already in the graph
                        // has its way on.
                        Tag::Return if b.exits.binary_search_by_key(&x, |r| r.0).is_ok() => {
                            graph.next[node + 1] = Edges::Empty;
                            let mut from = node + 1;
                            for blk in b.exit_chain(x) {
                                let known = graph.known(blk).is_some();
                                let to = graph.node(b, blk);
                                if !graph.next[from].slice().contains(&to) {
                                    graph.next[from].push(to);
                                }
                                if known {
                                    break;
                                }
                                tasks.push(Task::Block(blk, arms));
                                from = to + 1;
                            }
                        }
                        _ if halts(b, x) => graph.next[node + 1] = Edges::Empty,
                        _ => {}
                    }
                }
            }
        }
    }

    fn branches(&mut self, b: &Body, x: u32, children: &[u32]) {
        let node = self.node(b, x);
        self.next[node] = Edges::Empty;
        for &child in children {
            if b.tags.get(child as usize) == Some(&Tag::Block) {
                let child = self.node(b, child);
                self.next[node].push(child);
                self.next[child + 1].push(node + 1);
            } else {
                self.next[node].push(node + 1);
            }
        }
    }

    fn apply<A: Backward>(&self, node: usize, b: &Body, s: &mut Flow, a: &mut A, at: usize) {
        charge(1);
        match self.actions[node] {
            Action::None => {}
            Action::Enter(blk) => a.enter(b, blk, &mut s.arena, at),
            Action::Stmt(x) => a.stmt(b, x, &mut s.arena, at),
            Action::Tail(v) => a.uses(b, v, &mut s.arena, at),
            Action::End(blk) => a.end(b, blk, &mut s.arena, at),
            Action::Finish(x) => {
                a.ran(b, x, &mut s.arena, at);
                let mut ops = std::mem::take(&mut s.ops);
                operands(b, x as usize, &mut ops);
                for op in &ops {
                    if op.role != Role::Dropped && op.role != Role::Tail {
                        a.uses(b, op.value, &mut s.arena, at);
                    }
                }
                s.ops = ops;
                a.reads(b, x, &mut s.arena, at);
            }
        }
    }
}

/// Straight-line actions coalesce only when adjacent in the lexical backward
/// order. This keeps scope callbacks balanced while storing bitsets at control
/// boundaries, rather than at every instruction.
#[derive(Default)]
struct Blocks {
    actions: Vec<std::ops::Range<usize>>,
    next: Vec<Edges>,
    incoming: Vec<usize>,
    group: Vec<usize>,
}

impl Blocks {
    fn build(&mut self, graph: &Graph) {
        let Self {
            actions,
            next,
            incoming,
            group,
        } = self;
        incoming.clear();
        incoming.resize(graph.actions.len(), 0);
        for edges in &graph.next {
            for &to in edges.slice() {
                incoming[to] += 1;
            }
        }
        actions.clear();
        group.clear();
        group.resize(graph.actions.len(), usize::MAX);
        // Each group is a contiguous slice of the existing catalog.
        for (i, &node) in graph.catalog.iter().enumerate() {
            charge(1);
            if let Some(last) = actions.last_mut()
                && let [to] = graph.next[node].slice()
                && *to == graph.catalog[i - 1]
                && incoming[*to] == 1
            {
                last.end += 1;
            } else {
                actions.push(i..i + 1);
            }
            group[node] = actions.len() - 1;
        }
        // A malformed jump outside these roots has no transfer.
        for slot in group.iter_mut() {
            if *slot == usize::MAX {
                *slot = actions.len();
                actions.push(0..0);
            }
        }
        next.clear();
        for range in actions {
            let mut edges = Edges::Empty;
            if let Some(&last) = graph.catalog[range.clone()].first() {
                for &to in graph.next[last].slice() {
                    edges.push(group[to]);
                }
            }
            next.push(edges);
        }
    }
}

/// Owned by the worker's Flow. Retain the linear buffers, not the
/// potentially much larger block-by-word matrices of a previous body.
#[derive(Default)]
pub(super) struct Scratch {
    graph: Graph,
    blocks: Blocks,
    tasks: Vec<Task>,
    stack: Vec<(usize, bool)>,
}

pub(super) fn run<A: Backward>(b: &Body, s: &mut Flow, a: &mut A, roots: &[u32]) {
    s.reset(b);
    s.arena.free(0);
    let mut buffers = s.backward.take().unwrap_or_default();
    let Scratch {
        graph,
        blocks,
        tasks,
        stack,
    } = &mut *buffers;
    graph.build(b, roots, tasks);
    blocks.build(graph);
    let words = s.arena.words;
    let count = blocks.actions.len();
    #[cfg(test)]
    super::work::storage(3 * count * words * size_of::<u64>());
    let mut generated = vec![0u64; count * words];
    let mut keep = generated.clone();
    let scratch = s.arena.alloc(None);
    // Each callback's transfer is generated/keep: its observations are disabled
    // during these probes, preserving lexical scope state on both passes.
    for (ones, rows) in [(false, &mut generated), (true, &mut keep)] {
        a.recording(false);
        for (node, actions) in blocks.actions.iter().enumerate() {
            charge(2 * words);
            s.arena
                .row_mut(scratch)
                .fill(if ones { u64::MAX } else { 0 });
            for &action in &graph.catalog[actions.clone()] {
                graph.apply(action, b, s, a, scratch);
            }
            rows[node * words..(node + 1) * words].copy_from_slice(s.arena.row(scratch));
        }
    }
    let mut predecessors = vec![Vec::new(); count];
    for (node, next) in blocks.next.iter().enumerate() {
        for &to in next.slice() {
            predecessors[to].push(node);
        }
    }
    let mut postorder = Vec::with_capacity(count);
    let mut seen = vec![false; count];
    for root in 0..count {
        stack.push((root, false));
        while let Some((node, exit)) = stack.pop() {
            if exit {
                postorder.push(node);
                continue;
            }
            if std::mem::replace(&mut seen[node], true) {
                continue;
            }
            stack.push((node, true));
            for &to in blocks.next[node].slice() {
                if !seen[to] {
                    stack.push((to, false));
                }
            }
        }
    }
    let mut queue = VecDeque::from(postorder);
    let mut queued = vec![true; count];
    let mut live = vec![0u64; count * words];
    while let Some(node) = queue.pop_front() {
        queued[node] = false;
        let mut changed = false;
        for word in 0..words {
            charge(1 + blocks.next[node].slice().len());
            let out = blocks.next[node]
                .slice()
                .iter()
                .fold(0, |out, &to| out | live[to * words + word]);
            let at = node * words + word;
            let value = generated[at] | (out & keep[at]);
            changed |= live[at] != value;
            live[at] = value;
        }
        if changed {
            for &before in &predecessors[node] {
                if !std::mem::replace(&mut queued[before], true) {
                    queue.push_back(before);
                }
            }
        }
    }
    a.recording(true);
    for (node, actions) in blocks.actions.iter().enumerate() {
        s.arena.clear(scratch);
        for &to in blocks.next[node].slice() {
            charge(words);
            for (dst, src) in s
                .arena
                .row_mut(scratch)
                .iter_mut()
                .zip(&live[to * words..(to + 1) * words])
            {
                *dst |= *src;
            }
        }
        for &action in &graph.catalog[actions.clone()] {
            graph.apply(action, b, s, a, scratch);
        }
    }
    s.arena.free(0);
    s.backward = Some(buffers);
}

#[cfg(test)]
mod tests {
    use super::{Edges, Graph};
    use crate::ir::{BodyKind, ReadMode, TirBuilder, VerifyError, local_flags};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    #[test]
    fn straight_line_graph_keeps_all_successors_inline() -> Result<(), Vec<VerifyError>> {
        let mut graph = Graph::default();
        for size in [10, 1000, 10] {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let root = b.open_block();
            let local = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, n);
            for _ in 0..size {
                b.get(local, ReadMode::Copy, Ty::BOOL, n);
            }
            let root = b.close_block(root, None, Ty::VOID, n);
            let body = b.finish(root, &[])?;
            let ((), visits) =
                super::super::work::measure(|| graph.build(&body, &body.sub_root, &mut Vec::new()));
            assert_eq!(visits, 2 * size + 2);
            assert_eq!(graph.next.len(), visits);
            assert!(
                graph
                    .next
                    .iter()
                    .all(|edges| !matches!(edges, Edges::Many(_)))
            );
        }
        Ok(())
    }
}
