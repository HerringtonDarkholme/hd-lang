//! Batch rule 5's branch-only arms and rule 6's value arms. Removing a
//! conditional never deletes a target of the kept arm: collect target use
//! once, then remap relative depths with a prefix of removed labels. Nested
//! rewrites share the same compaction.

use super::{Func, I, Ins, Remap};
use crate::module::WasmVal as _;
use hd_base::SliceSort as _;
use wasm_encoder::BlockType;

/// Rule 6 at every site of `sites` in one rebuild: `if; A; local.set x;
/// else; B; local.set x; end; local.get x`, where `x` is a local past the
/// parameters read once and written twice and no branch targets the `if`,
/// becomes `if (result t); A; else; B; end`. A rewrite keeps every label,
/// so no branch depth moves, and changes only `x`'s counts, which belong to
/// its site alone: the sites that hold in this body hold together, and
/// their edits never share an instruction.
///
/// Cost: one pass for the local counts, one test per site and one
/// rebuild, linear in the body. Rewriting one site per pass over the body was
/// quadratic in the number of value `if`s, nested (#1905, #1913) or not.
pub(super) fn value_arms(
    f: &mut Func,
    np: u32,
    sites: &[(usize, Option<usize>, usize, bool)],
) -> bool {
    let (reads, writes) = super::counts(f);
    // Each rewrite's `if` and its result type, and the three instructions it drops.
    let mut edits = Vec::new();
    for &(start, otherwise, end, targeted) in sites {
        crate::work::control(1);
        let b = &f.body;
        let (Ins::Op(I::If(BlockType::Empty)), Some(otherwise)) = (&b[start], otherwise) else {
            continue;
        };
        if let (
            Some(Ins::Op(I::LocalSet(x))),
            Some(Ins::Op(I::LocalSet(y))),
            Some(Ins::Op(I::LocalGet(z))),
        ) = (b.get(otherwise - 1), b.get(end - 1), b.get(end + 1))
            && x == y
            && y == z
            && *x >= np
            && reads[*x as usize] == 1
            && writes[*x as usize] == 2
            && !targeted
        {
            let t = f.locals[(*x - np) as usize].wasm();
            edits.push((start, Some((t, otherwise, end))));
            edits.extend([otherwise - 1, end - 1, end + 1].map(|at| (at, None)));
        }
    }
    if edits.is_empty() {
        return false;
    }
    edits.sort_stable_by_key(|&(at, _)| at);
    let body = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(body.len() - edits.len() * 3 / 4);
    let mut origins = Remap::new(f.origins.as_deref());
    let mut next = edits.into_iter().peekable();
    for (at, ins) in body.into_iter().enumerate() {
        crate::work::control(1);
        match next.next_if(|&(edit, _)| edit == at) {
            Some((_, Some((t, otherwise, end)))) => {
                let origin = origins
                    .first(at..at + 1)
                    .or_else(|| origins.first(otherwise - 1..otherwise))
                    .or_else(|| origins.first(end - 1..end))
                    .or_else(|| origins.first(end + 1..end + 2));
                out.push(Ins::Op(I::If(BlockType::Result(t))));
                origins.repeat(origin, 1);
            }
            Some((_, None)) => {}
            None => {
                out.push(ins);
                origins.copy(at..at + 1);
            }
        }
    }
    f.body = out;
    origins.finish(f);
    true
}

/// Rule 5 at every site of `sites` in one rebuild: `if A else br N end`
/// is `i32.eqz; br_if N-1; A` unless `A` runs on and the `br` stays in
/// the innermost loop around the `if` ([`stays_in_loop`]), and `if br N
/// else A end` (or no `else`) is `br_if N-1; A`.
///
/// Cost: one test per site, one pass each way for the loop test when an
/// `else` arm is a `br` and its `then` arm is not, and one rebuild:
/// linear in the body.
pub fn run(f: &mut Func, sites: &[(usize, Option<usize>, usize, bool)]) -> bool {
    // Each site's `else` arm and `then` arm, where one is a lone `br`
    // out of the `if`: its position and depth.
    let lone = |arm: std::ops::Range<usize>| match &f.body[arm.clone()] {
        [Ins::Op(I::Br(depth))] if *depth >= 1 => Some((arm.start, *depth)),
        _ => None,
    };
    let candidates: Vec<_> = sites
        .iter()
        .filter_map(|&(start, otherwise, end, targeted)| {
            crate::work::control(1);
            if targeted || !matches!(f.body[start], Ins::Op(I::If(BlockType::Empty))) {
                return None;
            }
            let then = start + 1..otherwise.unwrap_or(end);
            // Whether the `then` arm reaches its end: it is empty, or its
            // last instruction is no unconditional jump.
            let runs_on = !matches!(
                f.body[then.clone()].last(),
                Some(Ins::Op(
                    I::Br(_) | I::BrTable(..) | I::Return | I::Unreachable
                ))
            );
            let then = lone(then);
            let other = otherwise.and_then(|e| lone(e + 1..end));
            (then.is_some() || other.is_some())
                .then_some((start, otherwise, end, other, then, runs_on))
        })
        .collect();
    // Only an `if A else br N end` whose `A` runs on needs the loop test.
    let stays = if candidates.iter().any(|c| c.5 && c.3.is_some()) {
        stays_in_loop(
            &f.body,
            candidates
                .iter()
                .filter_map(|c| c.5.then_some((c.0, c.3?.1))),
        )
    } else {
        Vec::new()
    };
    // The `else` arm's `br` first, unless it stays in the loop while the
    // `then` arm runs on; then the `then` arm's.
    let plans: Vec<_> = candidates
        .into_iter()
        .filter_map(|(start, otherwise, end, other, then, runs_on)| {
            crate::work::control(1);
            match (other, then) {
                (Some((exit, depth)), _) if !(runs_on && stays[start]) => {
                    Some((start, otherwise, end, exit, depth, true))
                }
                (None, Some((exit, depth))) => Some((start, otherwise, end, exit, depth, false)),
                _ => None,
            }
        })
        .collect();
    if plans.is_empty() {
        return false;
    }
    let mut replace = vec![None; f.body.len()];
    let mut gone = vec![false; f.body.len()];
    for (start, otherwise, end, exit, depth, negate) in plans {
        crate::work::control(1);
        replace[start] = Some((depth, negate, exit));
        gone[start] = true;
        gone[exit] = true;
        gone[end] = true;
        if let Some(otherwise) = otherwise {
            gone[otherwise] = true;
        }
    }
    let body = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(body.len());
    let mut origins = Remap::new(f.origins.as_deref());
    // Prefix entry 0 is outside every explicit label, the function target.
    let mut removed = vec![0u32];
    for (at, ins) in body.into_iter().enumerate() {
        crate::work::control(1);
        if matches!(ins, Ins::Op(I::Block(_) | I::Loop(_) | I::If(_))) {
            removed.push(removed[removed.len() - 1] + u32::from(gone[at]));
        }
        let depth = |d: u32| {
            let open = removed.len() - 1;
            d - (removed[open] - removed[open.saturating_sub(d as usize)])
        };
        if let Some((d, negate, exit)) = replace[at] {
            let origin = origins
                .first(at..at + 1)
                .or_else(|| origins.first(exit..exit + 1));
            if negate {
                out.push(Ins::Op(I::I32Eqz));
            }
            out.push(Ins::Op(I::BrIf(depth(d))));
            origins.repeat(origin, usize::from(negate) + 1);
        } else if !gone[at] {
            out.push(super::relabel(f, ins, depth));
            origins.copy(at..at + 1);
        }
        if matches!(ins, Ins::Op(I::End)) {
            removed.pop();
        }
    }
    f.body = out;
    origins.finish(f);
    true
}

/// Where the code at a position goes first, read along its fall-through
/// path, relative to the innermost loop around it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// It branches back to that loop's header.
    Back,
    /// It leaves that loop: a branch out, a `return`, a trap, or the
    /// loop's own `end`.
    Leaves,
    /// It enters another loop or a branch table first.
    Unknown,
}

/// For each `if A else br N end` of `sites`, given by its position and
/// `N`, whether `br N` targets a `block` or an `if` inside the innermost
/// loop around the `if` whose code goes on to that loop's backedge,
/// indexed by the `if`'s position: then both arms meet before the
/// backedge.
///
/// Rule 5 keeps such an `if`. Cranelift lays out a function's blocks in
/// the reverse postorder of a depth-first walk that visits a branch's
/// first successor first (`DominatorTree::compute_spanning_tree`,
/// `BlockLoweringOrder::new`): the second successor's own code follows
/// the branch, and the first successor's comes last, next to where the
/// two meet. An `if`'s first successor is its `then` arm: `A` falls
/// through to the join, and the `else` arm's code sits between the test
/// and `A`. A `br_if`'s first successor is its target, so `i32.eqz;
/// br_if` puts the target's code between `A` and the join, and `A`, the
/// arm that continues, ends in a jump over it on every round (#3040).
/// Where the `br`'s code leaves the loop instead, the two never meet
/// there: the `br_if`'s target comes after the loop, `A` follows the
/// test, and the shorter `br_if` stays. A `br` in no loop does too. LLVM's
/// `MachineBlockPlacement` chooses such a layout from branch
/// probabilities, which hd's Wasm does not carry.
///
/// Cost: one pass over the body forward for its labels, one backward for
/// each position's [`Fate`], each instruction once.
fn stays_in_loop(body: &[Ins], sites: impl Iterator<Item = (usize, u32)>) -> Vec<bool> {
    let n = body.len();
    let mut depth_at = vec![None; n];
    for (start, depth) in sites {
        crate::work::control(1);
        depth_at[start] = Some(depth);
    }
    // Each opener's `end`, each `else`'s `if`, each `end`'s opener, each
    // branch's target opener (`None` for the function's label), and the
    // innermost loop around each position (`usize::MAX` for none).
    let mut end = vec![usize::MAX; n];
    let mut opener = vec![usize::MAX; n];
    let mut target = vec![None; n];
    let mut inner = vec![usize::MAX; n];
    let mut sites = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut loops: Vec<usize> = Vec::new();
    for (at, ins) in body.iter().enumerate() {
        crate::work::control(1);
        inner[at] = loops.last().copied().unwrap_or(usize::MAX);
        // Other instructions open, close and name no label.
        if let Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) = ins {
            if let Some(depth) = depth_at[at] {
                // The `br`'s target, from inside the `if`'s own label.
                let target = (open.len() + 1)
                    .checked_sub(depth as usize + 1)
                    .and_then(|k| open.get(k).copied());
                sites.push((at, target));
            }
            open.push(at);
            if matches!(ins, Ins::Op(I::Loop(_))) {
                loops.push(at);
            }
        } else if let (Ins::Op(I::Else), Some(&start)) = (ins, open.last()) {
            opener[at] = start;
        } else if let Ins::Op(I::End) = ins
            && let Some(start) = open.pop()
        {
            end[start] = at;
            opener[at] = start;
            if loops.last() == Some(&start) {
                loops.pop();
            }
        } else if let Ins::Op(I::Br(d)) = ins {
            target[at] = open.len().checked_sub(*d as usize + 1).map(|k| open[k]);
        }
    }
    // Every move below goes forward, so one backward pass settles each
    // position from those after it. A branch to a label around the
    // innermost loop leaves it; openers are positions, so an outer one
    // is smaller.
    let mut fate = vec![Fate::Leaves; n + 1];
    for at in (0..n).rev() {
        crate::work::control(1);
        let next = |to: usize| {
            fate.get(to.wrapping_add(1))
                .copied()
                .unwrap_or(Fate::Leaves)
        };
        fate[at] = match body[at] {
            Ins::Op(I::Loop(_) | I::BrTable(..)) => Fate::Unknown,
            Ins::Op(I::Return | I::Unreachable) => Fate::Leaves,
            Ins::Op(I::End) if opener[at] != usize::MAX && opener[at] == inner[at] => Fate::Leaves,
            // The `then` arm falls past its `else` to the `if`'s `end`.
            Ins::Op(I::Else) => match end.get(opener[at]) {
                Some(&e) => next(e),
                None => Fate::Unknown,
            },
            Ins::Op(I::Br(_)) => match target[at] {
                Some(t) if t == inner[at] => Fate::Back,
                Some(t) if inner[at] != usize::MAX && t > inner[at] => next(end[t]),
                _ => Fate::Leaves,
            },
            _ => fate[at + 1],
        };
    }
    let mut stays = vec![false; n];
    for (at, target) in sites {
        crate::work::control(1);
        if let Some(t) = target
            && inner[at] != usize::MAX
            && t > inner[at]
            && !matches!(body[t], Ins::Op(I::Loop(_)))
        {
            stays[at] = fate[end[t] + 1] == Fate::Back;
        }
    }
    stays
}
