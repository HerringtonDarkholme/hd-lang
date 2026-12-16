//! If-convert integer min/max updates in loops. Like LLVM's `IVDescriptors`
//! and `SimplifyCFG::foldTwoEntryPHINode`, recognize the recurrence and
//! select the incoming values. Here both arms must already be locals.
//! A strict test also keeps the first winning index on ties.

use super::{Func, I, Ins, Remap};
use Ins::Op;
use wasm_encoder::BlockType::Empty;

struct Update {
    left: u32,
    right: u32,
    cmp: I,
    candidate: u32,
    best: u32,
    index: Option<(u32, u32)>,
}

fn recognize(body: &[Ins]) -> Option<Update> {
    let &[
        Op(I::LocalGet(left) | I::LocalTee(left)),
        Op(I::LocalGet(right)),
        Op(
            cmp @ (I::I32LtS
            | I::I32LtU
            | I::I32GtS
            | I::I32GtU
            | I::I64LtS
            | I::I64LtU
            | I::I64GtS
            | I::I64GtU),
        ),
        Op(I::If(Empty)),
        Op(I::LocalGet(candidate)),
        Op(I::LocalSet(best)),
        ref rest @ ..,
    ] = body
    else {
        return None;
    };
    if left == right || ![(left, right), (right, left)].contains(&(candidate, best)) {
        return None;
    }
    // Write the index first, while both comparison operands are intact.
    // It must neither consume the new best nor change either operand.
    let index = match *rest {
        [Op(I::End), ..] => None,
        [Op(I::LocalGet(src)), Op(I::LocalSet(dst)), Op(I::End), ..]
            if src != best && dst != left && dst != right =>
        {
            Some((src, dst))
        }
        _ => return None,
    };
    Some(Update {
        left,
        right,
        cmp,
        candidate,
        best,
        index,
    })
}

/// One bounded lookahead per instruction. Only build a new body on a hit.
pub fn run(f: &mut Func, visit: &mut impl FnMut()) -> bool {
    let b = &f.body;
    let mut depth = 0usize;
    let mut outer_loop = None;
    let mut cursor = 0;
    let mut out = Vec::new();
    let mut remap = None;
    // cost: at most nine instructions per match, disjoint copies between matches.
    for (i, ins) in b.iter().enumerate() {
        visit();
        let u = match ins {
            Op(I::Loop(_)) => {
                depth += 1;
                outer_loop.get_or_insert(depth);
                continue;
            }
            Op(I::Block(_) | I::If(_)) => {
                depth += 1;
                continue;
            }
            Op(I::End) => {
                if outer_loop == Some(depth) {
                    outer_loop = None;
                }
                depth = depth.saturating_sub(1);
                continue;
            }
            _ if outer_loop.is_none() => continue,
            _ => {
                let Some(u) = recognize(&b[i..]) else {
                    continue;
                };
                u
            }
        };
        let origins = remap.get_or_insert_with(|| Remap::new(f.origins.as_deref()));
        out.extend_from_slice(&b[cursor..i]);
        origins.copy(cursor..i);
        let start = out.len();
        if matches!(ins, Op(I::LocalTee(_))) {
            out.push(Op(I::LocalSet(u.left)));
        }
        for (src, dst) in u.index.into_iter().chain([(u.candidate, u.best)]) {
            out.extend(
                [
                    I::LocalGet(src),
                    I::LocalGet(dst),
                    I::LocalGet(u.left),
                    I::LocalGet(u.right),
                    u.cmp,
                    I::Select,
                    I::LocalSet(dst),
                ]
                .map(Op),
            );
        }
        cursor = i + if u.index.is_some() { 9 } else { 7 };
        origins.merged(i..cursor, out.len() - start);
    }
    let Some(mut origins) = remap else {
        return false;
    };
    out.extend_from_slice(&b[cursor..]);
    origins.copy(cursor..b.len());
    f.body = out;
    origins.finish(f);
    true
}
