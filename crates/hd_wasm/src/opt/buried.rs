//! Rule 15 for a `drop` whose value was pushed earlier in its
//! straight-line run, under values that sets took off the stack since
//! (#2928).
//!
//! A struct or payload value is its leaves in locals: a read of one from
//! memory pushes every leaf's load, then sets each leaf's local, the last
//! leaf first. A leaf nothing reads has its set turned into a `drop`
//! (rule 12), so a copy-update that keeps four fields, or a `match` that
//! binds a payload and reads one field of it, leaves
//! `load a; load b; load c; load d; load e; local.set x; drop; drop; drop;
//! drop`. Rule 15 takes back only the instruction right before a `drop`,
//! here a `local.set`, so the four loads stayed, and Cranelift and V8 keep
//! a load that may trap.
//!
//! This pass reads each run's stack once: per value, the instruction that
//! pushed it when that instruction has no effect but its value (rule 15's
//! [`super::pure_operands`], and the pushes of static addresses and
//! globals). A `drop` of such a value deletes the drop, the instruction,
//! and each operand's pusher of the same kind; an operand pushed by
//! anything else gets a `drop` where the deleted instruction was. Every
//! value between the pusher and its `drop` was pushed and taken above it,
//! so deleting both leaves every other instruction its operands.
//!
//! A load is such an instruction for the reason rule 15 gives: emitted
//! code loads only from a place it holds or an index it checked, and an
//! index's check is its own `if` and `call`, which this pass never
//! deletes. A count operation is a call, and so is never deleted, nor is
//! the load whose value it takes, which no `drop` takes.
//!
//! The reference is Binaryen's `Vacuum` (`visitDrop` and `optimize` in
//! `src/passes/Vacuum.cpp`): a dropped expression with no side effect
//! goes, and a child with one stays, dropped. hd differs twice. Its code
//! is a stack form, not a tree, so a `drop`'s value is found by
//! simulating the run's stack, not by the drop's child. And Binaryen
//! treats a load as one that may trap unless the whole module is built
//! with `--traps-never-happen` or `--ignore-implicit-traps`, where hd
//! knows each emitted load is in bounds. LLVM's `isInstructionTriviallyDead`
//! deletes an unused non-volatile load for the same reason: a load that
//! would fault is undefined behaviour there, not a trap.
//!
//! A `local.get` it deletes may be its local's last read; each `local.set`
//! of the local then takes a `drop`'s place in turn, so a leaf whose only
//! read was an arm's dropped copy goes with that copy. This is the
//! rule 12 of a local no instruction reads, applied as the reads go.
//!
//! Cost: one pass over the body, each instruction's operands popped from
//! the simulated stack once and recorded once; each deleted instruction
//! visited once on the worklist, as is each local when its last read goes
//! (a counting sort lists each local's sets); one compaction.
//! O(instructions + locals).

use super::{Arity, effect, pure_operands};
use crate::module::{Func, Ins};
use crate::op::Op as I;
use crate::origins::Remap;

/// No pusher this pass can delete: a value from before the run, or from
/// an instruction with an effect.
const KEPT: u32 = u32::MAX;

/// Whether `ins` pushes one value and does nothing else, and how many
/// operands it takes.
fn inert(ins: &Ins) -> Option<usize> {
    match ins {
        Ins::Op(i) => pure_operands(i),
        Ins::Static(_)
        | Ins::Static64(_)
        | Ins::GlobalGet(_)
        | Ins::TableSlot(_)
        | Ins::Glue(_)
        | Ins::VTable(_) => Some(0),
        _ => None,
    }
}

/// What [`run`]'s worklist deletes.
enum Gone {
    /// An inert pusher whose value nothing takes.
    Pusher(u32),
    /// A local no remaining `local.get` reads: each `local.set` of it is
    /// a `drop`.
    Local(u32),
}

/// Deletes each `drop` whose value an inert instruction pushed earlier in
/// the same straight-line run, with that instruction and its inert
/// operands, and the sets of a local whose last read goes so ([`self`]).
/// `visit` is called once per unit of work. Whether it deleted anything.
pub fn run(f: &mut Func, arity: &Arity, mut visit: impl FnMut()) -> bool {
    let n = f.body.len();
    let locals = f.params.len() + f.locals.len();
    // Per value on the run's stack, the index of its inert pusher.
    let mut stack: Vec<u32> = Vec::new();
    // Per inert pusher and per `local.set`, the start of the range of
    // `operands` holding its operands' pushers; one range per
    // instruction, disjoint.
    let mut first = vec![0u32; n];
    let mut operands: Vec<u32> = Vec::new();
    let mut reads = vec![0u32; locals];
    // Per local, the `local.set`s of it, in `sets` from `set_start`.
    let mut set_count = vec![0u32; locals + 1];
    let mut dead = vec![false; n];
    // Per deleted instruction, the drops that stand where it was.
    let mut drops_at = vec![0u32; n];
    let mut work: Vec<Gone> = Vec::new();
    // ruled out: a function body's length and local count fit u32 (Wasm
    // code section limits), so neither conversion saturates.
    let index = |k: usize| u32::try_from(k).unwrap_or(KEPT);
    for k in 0..n {
        visit();
        let ins = &f.body[k];
        // A suspension's frame loads and spills name locals this pass
        // cannot see: they are no body it rewrites.
        if matches!(ins, Ins::LoadAll | Ins::SpillBase) {
            return false;
        }
        if matches!(ins, Ins::Op(I::Drop)) {
            if let Some(p) = stack.pop().filter(|&p| p != KEPT) {
                dead[k] = true;
                work.push(Gone::Pusher(p));
            }
            continue;
        }
        if let Ins::Op(I::LocalSet(l)) = ins {
            if let Some(c) = set_count.get_mut(*l as usize) {
                *c += 1;
            }
            first[k] = index(operands.len());
            operands.push(stack.pop().unwrap_or(KEPT));
            continue;
        }
        if let Ins::Op(I::LocalGet(l)) = ins
            && let Some(r) = reads.get_mut(*l as usize)
        {
            *r += 1;
        }
        let Some((pops, pushes)) = effect(ins, arity, &f.symbols) else {
            // Control: a new run, whose stack this pass does not know.
            stack.clear();
            continue;
        };
        let at = stack.len().saturating_sub(pops);
        match inert(ins) {
            Some(m) if pushes == 1 && m == pops && stack.len() >= pops => {
                first[k] = index(operands.len());
                operands.extend(stack.drain(at..));
                stack.push(index(k));
            }
            _ => {
                stack.truncate(at);
                stack.extend(std::iter::repeat_n(KEPT, pushes));
            }
        }
    }
    if work.is_empty() {
        return false;
    }
    // The `local.set`s of each local, grouped: a counting sort.
    let mut set_start = vec![0u32; locals + 1];
    for l in 0..locals {
        set_start[l + 1] = set_start[l] + set_count[l];
    }
    let mut sets = vec![0u32; set_start[locals] as usize];
    let mut fill = set_start.clone();
    for (k, ins) in f.body.iter().enumerate() {
        visit();
        if let Ins::Op(I::LocalSet(l)) = ins
            && let Some(at) = fill.get_mut(*l as usize)
        {
            sets[*at as usize] = index(k);
            *at += 1;
        }
    }
    // Each pusher goes once, as its value is taken once, and each local
    // once, when its last read goes.
    let gone = |k: usize, q: u32, work: &mut Vec<Gone>, drops_at: &mut [u32]| {
        if q == KEPT {
            drops_at[k] += 1;
        } else {
            work.push(Gone::Pusher(q));
        }
    };
    while let Some(next) = work.pop() {
        visit();
        match next {
            Gone::Pusher(p) => {
                let p = p as usize;
                dead[p] = true;
                if let Ins::Op(I::LocalGet(l)) = f.body[p]
                    && let Some(r) = reads.get_mut(l as usize)
                {
                    *r -= 1;
                    if *r == 0 {
                        work.push(Gone::Local(l));
                    }
                }
                let m = inert(&f.body[p]).unwrap_or(0);
                let start = first[p] as usize;
                for &q in &operands[start..start + m] {
                    visit();
                    gone(p, q, &mut work, &mut drops_at);
                }
            }
            Gone::Local(l) => {
                let l = l as usize;
                for &k in &sets[set_start[l] as usize..set_start[l + 1] as usize] {
                    visit();
                    let k = k as usize;
                    dead[k] = true;
                    gone(k, operands[first[k] as usize], &mut work, &mut drops_at);
                }
            }
        }
    }
    let mut origins = Remap::new(f.origins.as_deref());
    let body = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(body.len());
    for (k, ins) in body.into_iter().enumerate() {
        visit();
        if !dead[k] {
            out.push(ins);
            origins.copy(k..k + 1);
        } else if drops_at[k] > 0 {
            let origin = origins.first(k..k + 1);
            out.extend(std::iter::repeat_n(Ins::Op(I::Drop), drops_at[k] as usize));
            origins.repeat(origin, drops_at[k] as usize);
        }
    }
    f.body = out;
    origins.finish(f);
    true
}
