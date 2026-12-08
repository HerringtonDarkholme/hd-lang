//! Masks a narrow store makes redundant (rule 21).
//!
//! `i32.store8` writes the low 8 bits of its value, and `i32.store16`
//! its low 16, so a mask `x & m` that keeps every
//! one of those bits changes nothing the store writes. A sub-word
//! integer's wrapping arithmetic ends in such a mask (`u8` `+` is
//! `i32.add; i32.const 255; i32.and`), and its value is often only
//! stored back into a byte list. The mask goes when it feeds the store
//! directly, or through a local whose one write it ends and whose every
//! read is a narrow store's value. This is the store case of LLVM's
//! demanded bits (`InstCombinerImpl::SimplifyDemandedBits`: a truncating
//! store demands only its width's bits).
//!
//! Cost: O(N + L) time and space over a body of N instructions and L
//! locals: one count of each local's reads and narrow-store reads, one
//! rebuild.

use super::{Func, I, Ins, Remap};

/// The bits narrow store `op` writes, if it is one.
fn width(op: &I) -> Option<u64> {
    Some(match op {
        I::I32Store8(_) => 0xff,
        I::I32Store16(_) => 0xffff,
        _ => return None,
    })
}

/// The constant mask `c; and` at `at`, `at + 1`, as unsigned bits.
fn mask(body: &[Ins], at: usize) -> Option<u64> {
    match (body.get(at)?, body.get(at + 1)?) {
        (Ins::Op(I::I32Const(c)), Ins::Op(I::I32And)) => Some(u64::from(c.cast_unsigned())),
        _ => None,
    }
}

/// The bits a store right after `at` writes.
fn stored(body: &[Ins], at: usize) -> Option<u64> {
    match body.get(at)? {
        Ins::Op(op) => width(op),
        _ => None,
    }
}

pub fn run(f: &mut Func) -> bool {
    if !f
        .body
        .iter()
        .any(|i| matches!(i, Ins::Op(op) if width(op).is_some()))
    {
        return false;
    }
    let n = f.params.len() + f.locals.len();
    let np = f.params.len();
    // Per local: its reads, and the narrowest-kept bits its narrow-store
    // reads demand (all ones when a read feeds anything else).
    let mut reads = vec![0u32; n];
    let mut demand = vec![0u64; n];
    let mut writes = vec![0u32; n];
    for (k, i) in f.body.iter().enumerate() {
        if let Ins::Op(I::LocalGet(l)) = i {
            let l = *l as usize;
            reads[l] += 1;
            demand[l] |= stored(&f.body, k + 1).unwrap_or(u64::MAX);
        } else if let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = i {
            writes[*l as usize] += 1;
        }
    }
    let body = &f.body;
    let redundant = |k: usize| -> bool {
        let Some(m) = mask(body, k) else {
            return false;
        };
        let demanded = match body.get(k + 2) {
            Some(Ins::Op(I::LocalSet(l))) => {
                let l = *l as usize;
                if l < np || writes[l] != 1 || reads[l] == 0 {
                    return false;
                }
                demand[l]
            }
            _ => match stored(body, k + 2) {
                Some(w) => w,
                None => return false,
            },
        };
        demanded & m == demanded
    };
    let gone: Vec<usize> = (0..body.len()).filter(|&k| redundant(k)).collect();
    if gone.is_empty() {
        return false;
    }
    let mut origins = Remap::new(f.origins.as_deref());
    let source = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(source.len());
    let mut next = gone.iter().copied().peekable();
    let mut k = 0;
    while k < source.len() {
        if next.peek() == Some(&k) {
            next.next();
            k += 2;
            continue;
        }
        out.push(source[k]);
        origins.copy(k..k + 1);
        k += 1;
    }
    f.body = out;
    origins.finish(f);
    true
}
