//! Conditional updates and two-way values as selects (#2936), on owned
//! TIR, after the bounds proofs. `if c: n += k` branches on every
//! iteration of a counting loop, and Cranelift keeps the branch, which
//! mispredicts on irregular data (sieve's flags). An `If` whose arms do
//! nothing a branch must guard becomes straight-line code:
//!
//! - **A conditional update.** One arm is `n = n op v`, the other empty,
//!   where `n` is a local of integer type that lives in Wasm locals and
//!   `op` has a right identity `e` (`+ - | ^ << >>`: 0, `*`: 1, `&`: all
//!   ones). It becomes `n = n op select(c, v, e)` (`select(c, e, v)` when
//!   the update is the `else` arm): when `c` is false the update stores
//!   `n` back. LLVM reaches the same form in two steps: `SimplifyCFG`'s
//!   `FoldTwoEntryPHINode` speculates the arm into `select(c, n op v, n)`,
//!   and `InstCombine`'s `foldSelectIntoOp` moves the select into the
//!   operand. An operator that a checked build checks (`+ - * << >>`)
//!   qualifies only where overflow wraps: a checked `n + v` would run its
//!   check on every iteration, not only where the branch was taken.
//! - **A two-way value.** `if c: a else: b` of a scalar type, each arm
//!   computing nothing but reads of locals, becomes `select(c, a, b)`
//!   (`FoldTwoEntryPHINode` with nothing to speculate).
//!
//! The arms may read locals: a bare local's read has no effect and never
//! panics, so it runs unconditionally. So may a scalar local's read under
//! an identity coercion, which the checker puts in an arm to give both
//! arms the `If`'s type and which the backend emits as nothing (#3030:
//! the sort's `if goes: start else: back`). Anything else in an arm keeps the
//! branch: a call, an element or field read, a second store, a nested
//! `if`. The condition is evaluated before the `If` in both forms, so
//! unlike the arms it may be anything, a call or a checked element read
//! among them, as for `FoldTwoEntryPHINode`. The backend lowers the
//! scalar `select` of a 1 and a 0 to the condition itself, zero-extended
//! (`InstCombine`'s `select c, 1, 0` to `zext c`), and any other to Wasm's
//! `select`, which Cranelift lowers to a conditional move.
//!
//! - **A short-circuit operator with a cheap right side.** `a || r` and
//!   `a && r` branch around `r`'s block. When that block only reads
//!   locals, reads scalar elements whose bounds checks `prove` removed,
//!   and computes operations that never trap, running it whatever `a`
//!   gives changes nothing a program can see, so the operator becomes the
//!   eager `a | r` (`a & r`) of two `bool`s: LLVM `SimplifyCFG`'s
//!   `SpeculativelyExecuteBB` and `FoldBranchToCommonDest` hoist such
//!   cheap, safe instructions above the branch the same way. An unchecked
//!   element read is safe where it moves: `prove` never draws a bound from
//!   an `||` or `&&` operand, only from loop tests, `if`s and dominating
//!   checks, each of which holds before the operator as well as in its
//!   right side. `is_top = is_top || counts[x] > min` in a counting scan
//!   then runs straight through (#2863). An operator whose value is an
//!   `if`'s or a loop's test, directly, through `!`, or as an operand of
//!   another such operator, keeps its branch: there each side is its own
//!   predicted branch, which an eager `|` would serialise behind both
//!   sides' compares. LLVM splits a branch on such an `or` back into two
//!   branches the same way (`SelectionDAGBuilder::visitBr`'s
//!   `FindMergedConditions`).
//!
//! It runs after `prove`, whose interval facts read a conditional step
//! as it is written, and before the owned verifier.
//!
//! Cost: one pass over the tags; per `If` its arms' members, each
//! instruction in at most one arm tested (an arm is never another
//! candidate's arm); a binary search of the storage rows per update; then
//! one rebuild of each touched block record and one renumbering walk
//! ([`hd_tir::own::reorder`]). Linear in the body.

use hd_base::SliceSort as _;
use hd_tir::ir::{Body, Coercion, NONE, PrimOp, ReadMode, Ref, Tag, Topology, place, u32_of};
use hd_types::{Prim, Ty};

#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    /// Work units of [`run`] on this thread, for the counted test.
    static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn charge(n: usize) {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + n));
    #[cfg(not(test))]
    let _ = n;
}

/// One `If` to rewrite.
enum Plan {
    /// The `If` at `at`, whose arm `arm` (the other arm `other`, `NONE`
    /// or an empty block) updates a local with operation `prim`, whose
    /// operand `slot` becomes `select(c, v, e)`, or `select(c, e, v)`
    /// when `then` is false.
    Update {
        at: u32,
        arm: u32,
        other: u32,
        prim: u32,
        slot: usize,
        then: bool,
    },
    /// The value `If` at `at` with arms `arms`, each only reads.
    Value { at: u32, arms: [u32; 2] },
    /// The `||` or `&&` at `at` whose right side, block `rhs`, runs
    /// unconditionally as the eager `op` of the two `bool`s.
    Eager { at: u32, rhs: u32, op: PrimOp },
}

/// Rewrites `b`'s conditional updates and two-way values as selects;
/// whether it changed anything. `wraps`: integer overflow wraps (the
/// release profile), so `+ - * << >>` qualify.
///
/// # Errors
/// A malformed body the renumbering refuses.
pub fn run(b: &mut Body, wraps: bool) -> Result<bool, String> {
    let n = b.len();
    charge(n);
    if !b
        .tags
        .iter()
        .any(|t| matches!(t, Tag::If | Tag::Or | Tag::And))
    {
        return Ok(false);
    }
    let topo = Topology::new(b);
    let tests = branch_tests(b);
    let plans: Vec<Plan> = (0..n)
        .filter_map(|i| match b.tags[i] {
            Tag::If => plan(b, &topo, wraps, u32_of(i)),
            Tag::Or | Tag::And if !tests[i] => eager(b, &topo, wraps, u32_of(i)),
            _ => None,
        })
        .collect();
    if plans.is_empty() {
        return Ok(false);
    }
    rewrite(b, &topo, &plans)?;
    Ok(true)
}

/// The plan for `If` `at`, or `None` where it keeps its branch.
fn plan(b: &Body, topo: &Topology, wraps: bool, at: u32) -> Option<Plan> {
    let [then, otherwise] = match *b.record(b.data[at as usize][1]) {
        [t, e] => [t, e],
        [t] => [t, NONE],
        _ => return None,
    };
    let ty = b.ty[at as usize];
    if ty == Ty::VOID {
        let (arm, other, then) = if empty(b, topo, otherwise) {
            (then, otherwise, true)
        } else if empty(b, topo, then) {
            (otherwise, then, false)
        } else {
            return None;
        };
        let (prim, slot) = update(b, topo, wraps, arm)?;
        return Some(Plan::Update {
            at,
            arm,
            other,
            prim,
            slot,
            then,
        });
    }
    let value = scalar(ty);
    (value && reads_only(b, topo, then) && reads_only(b, topo, otherwise)).then_some(Plan::Value {
        at,
        arms: [then, otherwise],
    })
}

/// Which instructions are an `If`'s test: its condition, and through a
/// `!`, an `||` or `&&` that is one, a block or scope whose value is one
/// (an inlined call's), or a read of a local stored only once, that
/// operator's operand and right side, the block's tail and break values,
/// or the stored value. Each instruction is marked once, so the work is
/// linear in the body.
fn branch_tests(b: &Body) -> Vec<bool> {
    const MANY: u32 = NONE - 1;
    let n = b.len();
    let mut once = vec![NONE; b.local_ty.len()];
    for i in (0..n).filter(|&i| b.tags[i] == Tag::Store) {
        let [word, value] = b.data[i];
        if word & place::BARE_LOCAL != 0
            && let Some(slot) = once.get_mut((word & !place::BARE_LOCAL) as usize)
        {
            *slot = if *slot == NONE { value } else { MANY };
        }
    }
    // The breaks to each block, as a list threaded through `next`.
    let (mut head, mut next) = (vec![NONE; n], vec![NONE; n]);
    for i in (0..n).filter(|&i| b.tags[i] == Tag::Break) {
        if let Some(&to) = b.label_inst.get(b.data[i][0] as usize)
            && let Some(first) = head.get_mut(to as usize)
        {
            next[i] = *first;
            *first = u32_of(i);
        }
    }
    let mut tests = vec![false; n];
    let mut work: Vec<u32> = (0..n)
        .filter(|&i| b.tags[i] == Tag::If)
        .map(|i| b.data[i][0])
        .collect();
    while let Some(r) = work.pop() {
        charge(1);
        let Some(i) = Ref(r).as_inst().map(|i| i.0 as usize) else {
            continue;
        };
        if tests[i] {
            continue;
        }
        tests[i] = true;
        let tag = b.tags[i];
        if matches!(tag, Tag::Or | Tag::And) {
            // Its operand and its right side's block.
            work.extend_from_slice(&b.data[i]);
        } else if tag == Tag::Prim && b.data[i][0] == PrimOp::Not as u32 {
            work.extend_from_slice(b.record(b.data[i][1]));
        } else if tag == Tag::Block {
            work.push(b.data[i][1]);
            let mut k = head[i];
            while k != NONE {
                charge(1);
                work.push(b.data[k as usize][1]);
                k = next[k as usize];
            }
        } else if tag == Tag::Scope {
            work.push(b.data[i][0]);
        } else if let Some(x) = local_read(b, u32_of(i))
            && let Some(&value) = once.get(x as usize)
            && value != MANY
        {
            work.push(value);
        }
    }
    tests
}

/// The eager plan for `||` or `&&` `at`: its right side is a plain block
/// whose value is a `bool` and whose members all [`speculable`].
fn eager(b: &Body, topo: &Topology, wraps: bool, at: u32) -> Option<Plan> {
    let [_, rhs] = b.data[at as usize];
    let op = if b.tags[at as usize] == Tag::Or {
        PrimOp::Or
    } else {
        PrimOp::And
    };
    (b.ty[at as usize] == Ty::BOOL
        && plain_block(b, topo, rhs)
        && b.data[rhs as usize][1] != NONE
        && b.record(b.data[rhs as usize][0]).iter().all(|&m| {
            charge(1);
            speculable(b, wraps, m)
        }))
    .then_some(Plan::Eager { at, rhs, op })
}

/// Whether member `m` of a right side may run where its operator does
/// not: it has no effect and never traps. A read of a scalar local; a
/// read of a scalar through fields and at least one element, each
/// element's bounds check removed by a proof, from a value or a local
/// (no dereference or variant payload, which this pass leaves alone); or
/// a scalar operation that cannot trap: a comparison, a bitwise or
/// logical one, a lesser or greater, a select, and where overflow wraps
/// `+ - * << >>` and negation. Division, remainder, power and conversion
/// may trap.
fn speculable(b: &Body, wraps: bool, m: u32) -> bool {
    use hd_tir::ir::{PlaceRoot, Proj};
    let i = m as usize;
    if !scalar(b.ty[i]) {
        return false;
    }
    match b.tags[i] {
        Tag::Read if local_read(b, m).is_some() => true,
        Tag::Read => {
            let Some(p) = b.decode_place(b.data[i][0]) else {
                return false;
            };
            matches!(
                ReadMode::from_u32(b.data[i][1]),
                Some(ReadMode::Use | ReadMode::Copy)
            ) && matches!(p.root, PlaceRoot::Value(_) | PlaceRoot::Local(_))
                && p.proj.iter().enumerate().all(|(k, step)| match step {
                    Proj::Field(_) => true,
                    Proj::Elem(_) => b.elem_unchecked(i, k),
                    Proj::Deref | Proj::Variant(_) => false,
                })
                && p.proj.iter().any(|s| matches!(s, Proj::Elem(_)))
        }
        Tag::Prim => match PrimOp::from_u32(b.data[i][0]) {
            Some(
                PrimOp::Eq
                | PrimOp::Ne
                | PrimOp::Lt
                | PrimOp::Le
                | PrimOp::Gt
                | PrimOp::Ge
                | PrimOp::And
                | PrimOp::Or
                | PrimOp::BitAnd
                | PrimOp::BitOr
                | PrimOp::BitXor
                | PrimOp::Not
                | PrimOp::Min
                | PrimOp::Max
                | PrimOp::Select,
            ) => true,
            Some(
                PrimOp::Add | PrimOp::Sub | PrimOp::Mul | PrimOp::Shl | PrimOp::Shr | PrimOp::Neg,
            ) => wraps,
            _ => false,
        },
        _ => false,
    }
}

/// Whether arm `blk` is absent, or a block with no member, no value and
/// no label.
fn empty(b: &Body, topo: &Topology, blk: u32) -> bool {
    blk == NONE
        || (plain_block(b, topo, blk)
            && b.record(b.data[blk as usize][0]).is_empty()
            && b.data[blk as usize][1] == NONE)
}

/// Whether `blk` is a block no `Break` or `Continue` names.
fn plain_block(b: &Body, topo: &Topology, blk: u32) -> bool {
    b.tags.get(blk as usize) == Some(&Tag::Block) && topo.label_of[blk as usize] == NONE
}

/// Whether value arm `blk` computes nothing but reads of locals, each
/// perhaps under an identity coercion, and has a value.
fn reads_only(b: &Body, topo: &Topology, blk: u32) -> bool {
    plain_block(b, topo, blk)
        && b.data[blk as usize][1] != NONE
        && b.record(b.data[blk as usize][0]).iter().all(|&m| {
            charge(1);
            local_read(b, m).is_some() || identity_coerce(b, m)
        })
}

/// Whether member `m` is an identity coercion of a scalar: the checker's
/// least-common-type slot for an arm whose value already has the `If`'s
/// type (`Coercion::Identity`). It emits nothing, so it runs wherever its
/// operand does: `if c: start else: back` over a parameter and a local.
fn identity_coerce(b: &Body, m: u32) -> bool {
    let m = m as usize;
    b.tags[m] == Tag::Coerce
        && b.record(b.data[m][1]).first() == Some(&(Coercion::Identity as u32))
        && scalar(b.ty[m])
}

/// The local member `m` reads, when it is a `Read` of a bare local of a
/// scalar type: no effect, no panic, no count.
fn local_read(b: &Body, m: u32) -> Option<u32> {
    let m = m as usize;
    let [word, mode] = b.data[m];
    (b.tags[m] == Tag::Read
        && word & place::BARE_LOCAL != 0
        && matches!(
            ReadMode::from_u32(mode),
            Some(ReadMode::Use | ReadMode::Copy)
        )
        && scalar(b.ty[m]))
    .then_some(word & !place::BARE_LOCAL)
}

/// Whether `ty` is one Wasm value with no count: an integer, a float, a
/// `bool` or a `char`.
fn scalar(ty: Ty) -> bool {
    prim_of(ty).is_some_and(|p| p != Prim::String)
}

fn prim_of(ty: Ty) -> Option<Prim> {
    Prim::ALL.into_iter().find(|&p| Ty::prim(p) == ty)
}

/// Update arm `arm`'s operation and the operand slot of its `v`, when the
/// arm is reads of locals, then `p = op(n, v)` (or `op(v, n)` for a
/// commutative `op`), then `Store [n] p`, for an integer local `n` that
/// lives in Wasm locals.
fn update(b: &Body, topo: &Topology, wraps: bool, arm: u32) -> Option<(u32, usize)> {
    if !plain_block(b, topo, arm) || b.data[arm as usize][1] != NONE {
        return None;
    }
    let members = b.record(b.data[arm as usize][0]);
    let (&store, rest) = members.split_last()?;
    let (&p, reads) = rest.split_last()?;
    charge(members.len());
    let [word, value] = b.data[store as usize];
    if b.tags[store as usize] != Tag::Store
        || word & place::BARE_LOCAL == 0
        || value != p
        || b.tags[p as usize] != Tag::Prim
        || !reads.iter().all(|&m| local_read(b, m).is_some())
    {
        return None;
    }
    let local = word & !place::BARE_LOCAL;
    let ty = b.local_ty[local as usize];
    let op = PrimOp::from_u32(b.data[p as usize][0])?;
    let checked = match op {
        PrimOp::Add | PrimOp::Sub | PrimOp::Mul | PrimOp::Shl | PrimOp::Shr => true,
        PrimOp::BitAnd | PrimOp::BitOr | PrimOp::BitXor => false,
        _ => return None,
    };
    let commutes = !matches!(op, PrimOp::Sub | PrimOp::Shl | PrimOp::Shr);
    let &[x, y] = b.record(b.data[p as usize][1]) else {
        return None;
    };
    // The read of `n` among the arm's reads.
    let reads_n = |r: u32| reads.contains(&r) && local_read(b, r) == Some(local);
    let slot = if reads_n(x) {
        1
    } else if commutes && reads_n(y) {
        0
    } else {
        return None;
    };
    let int = prim_of(ty).is_some_and(Prim::is_integer);
    (int && b.ty[p as usize] == ty && (wraps || !checked) && in_wasm_locals(b, topo, arm, local))
        .then_some((p, slot))
}

/// Whether `local`, in the sub-body of `at`, lives in Wasm locals: it
/// has no storage row (`Body::storage`, sorted).
fn in_wasm_locals(b: &Body, topo: &Topology, at: u32, local: u32) -> bool {
    let key = (topo.sub[at as usize], local);
    b.storage
        .binary_search_by(|&(s, l, _)| (s.raw(), l.raw()).cmp(&key))
        .is_err()
}

/// Applies `plans`: the arms' members move to the `If`'s block where the
/// arm stood; an update gains its `select` before its operation and
/// loses its `If`; a value `If` becomes its `select`. One record per
/// touched block, then one renumbering.
fn rewrite(b: &mut Body, topo: &Topology, plans: &[Plan]) -> Result<(), String> {
    let n = b.len();
    let mut dead = vec![false; n];
    // Each moved arm: its members, in order, standing in its place.
    let mut spliced: hd_base::HashMap<u32, Vec<u32>> = hd_base::HashMap::default();
    // Each new `select`, by the operation it stands before.
    let mut before: Vec<(u32, u32)> = Vec::new();
    let mut touched = Vec::with_capacity(plans.len());
    for p in plans {
        match *p {
            Plan::Update {
                at,
                arm,
                other,
                prim,
                slot,
                then,
            } => {
                let c = b.data[at as usize][0];
                let ty = b.ty[prim as usize];
                let operands = b.record(b.data[prim as usize][1]).to_vec();
                let v = operands[slot];
                let e = identity(b, ty, PrimOp::from_u32(b.data[prim as usize][0]));
                let args = if then { [c, v, e] } else { [c, e, v] };
                let select = push(b, &args, ty, prim);
                let mut now = operands;
                now[slot] = select;
                b.data[prim as usize][1] = b.push_record(&now);
                let members = b.record(b.data[arm as usize][0]);
                let mut list = Vec::with_capacity(members.len() + 1);
                for &m in members {
                    if m == prim {
                        list.push(select);
                    }
                    list.push(m);
                }
                spliced.insert(arm, list);
                before.push((prim, select));
                for x in [at, arm, other] {
                    if x != NONE {
                        dead[x as usize] = true;
                    }
                }
            }
            Plan::Value { at, arms } => {
                let mut args = vec![b.data[at as usize][0]];
                for arm in arms {
                    args.push(b.data[arm as usize][1]);
                    spliced.insert(arm, b.record(b.data[arm as usize][0]).to_vec());
                    dead[arm as usize] = true;
                }
                b.tags[at as usize] = Tag::Prim;
                b.data[at as usize] = [PrimOp::Select as u32, b.push_record(&args)];
            }
            Plan::Eager { at, rhs, op } => {
                let args = [b.data[at as usize][0], b.data[rhs as usize][1]];
                spliced.insert(rhs, b.record(b.data[rhs as usize][0]).to_vec());
                dead[rhs as usize] = true;
                b.tags[at as usize] = Tag::Prim;
                b.data[at as usize] = [op as u32, b.push_record(&args)];
            }
        }
        let at = match *p {
            Plan::Update { at, .. } | Plan::Value { at, .. } | Plan::Eager { at, .. } => at,
        };
        touched.push(topo.blk[at as usize]);
    }
    touched.sort_stable();
    touched.dedup();
    for blk in touched {
        let members = b.record(b.data[blk as usize][0]);
        charge(members.len());
        let mut list = Vec::with_capacity(members.len());
        for &m in members {
            if let Some(moved) = spliced.get(&m) {
                list.extend_from_slice(moved);
            } else if !dead[m as usize] {
                list.push(m);
            }
        }
        b.data[blk as usize][0] = b.push_record(&list);
    }
    // The column order: each kept instruction where it was, each new
    // `select` just before its operation, which follows the reads.
    before.sort_stable();
    let mut order = Vec::with_capacity(b.len());
    let mut k = 0;
    for i in 0..u32_of(n) {
        while k < before.len() && before[k].0 == i {
            order.push(before[k].1);
            k += 1;
        }
        if !dead[i as usize] {
            order.push(i);
        }
    }
    hd_tir::own::reorder(b, &order, &mut Vec::new())
}

/// A new `Prim Select` of `args` of type `ty`, at the source position of
/// instruction `like`; its number.
fn push(b: &mut Body, args: &[u32], ty: Ty, like: u32) -> u32 {
    let rec = b.push_record(args);
    let at = b.len();
    b.tags.push(Tag::Prim);
    b.data.push([PrimOp::Select as u32, rec]);
    b.ty.push(ty);
    b.syn.push(b.syn[like as usize]);
    if !b.anchors.is_empty() {
        b.anchors.push(b.anchors[like as usize]);
    }
    u32_of(at)
}

/// The right identity of `op` on integer type `ty`, as a constant: 1 for
/// `*`, all ones for `&` (sign-extended for a signed type, as the backend
/// keeps a narrow value), else 0.
fn identity(b: &mut Body, ty: Ty, op: Option<PrimOp>) -> u32 {
    let bits = match op {
        Some(PrimOp::Mul) => 1,
        Some(PrimOp::BitAnd) => match prim_of(ty) {
            Some(Prim::U8) => 0xff,
            Some(Prim::U16) => 0xffff,
            Some(Prim::U32 | Prim::Usize) => 0xffff_ffff,
            _ => u64::MAX,
        },
        _ => 0,
    };
    b.consts.push((ty, bits));
    (u32_of(b.consts.len()) - 1) | Ref::CONST_BIT
}
