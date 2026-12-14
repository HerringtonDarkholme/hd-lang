//! First-trip peeling for loads whose address is stable, but may be
//! invalid on entry. Like LLVM `LoopPeel.cpp`'s
//! `peelToTurnInvariantLoadsDereferenceable`, require the load to dominate
//! the backedge and no intervening writes. Keep the original guards,
//! including their order and the zero-trip exit, in the first copy.
//! The former backedge exits an empty-result block into the remainder.
//! All other branch depths are unchanged. Cache at the original load,
//! never by speculating through an unchecked address.
//!
//! Innermost loops are disjoint. Three scans of each, one rebuild. Each
//! expression walk is bounded by `OPERAND_REACH`. No retry or nesting
//! multiplier. O(instructions + branch targets + locals) time and space.
use super::{
    Arity, Func, I, Ins, Remap, ZeroEdges,
    bounds::{Structure, writes_memory},
    operand_start, zero_edges,
};
use crate::module::{HEAP, Val};
use hd_base::HashSet;
use wasm_encoder::BlockType::Empty;

struct Load {
    start: usize,
    at: usize,
    ty: Val,
}

struct Peel {
    start: usize,
    end: usize,
    loads: Vec<Load>,
}

fn plan(
    f: &Func,
    arity: &Arity,
    s: &Structure,
    edges: &[ZeroEdges],
    start: usize,
    visit: &mut impl FnMut(),
) -> Option<Peel> {
    let b = &f.body;
    let end = s.end[start];
    if end <= start + 1
        || s.loops[end] != s.loops[start] + 1
        || !matches!(b[end - 1], Ins::Op(I::Br(0)))
    {
        return None;
    }
    let depth = s.depth[start] + 1;
    let mut writes = HashSet::default();
    let mut multiple = HashSet::default();
    for i in start + 1..end - 1 {
        visit();
        let blocked = match b[i] {
            Ins::Op(I::Br(n) | I::BrIf(n)) => n as usize == s.depth[i] - depth,
            Ins::LoadAll
            | Ins::Op(
                I::BrTable(..) | I::AtomicFence | I::I32AtomicLoad(_) | I::I64AtomicLoad(_),
            ) => true,
            Ins::Op(I::LocalSet(x) | I::LocalTee(x)) => {
                if !writes.insert(x) {
                    multiple.insert(x);
                }
                false
            }
            ins => writes_memory(&ins) && !matches!(b[i + 1], Ins::Op(I::Unreachable)),
        };
        if blocked {
            return None;
        }
    }
    // Cutting the only backedge leaves a DAG in instruction order.
    // A row dominates the latch iff it reaches it and no forward edge
    // on a path to the latch skips over it. A branch to an exit cannot
    // bypass initialization and then start another iteration.
    let mut reaches = vec![false; end - start];
    reaches[end - 1 - start] = true;
    for i in (start + 1..end - 1).rev() {
        let mut live = false;
        edges[i].each(i + 1, |to| {
            visit();
            live |= to > i && to < end && reaches[to - start];
        });
        reaches[i - start] = live;
    }
    if !reaches[1] {
        return None;
    }
    let mut bypass = 0;
    let mut stable = HashSet::default();
    let mut loads = Vec::new();
    for i in start + 1..end - 1 {
        visit();
        if !reaches[i - start] {
            continue;
        }
        let skipped = i < bypass;
        edges[i].each(i + 1, |to| {
            visit();
            if to > i && to < end && reaches[to - start] {
                bypass = bypass.max(to);
            }
        });
        if skipped {
            continue;
        }
        let ty = match b[i] {
            Ins::Op(I::LocalSet(x) | I::LocalTee(x)) if !multiple.contains(&x) => None,
            Ins::Op(
                I::I32Load(m)
                | I::I32Load8U(m)
                | I::I32Load8S(m)
                | I::I32Load16S(m)
                | I::I32Load16U(m),
            ) if m.memory_index == HEAP => Some(Val::I32),
            Ins::Op(I::I64Load(m)) if m.memory_index == HEAP => Some(Val::I64),
            Ins::Op(I::F32Load(m)) if m.memory_index == HEAP => Some(Val::F32),
            Ins::Op(I::F64Load(m)) if m.memory_index == HEAP => Some(Val::F64),
            _ => continue,
        };
        let Some(first) = operand_start(b, i, arity, &f.symbols) else {
            continue;
        };
        if first <= start
            || !b[first..i].iter().all(|op| {
                visit();
                match *op {
                    Ins::Op(I::LocalGet(x)) => !writes.contains(&x) || stable.contains(&x),
                    Ins::Op(I::I32Const(_) | I::I32Mul | I::I32Add | I::I32Sub | I::I32Shl) => true,
                    _ => false,
                }
            })
        {
            continue;
        }
        if let Some(ty) = ty {
            loads.push(Load {
                start: first,
                at: i,
                ty,
            });
        } else if let Ins::Op(I::LocalSet(x) | I::LocalTee(x)) = b[i] {
            stable.insert(x);
        }
    }
    (!loads.is_empty()).then_some(Peel { start, end, loads })
}

pub fn run(f: &mut Func, arity: &Arity, visit: &mut impl FnMut()) -> bool {
    if !f.body.iter().any(|i| matches!(i, Ins::Op(I::Loop(Empty)))) {
        return false;
    }
    let Some(s) = Structure::new(&f.body, visit) else {
        return false;
    };
    let Some(edges) = zero_edges(&f.body, &f.labels) else {
        return false;
    };
    let mut plans = Vec::new();
    for (at, ins) in f.body.iter().enumerate() {
        visit();
        if matches!(ins, Ins::Op(I::Loop(Empty)))
            && let Some(p) = plan(f, arity, &s, &edges, at, visit)
        {
            plans.push(p);
        }
    }
    if plans.is_empty() {
        return false;
    }
    let source = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(source.len());
    let mut origins = Remap::new(f.origins.as_deref());
    let mut at = 0;
    for p in plans {
        let locals: Vec<_> = p.loads.iter().map(|l| f.local(l.ty)).collect();
        out.extend_from_slice(&source[at..p.start]);
        origins.copy(at..p.start);
        out.push(Ins::Op(I::Block(Empty)));
        origins.copy(p.start..p.start + 1);
        at = p.start + 1;
        for (l, &local) in p.loads.iter().zip(&locals) {
            out.extend_from_slice(&source[at..=l.at]);
            origins.copy(at..l.at + 1);
            out.push(Ins::Op(I::LocalTee(local)));
            origins.copy(l.at..l.at + 1);
            at = l.at + 1;
        }
        // Keep the branch: a backedge may discard stack operands.
        out.extend_from_slice(&source[at..=p.end]);
        origins.copy(at..p.end + 1);
        at = p.start;
        for (l, local) in p.loads.iter().zip(locals) {
            out.extend_from_slice(&source[at..l.start]);
            origins.copy(at..l.start);
            out.push(Ins::Op(I::LocalGet(local)));
            origins.merged(l.start..l.at + 1, 1);
            at = l.at + 1;
        }
    }
    out.extend_from_slice(&source[at..]);
    origins.copy(at..source.len());
    f.body = out;
    origins.finish(f);
    true
}
