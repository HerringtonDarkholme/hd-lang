//! An innermost loop's element base kept in a local (rule 22).
//!
//! A list's element `i` is at `b + i * size + LIST_ELEMS`: the header's
//! bytes become the access's offset (rules 7 and 8), as `local.get b;
//! R; i32.add; i32.load offset=16`. On `AArch64` a memory operand takes a
//! base register and either an index register or an immediate, never
//! both, so Cranelift puts a 64-bit `add x, heap, w, uxtw` after the
//! address's `add` on the way from the index to each such load or store,
//! where `[heap, w, uxtw]` with no offset takes the 32-bit sum directly:
//! one more dependent instruction per element in every loop that walks a
//! list (#2863). C's arrays have no header, so clang's loops index the
//! element pointer itself.
//!
//! Cranelift rematerializes `e = b + c` inside the loop (an add of a
//! constant is cheaper to recompute than to keep in a register), so the
//! count of instructions stays; what goes is the extended add on the
//! index's path, as `add w, b, #16` depends on the invariant `b` only.
//!
//! Here, in an innermost loop that writes no local `b`, where every read
//! of `b` is an operand of an `i32.add` whose sum is the address of a
//! heap access at offset `k >= c > 0`, `c` the least such offset, `b + c`
//! is computed once before the loop into a local `e`, each read reads `e`
//! and each access's offset drops to `k - c`. This is loop-invariant
//! code motion of the address's constant part, as LLVM's
//! `LoopStrengthReduce` picks a base register with the constant folded
//! in for targets whose addressing modes cannot take both
//! (`isLegalAddressingMode`), and as GCC's IVOPTs costs candidates by
//! addressing mode.
//!
//! The sum is the same address: every access emitted code runs is in
//! bounds (it loads only from a place it holds or an index it checked),
//! so neither `b + i` nor `b + c + i` wraps. A read of `b` the loop keeps
//! elsewhere would keep `b` live beside `e`, so the rule takes `b` only
//! when it rewrites all of `b`'s reads in the loop.
//!
//! Cost: O(N) time and O(N + L) space over N instructions and L locals:
//! one walk for the innermost loops, which share no instruction, then in
//! each one scan of its writes and reads and one of its accesses, each
//! access's operands found by [`operand_start`]'s walk, which
//! `OPERAND_REACH` bounds; one rebuild. No fixpoint.

use super::{Arity, Func, I, Ins, Remap, operand_start};
use crate::module::{HEAP, Val};
use wasm_encoder::MemArg;

const NONE: u32 = u32::MAX;

fn u32_of(x: usize) -> u32 {
    u32::try_from(x).unwrap_or(NONE)
}

pub(super) mod strides;

fn innermost(f: &Func) -> Vec<(usize, usize)> {
    // Innermost loops: a `loop` with no `loop` before its `end`. `open`
    // holds each open construct and whether it is a loop with none
    // inside yet; `outer` the open loops' places in it.
    let mut open: Vec<(usize, bool)> = Vec::new();
    let mut outer: Vec<usize> = Vec::new();
    let mut loops: Vec<(usize, usize)> = Vec::new();
    for (k, i) in f.body.iter().enumerate() {
        if let Ins::Op(I::Loop(_)) = i {
            if let Some(&j) = outer.last() {
                open[j].1 = false;
            }
            outer.push(open.len());
            open.push((k, true));
        } else if let Ins::Op(I::Block(_) | I::If(_)) = i {
            open.push((k, false));
        } else if let Ins::Op(I::End) = i {
            if outer.last() == Some(&open.len().wrapping_sub(1)) {
                outer.pop();
            }
            if let Some((at, true)) = open.pop() {
                loops.push((at, k));
            }
        }
    }
    loops
}

pub fn run(f: &mut Func, arity: &Arity) -> bool {
    let loops = innermost(f);
    let n = f.params.len() + f.locals.len();
    // Per loop: `written[x] == at` when loop `at` writes local `x`;
    // `reads[x]` its reads of `x` there, and `hits[x]` those that are a
    // base, with their least offset, each stamped with the loop.
    let mut written = vec![usize::MAX; n];
    let mut reads = vec![(usize::MAX, 0u32); n];
    let mut hits = vec![(usize::MAX, 0u32, u32::MAX); n];
    // Each base taken: its loop, the local and the least offset; and per
    // instruction, the base a read or an access of it takes, or `NONE`.
    let mut taken: Vec<(usize, u32, u32)> = Vec::new();
    let mut edit = vec![NONE; f.body.len()];
    for &(at, end) in &loops {
        for i in &f.body[at + 1..end] {
            if let Ins::Op(I::LocalSet(x) | I::LocalTee(x)) = i {
                written[*x as usize] = at;
            } else if let Ins::Op(I::LocalGet(x)) = i {
                let r = &mut reads[*x as usize];
                *r = if r.0 == at { (at, r.1 + 1) } else { (at, 1) };
            }
        }
        // Each candidate read: (read, access, local).
        let mut found: Vec<(usize, usize, u32)> = Vec::new();
        for p in at + 1..end {
            let Ins::Op(op) = &f.body[p] else { continue };
            let Some(m) = mem_arg(op) else { continue };
            let Ok(k) = u32::try_from(m.offset) else {
                continue;
            };
            if k == 0 || m.memory_index != HEAP {
                continue;
            }
            // The address's last instruction: for a load, the one before
            // it; for a store, the one before the value's run.
            let sum = if is_store(op) {
                operand_start(&f.body, p, arity, &f.symbols).and_then(|v| v.checked_sub(1))
            } else {
                p.checked_sub(1)
            };
            let Some(sum) = sum.filter(|&s| s > at) else {
                continue;
            };
            if !matches!(f.body[sum], Ins::Op(I::I32Add)) {
                continue;
            }
            // Either operand of the sum may be the base.
            let top = sum - 1;
            let under = operand_start(&f.body, sum, arity, &f.symbols)
                .and_then(|s| s.checked_sub(1))
                .filter(|&s| s > at);
            for g in [Some(top), under].into_iter().flatten() {
                if let Ins::Op(I::LocalGet(x)) = f.body[g]
                    && written[x as usize] != at
                    && local_ty(f, x) == Some(Val::I32)
                {
                    let h = &mut hits[x as usize];
                    *h = if h.0 == at {
                        (at, h.1 + 1, h.2.min(k))
                    } else {
                        (at, 1, k)
                    };
                    found.push((g, p, x));
                    break;
                }
            }
        }
        // A local is taken when every read of it in the loop is a
        // candidate's: `hits[x]` then becomes its taken base's number.
        for &(g, p, x) in &found {
            let h = &mut hits[x as usize];
            if h.0 == at && h.1 != NONE && reads[x as usize] == (at, h.1) {
                taken.push((at, x, h.2));
                *h = (at, NONE, u32_of(taken.len() - 1));
            }
            if h.0 == at && h.1 == NONE {
                edit[g] = h.2;
                edit[p] = h.2;
            }
        }
    }
    if taken.is_empty() {
        return false;
    }
    let bases: Vec<u32> = taken.iter().map(|_| f.local(Val::I32)).collect();
    let mut t = 0;
    let mut origins = Remap::new(f.origins.as_deref());
    let body = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(body.len() + 4 * taken.len());
    for (k, i) in body.iter().enumerate() {
        // Taken bases are in loop order, as `loops` is: innermost loops
        // are disjoint.
        while t < taken.len() && taken[t].0 == k {
            let (_, x, c) = taken[t];
            out.extend([
                Ins::Op(I::LocalGet(x)),
                Ins::Op(I::I32Const(i32::try_from(c).unwrap_or(i32::MAX))),
                Ins::Op(I::I32Add),
                Ins::Op(I::LocalSet(bases[t])),
            ]);
            origins.merged(k..k + 1, 4);
            t += 1;
        }
        let e = edit[k];
        out.push(match i {
            _ if e == NONE => *i,
            Ins::Op(I::LocalGet(_)) => Ins::Op(I::LocalGet(bases[e as usize])),
            Ins::Op(op) => Ins::Op(lowered(op, taken[e as usize].2)),
            other => *other,
        });
        origins.copy(k..k + 1);
    }
    f.body = out;
    origins.finish(f);
    true
}

/// The type of local `x`, a parameter or a declared local.
fn local_ty(f: &Func, x: u32) -> Option<Val> {
    let x = x as usize;
    f.params
        .get(x)
        .or_else(|| f.locals.get(x.checked_sub(f.params.len())?))
        .copied()
}

fn is_store(i: &I) -> bool {
    matches!(
        i,
        I::I32Store(_)
            | I::I64Store(_)
            | I::F32Store(_)
            | I::F64Store(_)
            | I::I32Store8(_)
            | I::I32Store16(_)
    )
}

/// The memory operand of load or store `i`.
fn mem_arg(i: &I) -> Option<MemArg> {
    match i {
        I::I32Load(m)
        | I::I64Load(m)
        | I::F32Load(m)
        | I::F64Load(m)
        | I::I32Load8S(m)
        | I::I32Load8U(m)
        | I::I32Load16S(m)
        | I::I32Load16U(m)
        | I::I32Store(m)
        | I::I64Store(m)
        | I::F32Store(m)
        | I::F64Store(m)
        | I::I32Store8(m)
        | I::I32Store16(m) => Some(*m),
        _ => None,
    }
}

/// Access `i` with `by` less on its offset, which is at least `by`.
fn lowered(i: &I, by: u32) -> I {
    let low = |m: &MemArg| MemArg {
        offset: m.offset - u64::from(by),
        ..*m
    };
    match i {
        I::I32Load(m) => I::I32Load(low(m)),
        I::I64Load(m) => I::I64Load(low(m)),
        I::F32Load(m) => I::F32Load(low(m)),
        I::F64Load(m) => I::F64Load(low(m)),
        I::I32Load8S(m) => I::I32Load8S(low(m)),
        I::I32Load8U(m) => I::I32Load8U(low(m)),
        I::I32Load16S(m) => I::I32Load16S(low(m)),
        I::I32Load16U(m) => I::I32Load16U(low(m)),
        I::I32Store(m) => I::I32Store(low(m)),
        I::I64Store(m) => I::I64Store(low(m)),
        I::F32Store(m) => I::F32Store(low(m)),
        I::F64Store(m) => I::F64Store(low(m)),
        I::I32Store8(m) => I::I32Store8(low(m)),
        I::I32Store16(m) => I::I32Store16(low(m)),
        other => *other,
    }
}
