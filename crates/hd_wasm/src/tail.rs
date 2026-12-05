//! Tail calls (#2422, DESIGN.md §23.42): the link's last step before
//! encoding, after every cleanup pass. A call the IR marked
//! (`hd_tir::ir::Body::tail_calls`, [`crate::module::Site::tail`])
//! becomes `return_call` or `return_call_indirect` where its function
//! returns its results and runs nothing after it; every other mark is
//! cleared. This is LLVM's split: `TailCallElim` marks a call `tail` when
//! it reads no frame of its caller, and instruction selection emits the
//! jump only in tail position (`isInTailCallPosition`), with matching
//! return types. Running last, it leaves every earlier pass a plain call,
//! so none needs to know a block terminator that is also a call; as
//! Binaryen's passes keep a `return_call` a call that ends its block,
//! nothing after it here moves code across one.
//!
//! **Tail position** is read on the final code: after the call come only
//! `end`s that fall through, an `else` that jumps to its `end`, `br` to
//! a `block` or `if` whose end leads on or to the function's label, a
//! result kept in locals and read back, a `return`, and the end of the
//! body. **The frame:** a function that
//! reserves a block of the shadow stack gives it back on every way out
//! (`wide::locals_frame`); a restore of `Global::Stack` on that way
//! moves before the call, after the arguments are on the stack, since no
//! argument points into the frame (the IR's rule 2; emission clears the
//! marks of a body whose frame holds a value a call reads by address).
//! **Types:** the callee's results are the caller's.
//!
//! Cost: one forward pass to match blocks and one backward pass for the
//! answer at every position, O(instructions), then one rebuild of a body
//! that keeps a mark.

use crate::module::{Func, Global, Ins, Site};
use crate::op::Op as I;

/// No position.
const NONE: u32 = u32::MAX;

/// Lowers `f`'s marked calls: `results` gives a direct callee's result
/// types, when it is known.
pub fn lower(f: &mut Func, results: &dyn Fn(&Ins) -> Option<Vec<crate::module::Val>>) {
    if !f.body.iter().any(marked) {
        return;
    }
    let exits = Exits::new(f);
    // Per marked call, whether it jumps: one in tail position whose
    // callee returns what its caller does; and per jump, in order, the
    // restores of the shadow stack its way out runs, which move before it.
    // The restores, `return` and `unreachable` right after a jump, which
    // nothing reaches, go.
    let mut jumps = vec![false; f.body.len()];
    let mut dead = vec![false; f.body.len()];
    let mut hoisted: Vec<Vec<Ins>> = Vec::new();
    for (k, ins) in f.body.iter().enumerate() {
        if marked(ins) && exits.exit[k + 1] && results(ins).is_some_and(|r| r == f.results) {
            jumps[k] = true;
            hoisted.push(exits.restores(f, k + 1));
            let mut j = k + 1;
            while let Some(l) = stack_restore(f, j)
                .map(usize::from)
                .or_else(|| pass_through(f, j))
            {
                dead[j..j + l].fill(true);
                j += l;
            }
            while matches!(f.body.get(j), Some(Ins::Op(I::Return | I::Unreachable))) {
                dead[j] = true;
                j += 1;
            }
        }
    }
    let mut hoisted = hoisted.into_iter();
    f.rewrite(Vec::new(), |_, at, ins, out| match ins {
        Ins::Call(_, site) | Ins::CallIndirect(_, site) if site.tail => {
            if jumps[at] {
                out.extend(hoisted.next().into_iter().flatten());
            }
            let site = Site {
                tail: jumps[at],
                ..site
            };
            out.push(match ins {
                Ins::Call(id, _) => Ins::Call(id, site),
                Ins::CallIndirect(id, _) => Ins::CallIndirect(id, site),
                other => other,
            });
        }
        _ if dead[at] => {}
        _ => out.push(ins),
    });
}

/// Marks `f`'s last instruction, a call, a tail call; the link decides
/// whether it jumps.
pub(crate) fn mark_last(f: &mut Func) {
    if let Some(Ins::Call(_, site) | Ins::CallIndirect(_, site)) = f.body.last_mut() {
        site.tail = true;
    }
}

fn marked(ins: &Ins) -> bool {
    matches!(ins, Ins::Call(_, s) | Ins::CallIndirect(_, s) if s.tail)
}

/// Per position of a body: whether control there reaches the function's
/// return running nothing but restores of the shadow stack, and the first
/// such restore on that way.
struct Exits {
    exit: Vec<bool>,
    /// The start of the next restore on the way out, or `NONE`.
    restore: Vec<u32>,
    /// Each restore's length, at its start.
    len: Vec<u8>,
}

impl Exits {
    fn new(f: &Func) -> Self {
        let n = f.body.len();
        // Forward: each `block`, `loop`, `if` and `else` with its `end`,
        // and each `br`'s target opener (`NONE`: the function's label).
        let mut end = vec![NONE; n];
        let mut target = vec![NONE; n];
        let mut open: Vec<usize> = Vec::new();
        for (k, ins) in f.body.iter().enumerate() {
            match ins {
                Ins::Op(I::Block(_) | I::Loop(_) | I::If(_) | I::Else) => open.push(k),
                Ins::Op(I::End) => {
                    // An `else` closes with its `if`.
                    while let Some(o) = open.pop() {
                        end[o] = u32::try_from(k).unwrap_or(NONE);
                        if !matches!(f.body[o], Ins::Op(I::Else)) {
                            break;
                        }
                    }
                }
                Ins::Op(I::Br(d)) => {
                    let d = *d as usize;
                    if d < open.len() {
                        // Labels count `if`s, not `else`s.
                        target[k] = label(f, &open, d);
                    }
                }
                _ => {}
            }
        }
        let mut exit = vec![false; n + 1];
        let mut restore = vec![NONE; n + 1];
        let mut len = vec![0u8; n + 1];
        exit[n] = true;
        for k in (0..n).rev() {
            // The position control continues at, if it runs nothing here.
            let on = match f.body[k] {
                Ins::Op(I::Return) => {
                    exit[k] = true;
                    continue;
                }
                Ins::Op(I::End) => k + 1,
                Ins::Op(I::Else) => after(&end, k),
                Ins::Op(I::Br(_)) => match target[k] {
                    NONE => {
                        exit[k] = true;
                        continue;
                    }
                    t if matches!(f.body[t as usize], Ins::Op(I::Loop(_))) => continue,
                    t => after(&end, t as usize),
                },
                _ => match (stack_restore(f, k), pass_through(f, k)) {
                    (Some(l), _) => {
                        len[k] = l;
                        k + usize::from(l)
                    }
                    (None, Some(l)) => k + l,
                    (None, None) => continue,
                },
            };
            if on > n {
                continue;
            }
            exit[k] = exit[on];
            restore[k] = if len[k] != 0 {
                u32::try_from(k).unwrap_or(NONE)
            } else {
                restore[on]
            };
        }
        Self { exit, restore, len }
    }

    /// The restores, in order, on the way out from `from`.
    fn restores(&self, f: &Func, from: usize) -> Vec<Ins> {
        let mut out = Vec::new();
        let mut at = self.restore[from];
        while at != NONE {
            let k = at as usize;
            let l = usize::from(self.len[k]);
            out.extend_from_slice(&f.body[k..k + l]);
            at = self.restore[k + l];
        }
        out
    }
}

/// The opener of label `d` from the innermost of `open`, which lists
/// `else`s after their `if`s; `NONE` past the outermost: the function.
fn label(f: &Func, open: &[usize], d: usize) -> u32 {
    let mut depth = 0;
    for &o in open.iter().rev() {
        if matches!(f.body[o], Ins::Op(I::Else)) {
            continue;
        }
        if depth == d {
            // An `if`'s label is reached from its `else` arm too.
            return u32::try_from(o).unwrap_or(NONE);
        }
        depth += 1;
    }
    NONE
}

/// The position after the `end` of opener or `else` `k`.
fn after(end: &[u32], k: usize) -> usize {
    match end[k] {
        NONE => usize::MAX,
        e => e as usize + 1,
    }
}

/// The length of the run at `k` that hands the values on top of the stack
/// on as they are: `local.set`s of distinct locals, then `local.get`s of
/// the same locals in reverse order, as the code that keeps a call's
/// result in a local until its function returns it. Only locals it writes
/// change, which nothing reads on a way out.
fn pass_through(f: &Func, k: usize) -> Option<usize> {
    let sets = f.body[k..]
        .iter()
        .take_while(|i| matches!(i, Ins::Op(I::LocalSet(_))))
        .count();
    if sets == 0 {
        return None;
    }
    let local = |i: &Ins| match *i {
        Ins::Op(I::LocalSet(l) | I::LocalGet(l)) => l,
        _ => NONE,
    };
    let set = &f.body[k..k + sets];
    let get = f.body.get(k + sets..k + 2 * sets)?;
    let mirrored = set
        .iter()
        .rev()
        .zip(get)
        .all(|(s, g)| matches!(g, Ins::Op(I::LocalGet(_))) && local(s) == local(g));
    let distinct = (1..sets).all(|i| !set[..i].iter().any(|s| local(s) == local(&set[i])));
    (mirrored && distinct).then_some(2 * sets)
}

/// The length of the restore of the shadow stack's pointer that starts at
/// `k`: `local.get; [i32.const; i32.add;] global.set` of `Global::Stack`,
/// which reads a local and changes no value on the operand stack.
fn stack_restore(f: &Func, k: usize) -> Option<u8> {
    let stack = |g| f.symbols.global(g) == Global::Stack;
    match f.body.get(k..)? {
        [Ins::Op(I::LocalGet(_)), Ins::GlobalSet(g), ..] if stack(*g) => Some(2),
        [
            Ins::Op(I::LocalGet(_)),
            Ins::Op(I::I32Const(_)),
            Ins::Op(I::I32Add),
            Ins::GlobalSet(g),
            ..,
        ] if stack(*g) => Some(4),
        _ => None,
    }
}
