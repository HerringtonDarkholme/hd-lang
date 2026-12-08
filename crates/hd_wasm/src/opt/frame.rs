//! Frame-slot addresses as offsets off the frame base (rule 20).
//!
//! A function's frame on the local stack (§23.38) is reserved once at
//! entry, its address in one local, the frame base: `...; local.tee b;
//! global.set $stack` ([`crate::wide::locals_frame`]). Each slot's
//! address is then `b + k`, kept in a local of its own for the whole
//! function. Every such local is one more value live across the
//! function's calls, which Cranelift and V8 keep in a callee-saved
//! register or spill.
//!
//! Here a local `a` whose only write is `local.get b; i32.const k;
//! i32.add`, with `b` the frame base, is read as `b + k` at each of its
//! reads, so its constant reaches a load's or a store's offset (rules 7
//! and 8) and only the frame base stays live. This is LLVM's frame index:
//! an address that is never a value of its own, made `sp + k` at each use
//! and folded into the memory operand where one takes it
//! (`WebAssemblyRegisterInfo::eliminateFrameIndex`).
//!
//! A read takes `b + k` only where `a`'s write dominates it, so a read
//! that may come first, as a release at an exit before the slot was made,
//! still reads `a`'s zero. In structured code the write dominates every
//! later instruction up to the end of its innermost construct, or of its
//! arm of an `if`: no branch enters that range past the write. There a
//! test of the address, a slot's made flag, holds.
//!
//! Cost: O(N) time and O(N + L) space over a body of N instructions and
//! L locals: one count of reads and writes, one walk of the constructs,
//! one rebuild.

use super::{Func, I, Ins, Remap};
use crate::module::Global;

pub fn run(f: &mut Func, np: u32) -> bool {
    let n = f.params.len() + f.locals.len();
    let mut writes = vec![0u32; n];
    let mut reads = vec![0u32; n];
    for i in &f.body {
        if let Ins::Op(I::LocalGet(l)) = i {
            reads[*l as usize] += 1;
        } else if let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = i {
            writes[*l as usize] += 1;
        }
    }
    // The frame base: written once, at the top level, by the entry's
    // `local.tee b; global.set $stack`.
    let mut depth = 0usize;
    let mut base = None;
    for (k, i) in f.body.iter().enumerate() {
        if let Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) = i {
            depth += 1;
        } else if let Ins::Op(I::End) = i {
            depth = depth.saturating_sub(1);
        } else if let Ins::Op(I::LocalTee(b)) = i
            && depth == 0
            && *b >= np
            && writes[*b as usize] == 1
            && matches!(f.body.get(k + 1), Some(Ins::GlobalSet(g))
                if f.symbols.global(*g) == Global::Stack)
        {
            base = Some((*b, k));
            break;
        }
    }
    let Some((base, base_at)) = base else {
        return false;
    };
    // Each construct's range: for an instruction, where the range of
    // its innermost construct (or `if` arm) ends.
    let len = f.body.len();
    let mut close = vec![len; len];
    let mut open: Vec<usize> = Vec::new();
    let mut region = vec![usize::MAX; len];
    for (k, i) in f.body.iter().enumerate() {
        match i {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
                region[k] = open.last().copied().unwrap_or(usize::MAX);
                open.push(k);
            }
            Ins::Op(I::Else) => {
                if let Some(o) = open.pop() {
                    close[o] = k;
                }
                region[k] = open.last().copied().unwrap_or(usize::MAX);
                open.push(k);
            }
            Ins::Op(I::End) => {
                if let Some(o) = open.pop() {
                    close[o] = k;
                }
                region[k] = open.last().copied().unwrap_or(usize::MAX);
            }
            _ => region[k] = open.last().copied().unwrap_or(usize::MAX),
        }
    }
    let end_of = |k: usize| match region[k] {
        usize::MAX => len,
        o => close[o],
    };
    // Candidates: `local.get b; i32.const k; i32.add; local.set/tee a`,
    // that write `a`'s only one, after the frame base's.
    let mut addr: Vec<Option<(i32, usize, usize)>> = vec![None; n];
    for k in base_at + 1..len.saturating_sub(3) {
        if let (
            Ins::Op(I::LocalGet(b)),
            Ins::Op(I::I32Const(c)),
            Ins::Op(I::I32Add),
            Ins::Op(I::LocalSet(a) | I::LocalTee(a)),
        ) = (&f.body[k], &f.body[k + 1], &f.body[k + 2], &f.body[k + 3])
            && *b == base
            && *c >= 0
            && *a >= np
            && *a != base
            && writes[*a as usize] == 1
            && reads[*a as usize] > 0
        {
            addr[*a as usize] = Some((*c, k + 3, end_of(k + 3)));
        }
    }
    // Every read must lie in its write's dominated range.
    for (k, i) in f.body.iter().enumerate() {
        if let Ins::Op(I::LocalGet(a)) = i
            && let Some((_, at, end)) = addr[*a as usize]
            && !(at < k && k < end)
        {
            addr[*a as usize] = None;
        }
    }
    if addr.iter().all(Option::is_none) {
        return false;
    }
    let mut origins = Remap::new(f.origins.as_deref());
    let body = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(body.len());
    for (k, i) in body.iter().enumerate() {
        match i {
            // A slot's address tested as its made flag (`release_slot`):
            // made wherever its write dominates, and an address on the
            // local stack is never zero, whose limit sits above it.
            Ins::Op(I::LocalGet(a))
                if addr[*a as usize].is_some()
                    && matches!(body.get(k + 1), Some(Ins::Op(I::If(_) | I::BrIf(_)))) =>
            {
                out.push(Ins::Op(I::I32Const(1)));
                origins.copy(k..k + 1);
            }
            Ins::Op(I::LocalGet(a)) if let Some((c, ..)) = addr[*a as usize] => {
                out.extend([
                    Ins::Op(I::LocalGet(base)),
                    Ins::Op(I::I32Const(c)),
                    Ins::Op(I::I32Add),
                ]);
                origins.merged(k..k + 1, 3);
            }
            // The write's value goes unused: rule 15 takes back the sum.
            Ins::Op(I::LocalSet(a)) if addr[*a as usize].is_some() => {
                out.push(Ins::Op(I::Drop));
                origins.copy(k..k + 1);
            }
            Ins::Op(I::LocalTee(a)) if addr[*a as usize].is_some() => {}
            other => {
                out.push(*other);
                origins.copy(k..k + 1);
            }
        }
    }
    f.body = out;
    origins.finish(f);
    true
}
