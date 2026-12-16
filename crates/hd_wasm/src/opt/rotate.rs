//! Rotate a counted innermost loop when its first trip is proven or
//! when rotation moves a leading invariant bounds panic out of it.
//! Like LLVM `GuardWidening`, require the condition to be available
//! before the loop. Unlike a deopt guard, a panic cannot be speculated.
//! Keep the zero-trip test, then check once before entering the body.
//! As in LLVM `LoopRotationUtils`, put the next test on the backedge.
//! <https://github.com/llvm/llvm-project/blob/main/llvm/lib/Transforms/Scalar/GuardWidening.cpp>
//! <https://github.com/llvm/llvm-project/blob/main/llvm/lib/Transforms/Utils/LoopRotationUtils.cpp>

use super::{Func, I, Ins, Remap, bounds::Structure};
use Ins::Op;
use std::ops::Range;
use wasm_encoder::BlockType::Empty;

struct Plan {
    head: usize,
    latch: usize,
    test: usize,
    guard: Option<Range<usize>>,
    continues: bool,
    redundant: Vec<Range<usize>>,
}

fn condition(body: &[Ins]) -> Option<(u32, u32)> {
    match body {
        [
            Op(I::LocalGet(index)),
            Op(I::LocalGet(len)),
            Op(I::I32GeU),
            Op(I::If(Empty)),
            ..,
        ] => Some((*index, *len)),
        _ => None,
    }
}

// Only cross straight-line setup. A load can trap, but stays in place.
// cost: each preceding run ends at its loop's opening block.
fn starts_at_zero(b: &[Ins], index: u32, visit: &mut impl FnMut()) -> bool {
    for (i, ins) in b.iter().enumerate().rev() {
        visit();
        if matches!(ins, Op(I::LocalSet(x)) if *x == index) {
            return i > 0 && matches!(b[i - 1], Op(I::I32Const(0)));
        }
        if !matches!(
            ins,
            Op(I::LocalGet(_) | I::LocalSet(_) | I::I32Const(_) | I::I32Load(_))
        ) {
            return false;
        }
    }
    false
}

fn nonempty(
    b: &[Ins],
    s: &Structure,
    head: usize,
    test: usize,
    visit: &mut impl FnMut(),
) -> Option<Plan> {
    let [Op(I::LocalGet(index)), Op(I::I32Const(limit)), ..] = &b[test..] else {
        return None;
    };
    if *limit == 0 || !starts_at_zero(&b[..head - 1], *index, visit) {
        return None;
    }
    let latch = s.end[head] - 1;
    let mut continues = false;
    let mut exits = false;
    // A new block around the body makes old continues reach the latch.
    // Only insert it when no outward edge needs its depth adjusted.
    for (i, ins) in b.iter().enumerate().take(latch).skip(test + 4) {
        visit();
        if let Op(I::Br(d) | I::BrIf(d)) = ins {
            let back = s.depth[i] - s.depth[head] - 1;
            continues |= *d as usize == back;
            exits |= *d as usize > back;
        } else if matches!(ins, Op(I::BrTable(..)) | Ins::LoadAll) {
            return None;
        }
    }
    if continues && exits {
        return None;
    }
    Some(Plan {
        head,
        latch,
        test,
        guard: None,
        continues,
        redundant: Vec::new(),
    })
}

fn plan(
    b: &[Ins],
    s: &Structure,
    head: usize,
    test: usize,
    visit: &mut impl FnMut(),
) -> Option<Plan> {
    let end = s.end[head];
    if s.end[head - 1] != end + 1
        || s.loops[end] != s.loops[head + 1]
        || !matches!(b[end - 1], Op(I::Br(0)))
    {
        return None;
    }
    if test == head + 1
        && let Some(p) = guarded(b, s, head, visit)
    {
        return Some(p);
    }
    nonempty(b, s, head, test, visit)
}

fn guarded(b: &[Ins], s: &Structure, head: usize, visit: &mut impl FnMut()) -> Option<Plan> {
    let latch = s.end[head] - 1;
    // Only non-trapping local setup can precede the first check. Its
    // failure arm must not observe this setup or branch to the loop.
    let mut at = head + 5;
    while at < latch
        && matches!(
            b[at],
            Op(I::LocalGet(_)
                | I::LocalSet(_)
                | I::LocalTee(_)
                | I::I32Const(_)
                | I::I32Add
                | I::I32Sub
                | I::I32Mul
                | I::I32Shl)
        )
    {
        visit();
        at += 1;
    }
    let start = at.checked_sub(2)?;
    if start < head + 5 {
        return None;
    }
    let cond = condition(&b[start..latch])?;
    let test = start + 3;
    let stop = s.end[test];
    if !matches!(b[stop - 1], Op(I::Unreachable))
        || !b[test + 1..stop - 1].iter().all(|ins| {
            visit();
            matches!(
                ins,
                Op(I::I32Const(_))
                    | Ins::Static(_)
                    | Ins::TableSlot(_)
                    | Ins::Call(..)
                    | Ins::CallIndirect(..)
            )
        })
    {
        return None;
    }
    // A continue would jump past the relocated header. Reject branch
    // tables here rather than scan a shared target list for each site.
    for (i, ins) in b.iter().enumerate().take(latch).skip(head + 5) {
        visit();
        if matches!(ins, Op(I::LocalSet(x) | I::LocalTee(x)) if *x == cond.0 || *x == cond.1)
            || matches!(ins, Op(I::Br(d) | I::BrIf(d)) if *d as usize == s.depth[i] - s.depth[head] - 1)
            || matches!(ins, Op(I::BrTable(..)) | Ins::LoadAll)
        {
            return None;
        }
    }
    // Passing the first check proves all later copies false, even
    // across stores. Both operands are unchanged Wasm locals.
    let mut redundant = Vec::new();
    at = stop + 1;
    while at < latch {
        visit();
        if condition(&b[at..latch]) == Some(cond) && !s.has_else[at + 3] {
            let next = s.end[at + 3] + 1;
            redundant.push(at..next);
            at = next;
        } else {
            at += 1;
        }
    }
    Some(Plan {
        head,
        latch,
        test: head + 1,
        guard: Some(start..stop + 1),
        continues: false,
        redundant,
    })
}

// Empty blocks can surround the body. The test must still exit to the
// block immediately outside the loop. Each such prefix belongs to one loop.
fn entry_test(b: &[Ins], head: usize, visit: &mut impl FnMut()) -> Option<usize> {
    let mut test = head + 1;
    while matches!(b.get(test), Some(Op(I::Block(Empty)))) {
        visit();
        test += 1;
    }
    match &b[test..] {
        [
            Op(I::LocalGet(_)),
            Op(I::LocalGet(_) | I::I32Const(_)),
            Op(I::I32GeU),
            Op(I::BrIf(d)),
            ..,
        ] if *d as usize == test - head => Some(test),
        _ => None,
    }
}

/// Cost: one header scan, one shared block index, constant passes over
/// disjoint innermost loops and a forward rebuild. O(instructions).
pub fn run(f: &mut Func, visit: &mut impl FnMut()) -> bool {
    let b = &f.body;
    let mut plans = Vec::new();
    let mut structure = None;
    for (i, w) in b.windows(2).enumerate() {
        visit();
        if !matches!(w, [Op(I::Block(Empty)), Op(I::Loop(Empty))]) {
            continue;
        }
        let head = i + 1;
        let Some(test) = entry_test(b, head, visit) else {
            continue;
        };
        if structure.is_none() {
            let Some(s) = Structure::new(b, visit) else {
                return false;
            };
            structure = Some(s);
        }
        if let Some(s) = &structure
            && let Some(p) = plan(b, s, head, test, visit)
        {
            plans.push(p);
        }
    }
    if plans.is_empty() {
        return false;
    }
    let mut out = Vec::with_capacity(b.len());
    let mut origins = Remap::new(f.origins.as_deref());
    let mut cursor = 0;
    for Plan {
        head,
        latch,
        guard,
        test,
        continues,
        redundant,
    } in plans
    {
        out.extend_from_slice(&b[cursor..head]);
        origins.copy(cursor..head);
        if let Some(guard) = guard {
            out.extend_from_slice(&b[test..test + 3]);
            origins.copy(test..test + 3);
            out.push(Op(I::BrIf(0)));
            origins.copy(test + 3..test + 4);
            for range in [guard.clone(), head..test, test + 4..guard.start] {
                out.extend_from_slice(&b[range.clone()]);
                origins.copy(range);
            }
            cursor = guard.end;
        } else {
            out.push(b[head]);
            origins.copy(head..head + 1);
            if continues {
                out.push(Op(I::Block(Empty)));
                origins.copy(head..head + 1);
            }
            out.extend_from_slice(&b[head + 1..test]);
            origins.copy(head + 1..test);
            cursor = test + 4;
        }
        for gone in redundant {
            out.extend_from_slice(&b[cursor..gone.start]);
            origins.copy(cursor..gone.start);
            cursor = gone.end;
        }
        out.extend_from_slice(&b[cursor..latch]);
        origins.copy(cursor..latch);
        if continues {
            // The original branch also discards spare stack operands.
            out.extend([Op(I::Br(0)), Op(I::End)]);
            origins.merged(latch..latch + 1, 2);
        }
        out.extend_from_slice(&b[test..test + 2]);
        origins.copy(test..test + 2);
        // Explicit exit discards any operands the old br 0 discarded.
        out.extend([I::I32LtU, I::BrIf(0), I::Br(1)].map(Op));
        origins.merged(test + 2..test + 4, 3);
        cursor = latch + 1;
    }
    out.extend_from_slice(&b[cursor..]);
    origins.copy(cursor..b.len());
    f.body = out;
    origins.finish(f);
    f.rebuild_callees();
    true
}
