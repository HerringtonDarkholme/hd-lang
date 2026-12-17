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

struct Counter {
    end: usize,
    old: i32,
    equal: bool,
}

/// Fold a wrapping counter test as in LLVM `InstCombine`'s integer
/// comparison folds. For unsigned loads x of width w, the narrow store
/// already truncates x + d. Its only other use, (x + d) mod 2^w == c,
/// is x == (c - d) mod 2^w if c fits. Save x instead of the sum.
/// Both accesses stay in order, even for unequal addresses or a trap.
fn counter(body: &[Ins], reads: &[u32]) -> Option<Counter> {
    use Ins::Op;
    let [
        Op(load),
        Op(I::I32Const(delta)),
        Op(op),
        Op(I::I32Const(mask)),
        Op(I::I32And),
        Op(I::LocalTee(tmp)),
        Op(store),
        Op(I::LocalGet(value)),
        rest @ ..,
    ] = body
    else {
        return None;
    };
    let bits = match (load, store) {
        (I::I32Load8U(_), I::I32Store8(_)) => 0xff,
        (I::I32Load16U(_), I::I32Store16(_)) => 0xffff,
        _ => return None,
    };
    // The get follows the tee unconditionally. With no other read,
    // even a reused local has no observer of the changed value.
    if *mask != bits || tmp != value || reads[*tmp as usize] != 1 {
        return None;
    }
    let (target, equal, end) = match rest {
        [Op(I::I32Const(c)), Op(cmp @ (I::I32Eq | I::I32Ne)), ..] if c & !bits == 0 => {
            (*c, matches!(cmp, I::I32Eq), 10)
        }
        [Op(I::I32Eqz), ..] => (0, true, 9),
        [Op(I::BrIf(_) | I::If(_)), ..] => (0, false, 8),
        _ => return None,
    };
    let old = match op {
        I::I32Add => target.wrapping_sub(*delta),
        I::I32Sub => target.wrapping_add(*delta),
        _ => return None,
    } & bits;
    Some(Counter { end, old, equal })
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
    // Cost: one fixed window per mask. The two replacements cannot
    // overlap: the counter's sole mask feeds a tee, never a plain store.
    let mut edits = body
        .iter()
        .enumerate()
        .filter_map(|(k, ins)| {
            if !matches!(ins, Ins::Op(I::I32Const(_))) {
                return None;
            }
            if redundant(k) {
                return Some((k, None));
            }
            let start = k.checked_sub(3)?;
            counter(&body[start..], &reads).map(|c| (start, Some(c)))
        })
        .peekable();
    if edits.peek().is_none() {
        return false;
    }
    let mut origins = Remap::new(f.origins.as_deref());
    let mut out = Vec::with_capacity(body.len());
    let mut cursor = 0;
    for (start, update) in edits {
        out.extend_from_slice(&body[cursor..start]);
        origins.copy(cursor..start);
        let Some(Counter { end, old, equal }) = update else {
            cursor = start + 2;
            continue;
        };
        cursor = start + end;
        // Keep both memory operations at their original source locations.
        for offset in [0, 5, 1, 2, 6, 7] {
            let i = start + offset;
            out.push(body[i]);
            origins.copy(i..i + 1);
        }
        let before = out.len();
        if old == 0 && equal {
            out.push(Ins::Op(I::I32Eqz));
        } else if old != 0 || !matches!(body.get(cursor), Some(Ins::Op(I::BrIf(_) | I::If(_)))) {
            // Only a condition accepts a raw nonzero value as true.
            out.push(Ins::Op(I::I32Const(old)));
            out.push(Ins::Op(if equal { I::I32Eq } else { I::I32Ne }));
        }
        origins.merged(start + 7..cursor, out.len() - before);
    }
    out.extend_from_slice(&body[cursor..]);
    origins.copy(cursor..body.len());
    f.body = out;
    origins.finish(f);
    true
}
