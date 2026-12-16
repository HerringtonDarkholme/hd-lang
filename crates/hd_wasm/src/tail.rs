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
//! First, a marked call of the function itself whose result only
//! wrapping adds take on the way out becomes a jump back to the body's
//! start, with an accumulator for the adds' other operands
//! ([`loop_back`], #2915): tail recursion elimination, as LLVM's
//! `TailRecursionElimination` does.
//!
//! **Tail position** is read on the final code: after the call come only
//! `end`s that fall through, an `else` that jumps to its `end`, `br` to
//! a `block` or `if` whose end leads on or to the function's label, a
//! result kept in locals and read back, there or past such branches, a
//! `return`, and the end of the body. **The frame:** a function that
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

use crate::module::{Func, Global, Ins, Site, SymId, Val};
use crate::op::{LabelListId, Op as I};
use hd_base::HashSet;
use wasm_encoder::{BlockType, ValType};

/// No position.
const NONE: u32 = u32::MAX;

/// Lowers `f`'s marked calls, `f` being function `me`: first its calls
/// of itself into jumps back to its start ([`loop_back`]), then the rest.
/// `results` gives a direct callee's result types, when it is known.
pub fn lower(f: &mut Func, me: SymId, results: &dyn Fn(&Ins) -> Option<Vec<Val>>) {
    if !f.body.iter().any(marked) || (loop_back(f, me) && !f.body.iter().any(marked)) {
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
                .or_else(|| exits.pass.get(j).map(|&l| l as usize).filter(|&l| l != 0))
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
    /// Per position, the length of a pass-through run there ([`pass_runs`]).
    pass: Vec<u32>,
}

impl Exits {
    fn new(f: &Func) -> Self {
        let n = f.body.len();
        crate::work::tail_loops(2 * n);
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
        // Per position, the first one from there that control reaches
        // through `end`s, `else`s, `br`s to a block and restores alone.
        let pass = pass_runs(f);
        let mut real: Vec<usize> = (0..=n).collect();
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
                _ => match (
                    stack_restore(f, k),
                    Some(pass[k] as usize).filter(|&l| l != 0),
                ) {
                    (Some(l), _) => {
                        len[k] = l;
                        k + usize::from(l)
                    }
                    (None, Some(l)) => {
                        exit[k] = exit.get(k + l).copied().unwrap_or(false);
                        restore[k] = restore.get(k + l).copied().unwrap_or(NONE);
                        continue;
                    }
                    (None, None) => {
                        // A result kept in a local until a branch's target
                        // reads it back; a read passes the restores before
                        // it on to those after it.
                        if let Ins::Op(I::LocalSet(t)) = f.body[k] {
                            let q = real[k + 1];
                            if q < n && matches!(f.body[q], Ins::Op(I::LocalGet(g)) if g == t) {
                                exit[k] = exit[q + 1];
                                restore[k] = restore[k + 1];
                            }
                        } else if matches!(f.body[k], Ins::Op(I::LocalGet(_))) {
                            restore[k] = restore[k + 1];
                        }
                        continue;
                    }
                },
            };
            if on > n {
                continue;
            }
            real[k] = real[on];
            exit[k] = exit[on];
            restore[k] = if len[k] != 0 {
                u32::try_from(k).unwrap_or(NONE)
            } else {
                restore[on]
            };
        }
        Self {
            exit,
            restore,
            len,
            pass,
        }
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

/// Per position, the length of the run there that hands the values on top
/// of the stack on as they are, or 0: `local.set`s of distinct locals,
/// then `local.get`s of the same locals in reverse order, as the code that
/// keeps a call's result in a local until its function returns it. Only
/// locals it writes change, which nothing reads on a way out.
///
/// A run from position `k` is the suffix of the maximal `local.set` run
/// holding `k`, so one pass per maximal run answers all its positions: the
/// suffix of `s` sets qualifies when the `local.get`s after the run mirror
/// at least `s` sets, and the last `s` sets name distinct locals. Each
/// maximal run of `m` sets costs O(m), so the whole body is O(n); asking
/// each position alone rescanned its suffix, O(m^3) for one run.
fn pass_runs(f: &Func) -> Vec<u32> {
    let n = f.body.len();
    let mut out = vec![0u32; n];
    let set = |k: usize| match f.body[k] {
        Ins::Op(I::LocalSet(l)) => Some(l),
        _ => None,
    };
    let mut seen = HashSet::default();
    let mut k = 0;
    while k < n {
        if set(k).is_none() {
            k += 1;
            continue;
        }
        let start = k;
        while k < n && set(k).is_some() {
            k += 1;
        }
        let m = k - start;
        let mirror = (0..m)
            .take_while(|&j| {
                matches!(f.body.get(k + j), Some(Ins::Op(I::LocalGet(g))) if set(k - 1 - j) == Some(*g))
            })
            .count();
        seen.clear();
        let distinct = (0..m)
            .take_while(|&j| set(k - 1 - j).is_some_and(|l| seen.insert(l)))
            .count();
        crate::work::tail_loops(m + mirror + distinct);
        let fits = mirror.min(distinct);
        for (o, slot) in out[start..k].iter_mut().enumerate() {
            let s = m - o;
            if s <= fits {
                *slot = u32::try_from(2 * s).unwrap_or(0);
            }
        }
    }
    out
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

/// What a marked call of the function itself computes on its way out,
/// when that only adds to its result (`hd_tir::own::tail`, rule 5).
#[derive(Default)]
struct Way {
    /// The code that computes, at the call, the sum of what its way out
    /// adds to the call's result: the settled values and adds in order,
    /// without the call's result (an add of it passes the other operand).
    sum: Vec<Ins>,
    /// Whether `sum` leaves that sum on the stack; else nothing is added.
    sums: bool,
    /// The locals `sum` reads.
    reads: Vec<u32>,
    /// The restores of the shadow stack on the way out, in order.
    restores: Vec<Ins>,
}

/// A value on the stack after the call at `k`, in [`way`]'s walk.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The call's result, which the jump never computes.
    Call,
    /// The call's result plus the sum so far, which is the sum.
    Sum,
    /// A settled value, or one computed before the call.
    Other,
}

/// The way out of the marked call at `k`, if it only adds to the call's
/// result: the run right after the call of adds and settled values
/// (`local.get`, constants, arithmetic that cannot trap), where an add of
/// the result and another value is the result's only use, and from its
/// end with the result alone on the stack a way out ([`Exits`]). The run
/// is the call's own code, which the jump copies; a value it takes from
/// below the call's result was computed before the call.
fn way(f: &Func, exits: &Exits, k: usize) -> Option<Way> {
    let mut stack = vec![Held::Call];
    let mut w = Way::default();
    let mut j = k + 1;
    let pop = |stack: &mut Vec<Held>| stack.pop().unwrap_or(Held::Other);
    while let Some(&ins) = f.body.get(j) {
        crate::work::tail_loops(1);
        match ins {
            Ins::Op(I::LocalGet(l)) if stack_restore(f, j).is_none() => {
                stack.push(Held::Other);
                w.reads.push(l);
                w.sum.push(ins);
            }
            Ins::Op(I::I32Const(_) | I::I64Const(_)) => {
                stack.push(Held::Other);
                w.sum.push(ins);
            }
            Ins::Op(I::I32Add | I::I64Add) => match (pop(&mut stack), pop(&mut stack)) {
                (Held::Other, Held::Other) => {
                    stack.push(Held::Other);
                    w.sum.push(ins);
                }
                (Held::Call, Held::Other) | (Held::Other, Held::Call) => stack.push(Held::Sum),
                (Held::Sum, Held::Other) | (Held::Other, Held::Sum) => {
                    stack.push(Held::Sum);
                    w.sum.push(ins);
                }
                _ => return None,
            },
            Ins::Op(op) if let Some(arity) = settled(op) => {
                for _ in 0..arity {
                    if pop(&mut stack) != Held::Other {
                        return None;
                    }
                }
                stack.push(Held::Other);
                w.sum.push(ins);
            }
            _ => break,
        }
        j += 1;
    }
    if !matches!(stack[..], [Held::Call | Held::Sum]) || !exits.exit[j] {
        return None;
    }
    w.sums = stack == [Held::Sum];
    w.restores = exits.restores(f, j);
    crate::work::tail_loops(w.restores.len());
    Some(w)
}

/// How many operands `op` takes, when it is integer arithmetic that
/// cannot trap.
fn settled(op: I) -> Option<usize> {
    match op {
        I::I32Sub
        | I::I32Mul
        | I::I32And
        | I::I32Or
        | I::I32Xor
        | I::I32Shl
        | I::I32ShrS
        | I::I32ShrU
        | I::I64Sub
        | I::I64Mul
        | I::I64And
        | I::I64Or
        | I::I64Xor
        | I::I64Shl
        | I::I64ShrS
        | I::I64ShrU => Some(2),
        I::I32Eqz | I::I32WrapI64 | I::I64ExtendI32S | I::I64ExtendI32U => Some(1),
        _ => None,
    }
}

/// Turns `f`'s marked calls of itself (`me`) whose way out only adds to
/// their result ([`way`]) into jumps back to its start, and says whether
/// it did: tail recursion elimination with an accumulator (#2915), as
/// LLVM's `TailRecursionElimination` does with its `accumulator.tr` and
/// Pion's `pir_tco` with `__tco_acc`. The body becomes
/// `loop … return end unreachable`, or with a sum to keep
/// `block (result T) loop (result T) … end end local.get acc T.add`, so
/// every way out adds the accumulator: a `return` adds it first, and a
/// branch to the function's label goes to the outer block.
///
/// A call becomes, with its arguments on the stack: each argument set to
/// its parameter (through a spare local when the sum reads the
/// parameter), the sum added to the accumulator, the shadow stack's
/// restores of its way out, then `br` to the loop. The frame is given
/// back and taken again, as a `return_call` would. The loop starts with a
/// zero for each local the body may read before it sets it on some path,
/// the value the function's entry gave it. Wrapping addition is associative and commutative,
/// so `acc + (d + f(x))` is `(acc + d) + f(x)`; the adds cannot trap, and
/// the settled values the jump computes early cannot either.
///
/// Cost: O(instructions). One pass for the ways out ([`Exits`]); per
/// marked call of itself, the run of adds right after it, which is its
/// own code, and the restores on its way out, which the jump copies as a
/// `return_call` does; one forward pass for the locals read before they
/// are set; one rebuild, which writes each jump in the size of its call's
/// arguments and run, and the zeros once. A body with no marked call
/// pays one scan.
fn loop_back(f: &mut Func, me: SymId) -> bool {
    let exits = Exits::new(f);
    let n = f.body.len();
    let mut ways: Vec<Option<Way>> = Vec::new();
    ways.resize_with(n, || None);
    let mut any = false;
    for (k, ins) in f.body.iter().enumerate() {
        if let Ins::Call(id, site) = *ins
            && site.tail
            && id == me
        {
            ways[k] = way(f, &exits, k);
            any |= ways[k].is_some();
        }
    }
    if !any {
        return false;
    }
    let sums = ways.iter().flatten().any(|w| w.sums);
    let add = match f.results[..] {
        [Val::I32] => I::I32Add,
        [Val::I64] => I::I64Add,
        // Unused: nothing is added.
        _ if !sums => I::I32Add,
        // ruled out: only an `i32.add` or `i64.add` takes the result.
        _ => return false,
    };
    let fresh = reads_before_set(f);
    let acc = sums.then(|| f.local(f.results[0]));
    let val = |f: &Func, l: u32| {
        let l = l as usize;
        f.params
            .get(l)
            .or_else(|| f.locals.get(l - f.params.len()))
            .copied()
            .unwrap_or(Val::I32)
    };
    let mut head = match acc {
        Some(_) => {
            let t = BlockType::Result(val_type(f.results[0]));
            vec![Ins::Op(I::Block(t)), Ins::Op(I::Loop(t))]
        }
        None => vec![Ins::Op(I::Loop(BlockType::Empty))],
    };
    // Each turn starts with the zeros the function's entry gave.
    for &l in &fresh {
        head.extend([Ins::Op(I::zero(val(f, l))), Ins::Op(I::LocalSet(l))]);
    }
    let params = u32::try_from(f.params.len()).unwrap_or(0);
    // One fresh local per parameter a sum reads, shared by the jumps.
    let mut spare: Vec<Option<u32>> = vec![None; f.params.len()];
    crate::work::tail_loops(n);
    let mut open = 0u32;
    // After a jump, the code up to its block's `end` or `else`, which
    // nothing reaches, and the blocks it opens.
    let mut dead: Option<u32> = None;
    f.rewrite(head, |f, at, ins, out| {
        match (dead, ins) {
            (Some(d), Ins::Op(I::Block(_) | I::Loop(_) | I::If(_))) => {
                dead = Some(d + 1);
                return;
            }
            (Some(d @ 1..), Ins::Op(I::End)) => {
                dead = Some(d - 1);
                return;
            }
            (Some(0), Ins::Op(I::End | I::Else)) => dead = None,
            (Some(_), _) => return,
            (None, _) => {}
        }
        match ins {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
                open += 1;
                out.push(ins);
            }
            Ins::Op(I::End) => {
                open = open.saturating_sub(1);
                out.push(ins);
            }
            // A branch to the function's label: to the outer block, or with
            // no sum to the function's label still.
            Ins::Op(I::Br(d)) if d >= open => out.push(Ins::Op(I::Br(d + 1))),
            Ins::Op(I::BrIf(d)) if d >= open => out.push(Ins::Op(I::BrIf(d + 1))),
            Ins::Op(I::BrTable(id, default)) => {
                let shift = |d: u32| if d >= open { d + 1 } else { d };
                let list: Vec<u32> = f.labels[id.0 as usize].iter().map(|&d| shift(d)).collect();
                let id = LabelListId(u32::try_from(f.labels.len()).unwrap_or(u32::MAX));
                f.labels.push(list);
                out.push(Ins::Op(I::BrTable(id, shift(default))));
            }
            Ins::Op(I::Return) if let Some(acc) = acc => {
                out.extend([Ins::Op(I::LocalGet(acc)), Ins::Op(add), ins]);
            }
            Ins::Call(..) if ways[at].is_some() => {
                let Some(w) = ways[at].take() else { return };
                let mut copies = Vec::new();
                let mut read = vec![false; params as usize];
                for &l in &w.reads {
                    if let Some(r) = read.get_mut(l as usize) {
                        *r = true;
                    }
                }
                for p in (0..params).rev() {
                    if read[p as usize] {
                        let t = match spare[p as usize] {
                            Some(t) => t,
                            None => *spare[p as usize].insert(f.local(val(f, p))),
                        };
                        out.push(Ins::Op(I::LocalSet(t)));
                        copies.push((p, t));
                    } else {
                        out.push(Ins::Op(I::LocalSet(p)));
                    }
                }
                out.extend(w.sum);
                if let Some(acc) = acc
                    && w.sums
                {
                    out.extend([
                        Ins::Op(I::LocalGet(acc)),
                        Ins::Op(add),
                        Ins::Op(I::LocalSet(acc)),
                    ]);
                }
                for (p, t) in copies {
                    out.extend([Ins::Op(I::LocalGet(t)), Ins::Op(I::LocalSet(p))]);
                }
                out.extend(w.restores);
                out.push(Ins::Op(I::Br(open)));
                dead = Some(0);
            }
            _ => out.push(ins),
        }
    });
    let tail = match acc {
        Some(acc) => vec![
            Ins::Op(I::End),
            Ins::Op(I::End),
            Ins::Op(I::LocalGet(acc)),
            Ins::Op(add),
        ],
        None => vec![Ins::Op(I::Return), Ins::Op(I::End), Ins::Op(I::Unreachable)],
    };
    f.append_root(tail);
    true
}

fn val_type(v: Val) -> ValType {
    match v {
        Val::I32 => ValType::I32,
        Val::I64 => ValType::I64,
        Val::F32 => ValType::F32,
        Val::F64 => ValType::F64,
        Val::V128 => ValType::V128,
    }
}

/// The locals after the parameters that `f` may read before it sets them
/// on some path, and so reads as the zero the function's entry gave
/// them: a set counts until the end of its block, or its arm (the
/// definite assignment of Wasm's non-defaultable locals). One pass, each
/// local set once per open block that undoes it.
fn reads_before_set(f: &Func) -> Vec<u32> {
    let params = f.params.len();
    let total = params + f.locals.len();
    let mut set = vec![false; total];
    let mut read = vec![false; total];
    let mut log: Vec<usize> = Vec::new();
    let mut marks: Vec<usize> = Vec::new();
    let undo = |set: &mut [bool], log: &mut Vec<usize>, to: usize| {
        for l in log.drain(to..) {
            set[l] = false;
        }
    };
    crate::work::tail_loops(f.body.len());
    for ins in &f.body {
        // Only block structure and local access change the answer.
        let Ins::Op(op) = ins else { continue };
        if matches!(op, I::Block(_) | I::Loop(_) | I::If(_)) {
            marks.push(log.len());
        } else if matches!(op, I::Else | I::End) {
            let to = if matches!(op, I::End) {
                marks.pop()
            } else {
                marks.last().copied()
            };
            if let Some(m) = to {
                undo(&mut set, &mut log, m);
            }
        } else if let I::LocalGet(l) = *op {
            let l = l as usize;
            if l >= params && l < total && !set[l] {
                read[l] = true;
            }
        } else if let I::LocalSet(l) | I::LocalTee(l) = *op {
            let l = l as usize;
            if l < total && !set[l] {
                set[l] = true;
                log.push(l);
            }
        }
    }
    (params..total)
        .filter(|&l| read[l])
        .filter_map(|l| u32::try_from(l).ok())
        .collect()
}
