//! Rule 24 at every independent site in one rebuild (#2926): a tag that
//! a condition picks and a branch then tests is the condition's branch.
//! Emission builds an optional or an enum value as a tag and a payload in
//! locals. A producer that decides the variant from a condition, as a map
//! probe, a checked list read or a parse does, sets the tag to a constant
//! in each arm of an `if`; a `match`, an `unwrap_or` or a `let ... else`
//! consumer then tests that tag. Cranelift and V8 keep both branches and
//! the join between them.
//!
//! The site is `T; if A else B end; R; block*; local.get x; i32.eqz*;
//! (br_if | br_table)`, where each of `A` and `B` leaves `x` a constant
//! where it falls through and `x` changes nowhere else. `R` is a
//! straight-line run of at most [`SHARED`] instructions, such as a
//! default value's copy or a release; for an `if (result i32)` it takes
//! the value into `x`. Each arm's constant decides the test, so the arm
//! runs its own copy of `R` and branches straight to its target, and the
//! test goes: `block*; T; if A R [br t_A] else B R [br t_B] end`, the
//! `if` void once each arm's `R` takes its value. Block openers have no
//! effect, so the producer moves inside them, its condition `T` with it.
//! The local rules then drop the dead tag writes, and rule 5 turns `if A
//! else br end` into one `br_if`. Where the value feeds the test with no
//! `R`, the arms branch the same way and a `drop` takes the value.
//!
//! This is LLVM's `JumpThreading` over a phi of constants
//! (`JumpThreadingPass::processThreadableEdges`, which duplicates the
//! block between the phi and the branch up to `BBDupThreshold`), and
//! rustc's MIR `JumpThreading`, which threads a `SwitchInt` over a
//! discriminant each predecessor sets to a constant. hd differs in two
//! ways. Wasm has no `goto`, so an arm reaches the target by a `br` from
//! inside the structured `if`; that needs the target's block opened
//! before the producer, so only block openers may follow `R`. And the
//! test is removed, not kept for other predecessors: every path into it
//! comes from one of the two arms.
//!
//! Branch depths change as the producer moves into the blocks: as in
//! rule 19 ([`super::chains`]), every branch names its target by the
//! instruction that opens it, and one last pass turns names into depths.
//!
//! Cost: one pass over the body for the sites' tails, then, only when one
//! has the shape, one pass to name targets, one for the locals' writes and
//! one for the openers' ends. Each arm walks its own top level, skipping a
//! nested block in one step, so an instruction is walked for one site
//! only; the condition's start walks back at most `OPERAND_REACH`
//! instructions. One rebuild and one pass to name depths: linear in the
//! body per round. A site inside another's waits a round, as in rule 19.

use super::chains::{NONE, Names, Out, names, takes_values, word};
use super::{Arity, Func, I, Ins, counts, effect, operand_start};
use crate::module::Symbols;
use hd_base::SliceSort as _;
use wasm_encoder::{BlockType, ValType};

/// Where an arm goes when it ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Falls {
    /// It never reaches its end: it branches, returns or traps first.
    Never,
    /// It reaches its end with this constant in the tested local.
    With(i32),
}

/// How many instructions between the producer and the test each arm
/// takes a copy of, as LLVM's `BBDupThreshold` (6) bounds the block that
/// `JumpThreading` duplicates.
pub const SHARED: usize = 6;

/// A site's tail after its `end`: the tested local, where the shared run
/// `R` starts, the first opener, the `local.get` that starts the test,
/// and the branch that ends it.
#[derive(Clone, Copy)]
struct Tail {
    x: Option<u32>,
    after: usize,
    openers: usize,
    get: usize,
    test: usize,
}

/// A site to rewrite: the condition's start, the `if`, its `else` and
/// `end`, its tail, and how each arm ends and where it branches, if
/// anywhere. An `if (result i32)` whose value `R` takes is void once each
/// arm runs its own `R`.
#[derive(Clone, Copy)]
struct Plan {
    j: usize,
    s: usize,
    e: usize,
    n: usize,
    tail: Tail,
    then: (Falls, Option<u32>),
    otherwise: (Falls, Option<u32>),
}

/// The tail of the `if` that ends at `n`, if it is a tag test: after
/// the `end`, a straight-line run `R` of at most [`SHARED`] instructions,
/// block openers, a `local.get x`, then `i32.eqz`s and the branch. `R`
/// leaves the stack as it found it, except that it takes an `if (result
/// i32)`'s value, with a `local.set x` while that value is alone on the
/// stack. Or the value feeds the test directly, with no `R`.
fn tail(b: &[Ins], result: bool, n: usize, arity: &Arity, symbols: &Symbols) -> Option<Tail> {
    let after = n + 1;
    if result {
        let test = eqz_end(b, after);
        if matches!(b.get(test)?, Ins::Op(I::BrIf(_) | I::BrTable(..))) {
            return Some(Tail {
                x: None,
                after,
                openers: after,
                get: after,
                test,
            });
        }
    }
    // The values `R` holds, the `if`'s own value at the bottom until a
    // `local.set` takes it into `x`.
    let mut depth = usize::from(result);
    let mut x = None;
    let mut at = after;
    loop {
        crate::work::control(1);
        if depth == 0
            && let Some(tail) = test_at(b, x, after, at)
        {
            return Some(tail);
        }
        if at - after == SHARED {
            return None;
        }
        // A control instruction has no effect here: `R` ends before it.
        let i = b.get(at)?;
        let (pops, pushes) = effect(i, arity, symbols)?;
        if result && x.is_none() && pops >= depth {
            let (Ins::Op(I::LocalSet(l)), 1) = (i, depth) else {
                return None;
            };
            x = Some(*l);
        }
        depth = depth.checked_sub(pops)? + pushes;
        at += 1;
    }
}

/// The test that starts with the block openers at `openers`, if one.
fn test_at(b: &[Ins], x: Option<u32>, after: usize, openers: usize) -> Option<Tail> {
    let mut at = openers;
    while matches!(b.get(at)?, Ins::Op(I::Block(BlockType::Empty))) {
        crate::work::control(1);
        at += 1;
    }
    let Ins::Op(I::LocalGet(y)) = *b.get(at)? else {
        return None;
    };
    if x.is_some_and(|x| x != y) {
        return None;
    }
    let test = eqz_end(b, at + 1);
    matches!(b.get(test)?, Ins::Op(I::BrIf(_) | I::BrTable(..))).then_some(Tail {
        x: Some(y),
        after,
        openers,
        get: at,
        test,
    })
}

/// The first instruction at or past `at` that is no `i32.eqz`.
fn eqz_end(b: &[Ins], mut at: usize) -> usize {
    while matches!(b.get(at), Some(Ins::Op(I::I32Eqz))) {
        crate::work::control(1);
        at += 1;
    }
    at
}

/// How arm `from..to` ends: the constant it leaves in local `x`, or as
/// its one result where `x` is `None`, when it falls through. `None` when
/// that is not a known constant. Each top-level write of `x` adds one to
/// `wrote`; a nested one is the caller's to rule out by count.
fn arm(
    b: &[Ins],
    ends: &[u32],
    (from, to): (usize, usize),
    x: Option<u32>,
    wrote: &mut u32,
    arity: &Arity,
    symbols: &Symbols,
) -> Option<Falls> {
    // Each stack slot: the constant pushed into it, if one.
    let mut stack: Vec<Option<i32>> = Vec::new();
    let mut last = None;
    let mut at = from;
    while at < to {
        crate::work::control(1);
        let mut pops = 0;
        let mut pushes = 0;
        match &b[at] {
            Ins::Op(I::I32Const(c)) => stack.push(Some(*c)),
            Ins::Op(I::LocalSet(l) | I::LocalTee(l)) => {
                let value = *stack.last()?;
                if matches!(b[at], Ins::Op(I::LocalSet(_))) {
                    stack.pop();
                }
                if Some(*l) == x {
                    *wrote += 1;
                    last = Some(value);
                }
            }
            Ins::Op(I::Block(bt) | I::Loop(bt) | I::If(bt)) => {
                pops = usize::from(matches!(b[at], Ins::Op(I::If(_))));
                pushes = match bt {
                    BlockType::Empty => 0,
                    BlockType::Result(_) => 1,
                    BlockType::FunctionType(_) => return None,
                };
                at = ends[at] as usize;
            }
            Ins::Op(I::Br(_) | I::BrTable(..) | I::Return | I::Unreachable) => {
                return Some(Falls::Never);
            }
            Ins::Op(I::BrIf(_)) => pops = 1,
            i => (pops, pushes) = effect(i, arity, symbols)?,
        }
        stack.truncate(stack.len().checked_sub(pops)?);
        stack.extend(std::iter::repeat_n(None, pushes));
        at += 1;
    }
    let value = match x {
        Some(_) => last?,
        None => match stack[..] {
            [value] => value,
            _ => return None,
        },
    };
    value.map(Falls::With)
}

/// The label name the test at `test`, after `eqz` flips, picks for `c`;
/// `None` when it falls through.
fn target(b: &[Ins], names: &Names, test: usize, eqz: usize, c: i32) -> Option<u32> {
    let v = match eqz {
        0 => c,
        k => i32::from((c == 0) == (k % 2 == 1)),
    };
    if let Ins::Op(I::BrIf(_)) = b[test] {
        return (v != 0).then_some(names.of[test]);
    }
    // A `br_table`: its entry for `v`, else its default.
    let (list, default) = &names.tables[names.of[test] as usize];
    let k = usize::try_from(v.cast_unsigned()).ok();
    Some(k.and_then(|k| list.get(k)).copied().unwrap_or(*default))
}

/// Rule 24 at every site of `sites` whose instructions overlap no other
/// taken site's, outermost first, in one rebuild. Whether it rewrote one.
pub fn run(f: &mut Func, sites: &[(usize, Option<usize>, usize, bool)], arity: &Arity) -> bool {
    let b = &f.body;
    let candidates: Vec<_> = sites
        .iter()
        .filter_map(|&(s, e, n, targeted)| {
            crate::work::control(1);
            let result = match b[s] {
                Ins::Op(I::If(BlockType::Empty)) => false,
                Ins::Op(I::If(BlockType::Result(ValType::I32))) => true,
                _ => return None,
            };
            // A branch to the producer's own `if` reaches the test with
            // whatever the arm held.
            let e = e.filter(|_| !targeted)?;
            Some((s, e, n, result, tail(b, result, n, arity, &f.symbols)?))
        })
        .collect();
    if candidates.is_empty() {
        return false;
    }
    let names = names(f);
    let (_, writes) = counts(f);
    // Each opener's `end`.
    let mut ends = vec![0u32; b.len()];
    let mut open = Vec::new();
    for (at, ins) in b.iter().enumerate() {
        crate::work::control(1);
        if let Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) = ins {
            open.push(at);
        } else if let (Ins::Op(I::End), Some(start)) = (ins, open.last()) {
            ends[*start] = word(at);
            open.pop();
        }
    }
    let mut plans: Vec<Plan> = candidates
        .into_iter()
        .filter_map(|(s, e, n, result, tail)| {
            // `R` runs after the arm's constant as before, so it must
            // leave the tested local alone, but for the set that takes an
            // `if (result i32)`'s value.
            if !result
                && tail.x.is_some_and(|x| {
                    b[tail.after..tail.openers]
                        .iter()
                        .any(|i| matches!(i, Ins::Op(I::LocalSet(l) | I::LocalTee(l)) if *l == x))
                })
            {
                return None;
            }
            let mut wrote = 0;
            // The arms write the tested local; an `if (result i32)` leaves
            // the constant as its result instead.
            let tested = if result { None } else { tail.x };
            let then = arm(b, &ends, (s + 1, e), tested, &mut wrote, arity, &f.symbols)?;
            let otherwise = arm(b, &ends, (e + 1, n), tested, &mut wrote, arity, &f.symbols)?;
            // The arms' top-level writes are the tag's only ones; for an
            // `if (result i32)`, the set in `R` is.
            let only = if result { 1 } else { wrote };
            if tail.x.is_some_and(|x| writes[x as usize] != only) {
                return None;
            }
            let eqz = tail.test - tail.get - usize::from(tail.x.is_some());
            let pick = |falls: Falls| match falls {
                Falls::Never => Some((falls, None)),
                Falls::With(c) => {
                    let t = target(b, &names, tail.test, eqz, c);
                    // Inside the `if`, a branch reaches no stack values.
                    match t {
                        Some(t) if takes_values(f, &names, t) => None,
                        t => Some((falls, t)),
                    }
                }
            };
            let (then, otherwise) = (pick(then)?, pick(otherwise)?);
            // The producer moves into the openers: its condition with it.
            let j = if tail.get > tail.openers {
                operand_start(b, s, arity, &f.symbols)?
            } else {
                s
            };
            Some(Plan {
                j,
                s,
                e,
                n,
                tail,
                then,
                otherwise,
            })
        })
        .collect();
    if plans.is_empty() {
        return false;
    }
    plans.sort_stable_by_key(|p| (p.j, std::cmp::Reverse(p.tail.test)));
    let mut taken = Vec::with_capacity(plans.len());
    let mut end = None;
    for p in plans {
        if end.is_none_or(|end| p.j > end) {
            end = Some(p.tail.test);
            taken.push(p);
        }
    }
    let body = std::mem::take(&mut f.body);
    let mut out = Out::new(&body, &names, f, 2 * taken.len());
    let mut at = 0;
    for p in taken {
        let Plan {
            j,
            s,
            e,
            n,
            tail,
            then,
            otherwise,
        } = p;
        let origin = out.origins.first(tail.get..tail.test + 1);
        out.copy(at, j);
        out.copy(tail.openers, tail.get);
        // Each arm that reaches its end runs its copy of `R`, then
        // branches where the test sent its constant.
        let arm_end = |out: &mut Out<'_>, (falls, target): (Falls, Option<u32>)| {
            if falls != Falls::Never {
                out.copy(tail.after, tail.openers);
            }
            if let Some(t) = target {
                out.add(I::Br(0), t, origin);
            }
        };
        out.copy(j, s);
        if tail.x.is_some() && matches!(body[s], Ins::Op(I::If(BlockType::Result(_)))) {
            let at_if = out.origins.first(s..s + 1);
            out.add(I::If(BlockType::Empty), word(s), at_if);
        } else {
            out.copy(s, s + 1);
        }
        out.copy(s + 1, e);
        arm_end(&mut out, then);
        out.copy(e, n);
        arm_end(&mut out, otherwise);
        out.copy(n, tail.after);
        // The test took the result; no instruction takes it now.
        if tail.x.is_none() {
            out.add(I::Drop, NONE, origin);
        }
        at = tail.test + 1;
    }
    out.copy(at, body.len());
    out.settle(f);
    true
}
