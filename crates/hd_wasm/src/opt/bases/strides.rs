//! Carry an address when a loop uses both the current and next element.
//! As in LLVM `LoopStrengthReduce`, charge a new recurrence only when it
//! shares work. Here the next address also supplies the latch update,
//! and replacing every base read trades one live local for another.
//! No memory offsets change: the distributive law holds even on wrap
//! because the entire expression uses modular Wasm i32 arithmetic.

use super::{Func, I, Ins, Remap, Val, innermost};
use Ins::Op;

fn delta(n: i32, op: I) -> Option<i32> {
    match op {
        I::I32Add => Some(n),
        I::I32Sub => Some(n.wrapping_neg()),
        _ => None,
    }
}

struct Pair {
    base: u32,
    index: u32,
    step: i32,
    scale: i32,
    uses: Vec<(usize, bool)>,
}

fn pair(body: &[Ins], reads: &mut [usize], written: &mut [bool]) -> Option<Pair> {
    let [
        prefix @ ..,
        Op(I::LocalGet(index)),
        Op(I::I32Const(n)),
        Op(op),
        Op(I::LocalSet(dst)),
        Op(I::Br(0)),
    ] = body
    else {
        return None;
    };
    let step = delta(*n, *op)?;
    if index != dst || step == 0 {
        return None;
    }
    written[*index as usize] = false;
    // Clear only touched entries, even in a function with many loops.
    for i in prefix {
        if let Op(I::LocalGet(x) | I::LocalSet(x) | I::LocalTee(x)) = i {
            reads[*x as usize] = 0;
            written[*x as usize] = false;
        }
    }
    for i in prefix {
        if let Op(I::LocalSet(x) | I::LocalTee(x)) = i {
            written[*x as usize] = true;
        } else if let Op(I::LocalGet(x)) = i {
            reads[*x as usize] += 1;
        }
    }
    // The latch is contiguous. A branch back to the header from
    // anywhere else in the loop skips both updates.
    if written[*index as usize] {
        return None;
    }
    let mut uses = Vec::new();
    let mut address = None;
    let mut k = 0;
    while k < prefix.len() {
        let [Op(I::LocalGet(base)), Op(I::LocalGet(x)), rest @ ..] = &prefix[k..] else {
            k += 1;
            continue;
        };
        let (next, tail) = match rest {
            [Op(I::I32Const(d)), Op(sign), tail @ ..] if delta(*d, *sign) == Some(step) => {
                (true, tail)
            }
            _ => (false, rest),
        };
        if *base != *index
            && x == index
            && !written[*base as usize]
            && let [Op(I::I32Const(scale)), Op(I::I32Mul), Op(I::I32Add), ..] = tail
        {
            // Competing recurrences would need a register pressure model.
            if *address.get_or_insert((*base, *scale)) != (*base, *scale) {
                return None;
            }
            uses.push((k, next));
            k += if next { 7 } else { 5 };
        } else {
            k += 1;
        }
    }
    let (base, scale) = address?;
    // Require a static instruction saving without relying on a long
    // trip count. Each use drops four ops (5 -> 1 or 7 -> 3). Charge
    // six ops for initialization and four for the latch.
    (uses.len() > (6 + 4) / 4
        && uses.len() == reads[base as usize]
        && uses.iter().any(|u| u.1)
        && uses.iter().any(|u| !u.1))
    .then_some(Pair {
        base,
        index: *index,
        step,
        scale,
        uses,
    })
}

/// Cost: O(instructions + locals), disjoint innermost loops, constant
/// lookahead per instruction, and one ordered rebuild. No fixpoint.
pub fn run(f: &mut Func) -> bool {
    let n = f.params.len() + f.locals.len();
    let mut reads = vec![0; n];
    let mut written = vec![false; n];
    let mut out = Vec::new();
    let mut start = 0;
    let mut origins = Remap::new(f.origins.as_deref());
    for (at, end) in innermost(f) {
        let Some(p) = pair(&f.body[at + 1..end], &mut reads, &mut written) else {
            continue;
        };
        let ptr = f.local(Val::I32);
        let stride = p.step.wrapping_mul(p.scale);
        out.extend_from_slice(&f.body[start..at]);
        origins.copy(start..at);
        out.extend([
            Op(I::LocalGet(p.base)),
            Op(I::LocalGet(p.index)),
            Op(I::I32Const(p.scale)),
            Op(I::I32Mul),
            Op(I::I32Add),
            Op(I::LocalSet(ptr)),
        ]);
        origins.merged(at..at + 1, 6);
        start = at;
        for (offset, next) in p.uses {
            let pos = at + 1 + offset;
            out.extend_from_slice(&f.body[start..pos]);
            origins.copy(start..pos);
            out.push(Op(I::LocalGet(ptr)));
            if next {
                out.extend([Op(I::I32Const(stride)), Op(I::I32Add)]);
            }
            start = pos + if next { 7 } else { 5 };
            origins.merged(pos..start, if next { 3 } else { 1 });
        }
        out.extend_from_slice(&f.body[start..end - 1]);
        origins.copy(start..end - 1);
        out.extend([
            Op(I::LocalGet(ptr)),
            Op(I::I32Const(stride)),
            Op(I::I32Add),
            Op(I::LocalSet(ptr)),
        ]);
        origins.merged(end - 1..end, 4);
        start = end - 1;
    }
    if start == 0 {
        return false;
    }
    out.extend_from_slice(&f.body[start..]);
    origins.copy(start..f.body.len());
    f.body = out;
    origins.finish(f);
    true
}
