//! Tail calls (#2422): the calls of a release body a backend may lower
//! as a jump that reuses the caller's frame (`Body::tail_calls`), as
//! LLVM's `TailCallElim` marks a call `tail` and its instruction
//! selection then checks the call is in tail position
//! (`isInTailCallPosition`). The mark is an optimization, never a
//! language guarantee. A backend turns a marked call of the body's own
//! function into a jump back to its start (`hd_wasm::tail`, #2915).
//!
//! A `Call` or `CallValue` is marked when all of these hold, each read
//! from what the passes already wrote:
//!
//! 1. **Its value is the sub-body's result, with nothing run after it.**
//!    It reaches the exit through block values only: the tail of a block
//!    whose owner's value is returned (an `If` or `Match` arm, a `Scope`
//!    with no suites, a `SwitchTag` or `SwitchInt` case), a `Break` to a
//!    target in tail position, or a plain `Return`, whose exit chain
//!    ([`Body::exit_tree`]) runs nothing. Every statement on
//!    the way is one that runs nothing there ([`quiet`]): a count record
//!    lowered at its own target, and the exit drop of a parameter, which
//!    runs only when the link gives the body its count
//!    ([`IntrinsicOp::ParamOwned`]), so the backend settles it. The exit
//!    set, `defer`, `ensure` and `using` cleanup are statements here
//!    (`own::elaborate`, `own::scopes`; no `Scope` keeps a suite,
//!    invariant 25), so any of them pending rules
//!    the call out, as does a count stated after the call: a `Release`
//!    of its operands, or a retain of its result. A drop pends only for a
//!    local that counts, has a `Drop` hook, or lives in a heap cell.
//! 2. **No argument may point into the caller's frame.** A value that
//!    may point into a frame slot or a frame cell is a use of that local
//!    ([`super::frame::uses`]): a call with such a use is not marked. A
//!    lent local or a loan that the caller still holds has its drop or
//!    its `LoanClose` after the call, which rule 1 refuses.
//! 3. **The result types match:** the call's type is its sub-body's
//!    result type, and the sub-body returns an owned result as the
//!    callee does (no `return_word::BORROWED`, no borrowed root result
//!    of a counted type).
//! 4. **No state machine:** the sub-body never suspends.
//! 5. **Or, for a call of the body's own item, its value reaches the
//!    result through wrapping adds** (#2915): tail recursion modulo
//!    addition, as LLVM's `TailRecursionElimination` accumulator and
//!    Pion's `pir_tco` do. The call's value is one operand of an add of a
//!    32- or 64-bit integer that wraps, `+` in a build where it wraps
//!    (`types.arith.release`) or `int_wrapping_add` in any
//!    (`types.arith.always`), and of nothing else; the add's value
//!    reaches the result by rules 1 and 5. Between the call and the add
//!    only quiet statements and settled ones run ([`settled`]): reads of
//!    locals no call can write and `Prim`s on integers that never trap in
//!    the build, which a backend may compute before the call. Since
//!    wrapping addition is associative and commutative, a backend may
//!    sum the add's other operands into an accumulator, jump back, and
//!    add the accumulator where the function returns; no add can trap,
//!    so the panics and their order stay. A tree sum such as
//!    `check(left) + check(right)` marks the call evaluated last.
//!
//! The backend adds its own frame (`crates/hd_wasm/DESIGN.md` §23.42):
//! it lowers a marked call only where its exit adds nothing but popping
//! a frame that no argument points into, and the Wasm result types
//! agree. Release only: dev keeps every frame, so a panic's backtrace
//! stays whole.
//!
//! Cost: one census of the block lists, the count records and the
//! operands of `Prim`s and calls, O(N), and one walk up the blocks per
//! instruction asked, memoized, so O(N) in all; [`super::frame::uses`]
//! once, only for a body with a frame slot or frame cell and a call in
//! tail position.

use super::{OwnCx, Tri};
use crate::ir::count::{At, Info, Part};
use crate::ir::{
    Body, BodyKind, Callee, CaptureMode, IntrinsicOp, NONE, PrimOp, Ref, Storage, Tag, Topology,
    return_word, sub_flags, u32_of,
};
use hd_types::{Prim, Ty};

/// Whether each instruction's value is its sub-body's result with nothing
/// run after it: not asked yet, being asked, yes, through wrapping adds
/// only (rule 5), or no.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tail {
    Unknown,
    Asking,
    Yes,
    Sum,
    No,
}

/// Writes `b.tail_calls` for elaborated body `b` (`Phase::Elaborated`);
/// `wraps` says the build's integer `+` wraps (`types.arith.release`).
pub fn mark(b: &mut Body, cx: &dyn OwnCx, wraps: bool) {
    super::recorded("own.tail", b, cx, |b, cx, rec| {
        rec.given("wraps", wraps);
        mark_calls(b, cx, wraps);
    });
}

fn mark_calls(b: &mut Body, cx: &dyn OwnCx, wraps: bool) {
    b.tail_calls.clear();
    let n = b.len();
    if n == 0 {
        return;
    }
    let topo = Topology::new(b);
    let roots = eligible_roots(b, &topo, cx);
    if !roots.contains(&true) {
        return;
    }
    // The five passes below over the instructions; the block lists and
    // operand records they read are charged where read.
    crate::work::tail_work(5 * n);
    // Per local, whether its drop runs nothing: a value that counts
    // nothing and has no `Drop` hook, in a register or a frame slot. The
    // frame's slots go when the frame does (rule 2).
    let mut celled = vec![false; b.local_ty.len()];
    for &(_, l, kind) in &b.storage {
        celled[l.idx()] |= kind != Storage::Slot;
    }
    let inert: Vec<bool> = (b.local_ty.iter().zip(&celled))
        .map(|(&ty, &celled)| !celled && !cx.counted(ty) && cx.holds_drop(ty) == Tri::No)
        .collect();
    let quiet = |i: usize| quiet(b, &inert, i);
    // Per exit chain node, whether it and the nodes after it run nothing;
    // a node runs only earlier ones next.
    let mut chain_quiet = vec![false; b.exit_tree.len()];
    for (k, &[_, blk, next]) in b.exit_tree.iter().enumerate() {
        let rows = b.record(b.data[blk as usize][0]);
        chain_quiet[k] = rows.iter().all(|&x| quiet(x as usize))
            && (next == NONE || chain_quiet.get(next as usize) == Some(&true));
    }
    // Per listed instruction, the next one in its list that runs code.
    let mut next = vec![NONE; n];
    for blk in 0..n {
        if b.tags[blk] != Tag::Block {
            continue;
        }
        let mut after = NONE;
        let list = b.record(b.data[blk][0]);
        crate::work::tail_work(list.len());
        for &x in list.iter().rev() {
            if let Some(slot) = next.get_mut(x as usize) {
                *slot = after;
                if !quiet(x as usize) {
                    after = x;
                }
            }
        }
    }
    // The calls a count stated after them follows (rule 1).
    let mut counted_after = vec![false; n];
    for i in 0..n {
        if let Some(info) = Info::read(b, i)
            && info.at == At::Operation
            && (b.tags[i] != Tag::Retain || !matches!(info.part, Part::Operand(_)))
            && let Some(c) = counted_after.get_mut(b.data[i][0] as usize)
        {
            *c = true;
        }
    }
    // Rule 5: the locals a call cannot write, held in no cell, slot or
    // capture; and how often each value is an operand of a `Prim` or a
    // call, so a value an add takes is used nowhere else.
    let mut held = vec![false; b.local_ty.len()];
    for &(_, l, _) in &b.storage {
        held[l.idx()] = true;
    }
    for l in &b.cap_local {
        held[l.idx()] = true;
    }
    let mut uses = vec![0u8; n];
    let mut taker = vec![NONE; n];
    for i in 0..n {
        let operands = match b.tags[i] {
            Tag::Prim => b.record(b.data[i][1]),
            Tag::Call => b.call_args(i),
            _ => &[],
        };
        crate::work::tail_work(operands.len());
        for &v in operands {
            if v & Ref::CONST_BIT == 0
                && let Some(u) = uses.get_mut(v as usize)
            {
                *u = u.saturating_add(1);
                taker[v as usize] = u32_of(i);
            }
        }
    }
    // Per listed instruction, its place in its list and how many
    // statements before it there block rule 5: they run code and are not
    // settled. No statement between two of a list blocks when the later
    // one's count is the earlier one's, plus one if that one blocks.
    let mut place = vec![(0u32, 0u32); n];
    for blk in 0..n {
        if b.tags[blk] != Tag::Block {
            continue;
        }
        let mut count = 0;
        let list = b.record(b.data[blk][0]);
        crate::work::tail_work(list.len());
        for (k, &x) in (0u32..).zip(list) {
            if let Some(slot) = place.get_mut(x as usize) {
                *slot = (k, count);
                count += u32::from(!quiet(x as usize) && !settled(b, &held, wraps, x as usize));
            }
        }
    }
    let mut walk = Walk {
        b,
        cx,
        wraps,
        taker: &taker,
        place: &place,
        topo: &topo,
        next: &next,
        roots: &roots,
        chain_quiet: &chain_quiet,
        uses: &uses,
        memo: vec![Tail::Unknown; n],
    };
    let mut marked = Vec::new();
    for c in 0..n {
        if !matches!(b.tags[c], Tag::Call | Tag::CallValue) || counted_after[c] {
            continue;
        }
        let sub = topo.sub[c] as usize;
        if !roots.get(sub).copied().unwrap_or(false) || b.ty[c] != b.ty[b.sub_root[sub] as usize] {
            continue;
        }
        let tail = in_tail(&mut walk, u32_of(c));
        let own = || matches!(b.callee(c), Some(Callee::Item { def, .. }) if def == b.item);
        if tail == Tail::Yes || (tail == Tail::Sum && b.tags[c] == Tag::Call && own()) {
            marked.push(u32_of(c));
        }
    }
    if marked.is_empty() {
        return;
    }
    // Rule 2: a body with frame storage drops each call that uses it.
    let mut framed = vec![false; b.local_ty.len()];
    for &(_, l, kind) in &b.storage {
        if kind == Storage::Slot {
            framed[l.idx()] = true;
        }
    }
    for (l, mode) in b.cap_local.iter().zip(&b.cap_mode) {
        if *mode == CaptureMode::Frame {
            framed[l.idx()] = true;
        }
    }
    if framed.contains(&true) {
        let mut uses = vec![false; n];
        let mut t = super::frame::Tables::default();
        super::frame::Query::All.uses(b, &topo, cx, &mut t, |i, l, in_frame, _| {
            if (in_frame || framed.get(l as usize) == Some(&true))
                && let Some(u) = uses.get_mut(i as usize)
            {
                *u = true;
            }
        });
        marked.retain(|&c| !uses[c as usize]);
    }
    b.tail_calls = marked;
}

/// Per sub-body, whether its calls may be marked (rules 3 and 4): one that
/// never suspends, not a generic local function's own body, and whose
/// root returns an owned result or one that counts nothing. The root
/// sub-body only of a function, a derived instance or a default.
fn eligible_roots(b: &Body, topo: &Topology, cx: &dyn OwnCx) -> Vec<bool> {
    let subs = b.sub_root.len();
    let mut ok: Vec<bool> = (0..subs)
        .map(|s| {
            let flags = b.sub_flags.get(s).copied().unwrap_or(0);
            let root = b.sub_root[s] as usize;
            root < b.len()
                && flags & sub_flags::GENERIC == 0
                && (flags & sub_flags::BORROWED_RESULT == 0 || !cx.counted(b.ty[root]))
        })
        .collect();
    if !matches!(
        b.kind,
        BodyKind::Fn | BodyKind::DeriveInstance | BodyKind::Default
    ) || cx.suspending(b.item)
    {
        ok[0] = false;
    }
    for i in 0..b.len() {
        let tag = b.tags[i];
        if tag.is_await() {
            if let Some(s) = ok.get_mut(topo.sub[i] as usize) {
                *s = false;
            }
        } else if tag == Tag::Closure
            && cx.function_suspends(b.ty[i])
            && let Some(s) = ok.get_mut(b.data[i][0] as usize)
        {
            *s = false;
        }
    }
    ok
}

/// Whether statement `i` runs nothing where it stands in an elaborated
/// body (rule 1), or runs code only on a backend's decision, which its
/// lowering then sees after the call: a block, which runs at its owner; a
/// count record lowered at its target's operation or boundary; an
/// own-loan record; a pointer loan's end; the drop of an
/// `inert` local; whether the body owns a parameter, and the drop that
/// answer guards, which runs only for a parameter the link gives the body.
fn quiet(b: &Body, inert: &[bool], i: usize) -> bool {
    match b.tags[i] {
        Tag::Drop => {
            let place = b.view(b.data[i][0]);
            place.whole()
                && place
                    .local()
                    .is_some_and(|l| inert.get(l as usize) == Some(&true))
        }
        Tag::Block | Tag::OwnLoans => true,
        // A pointer loan's end runs code only where the backend keeps the
        // loan (`ownership.md`, "Pointer Loans"); a call into the frame
        // is out by rule 2 already.
        Tag::LoanClose | Tag::LoanEnd => true,
        Tag::Retain | Tag::Release => crate::ir::count::boundary(b, i),
        Tag::Intrinsic => param_owned(b, b.data[i][0], i),
        Tag::If => {
            let c = b.data[i][0];
            (c as usize) < b.len() && b.tags[c as usize] == Tag::Intrinsic && {
                let [op, _] = b.data[c as usize];
                param_owned(b, op, c as usize)
            }
        }
        _ => false,
    }
}

fn param_owned(b: &Body, op: u32, i: usize) -> bool {
    b.tags[i] == Tag::Intrinsic && op == IntrinsicOp::ParamOwned as u32
}

/// Whether `x`'s value is its sub-body's result with nothing run after
/// it, per the chain of rule 1: a value to the next statement of its list
/// (a plain `Return` of it, a `Break` with it to a target in tail
/// position, or none, where it is its block's tail), a block to its
/// owner, or by rule 5 a value to the wrapping add that takes it. Each
/// step goes to a later or enclosing instruction, so the chain ends;
/// every instruction on it takes the answer, `Sum` from the first add
/// back, so each is walked once.
fn in_tail(w: &mut Walk<'_>, x: u32) -> Tail {
    let mut chain = Vec::new();
    let mut at = x;
    let mut answer = loop {
        match w.memo[at as usize] {
            Tail::Unknown => {}
            Tail::Asking => break Tail::No,
            known => break known,
        }
        w.memo[at as usize] = Tail::Asking;
        crate::work::tail_work(1);
        let step = if w.b.tags[at as usize] == Tag::Block {
            block_step(w.b, w.topo, w.roots, at)
        } else {
            value_step(w, at)
        };
        chain.push((at, matches!(step, Step::Sum(_))));
        match step {
            Step::Exit => break Tail::Yes,
            Step::Out => break Tail::No,
            Step::To(up) | Step::Sum(up) => at = up,
        }
    };
    for (k, sum) in chain.into_iter().rev() {
        if sum && answer != Tail::No {
            answer = Tail::Sum;
        }
        w.memo[k as usize] = answer;
    }
    answer
}

/// What the chain of rule 1 reads, and its memo.
struct Walk<'a> {
    b: &'a Body,
    cx: &'a dyn OwnCx,
    wraps: bool,
    taker: &'a [u32],
    /// Per listed instruction, its place in its list and how many
    /// statements before it there block rule 5.
    place: &'a [(u32, u32)],
    topo: &'a Topology,
    next: &'a [u32],
    roots: &'a [bool],
    chain_quiet: &'a [bool],
    uses: &'a [u8],
    memo: Vec<Tail>,
}

enum Step {
    /// The value leaves the sub-body here.
    Exit,
    /// Something runs after it, or it is not the result.
    Out,
    /// It is the value of this enclosing instruction.
    To(u32),
    /// It is an operand of this wrapping add (rule 5).
    Sum(u32),
}

fn value_step(w: &Walk<'_>, x: u32) -> Step {
    let (b, topo) = (w.b, w.topo);
    let blk = topo.blk[x as usize];
    if blk == NONE {
        return Step::Out;
    }
    let after = w.next[x as usize];
    // Rule 5: the add that takes it, later in its list, past values that
    // read no memory and cannot trap.
    let add = w.taker[x as usize];
    if add != NONE
        && topo.blk.get(add as usize) == Some(&blk)
        && let ((at, before), (end, until)) = (w.place[x as usize], w.place[add as usize])
        && at < end
        && until == before + u32::from(b.tags[x as usize] == Tag::Call)
        && sums(w, x, add)
    {
        return Step::Sum(add);
    }
    if after == NONE {
        // The last statement that runs: the block's value, or a value of
        // the unit type its unit block ends with.
        let tail = b.data[blk as usize][1];
        let unit = tail == NONE && b.ty[x as usize] == b.ty[blk as usize] && {
            let t = b.ty[x as usize];
            t == hd_types::Ty::VOID
        };
        return if tail == x || unit {
            Step::To(blk)
        } else {
            Step::Out
        };
    }
    // No `Scope` has cleanup suites left to run at an exit (invariant 25).
    let [a, word] = b.data[after as usize];
    match b.tags[after as usize] {
        Tag::Return
            if a == x
                && word != return_word::BORROWED
                && word != return_word::CANCELLED
                && (b.exits.binary_search_by_key(&after, |r| r.0)).map_or(true, |k| {
                    w.chain_quiet.get(b.exits[k].1 as usize) == Some(&true)
                }) =>
        {
            Step::Exit
        }
        Tag::Break if word == x => b
            .label_inst
            .get(a as usize)
            .map_or(Step::Out, |&target| Step::To(target)),
        _ => Step::Out,
    }
}

/// Whether `a` is a wrapping add of integer `v` and one other value
/// (rule 5): `+` in a build where it wraps, or `int_wrapping_add`, of a
/// 32- or 64-bit integer, with `v` an operand of nothing else.
fn sums(w: &Walk<'_>, v: u32, a: u32) -> bool {
    let b = w.b;
    let (vi, ai) = (v as usize, a as usize);
    let ty = b.ty[ai];
    let wide = [Prim::I32, Prim::I64, Prim::U32, Prim::U64, Prim::Usize]
        .into_iter()
        .any(|p| ty == Ty::prim(p));
    let ops = match b.tags[ai] {
        Tag::Prim if w.wraps && PrimOp::from_u32(b.data[ai][0]) == Some(PrimOp::Add) => {
            b.record(b.data[ai][1])
        }
        Tag::Call if b.callee(ai).is_some_and(|c| w.cx.wrapping_add(&c)) => b.call_args(ai),
        _ => return false,
    };
    wide && b.ty[vi] == ty
        && w.uses.get(vi) == Some(&1)
        && ops.len() == 2
        && ops.iter().filter(|&&o| o == v).count() == 1
}

/// Whether statement `i` computes a value from constants and locals no
/// call writes, reads no memory and cannot trap (rule 5), so a backend
/// may compute it before a call it follows: a read of such a local, or a
/// `Prim` whose operator never traps in this build.
fn settled(b: &Body, held: &[bool], wraps: bool, i: usize) -> bool {
    match b.tags[i] {
        Tag::Read => {
            let place = b.view(b.data[i][0]);
            place.whole()
                && place
                    .local()
                    .is_some_and(|l| held.get(l as usize) == Some(&false))
        }
        // On integers and `bool` only: a string's `==` reads memory.
        Tag::Prim
            if !(b.record(b.data[i][1]).iter()).all(|&o| {
                o & Ref::CONST_BIT != 0 || b.ty.get(o as usize).is_some_and(|&t| scalar(t))
            }) =>
        {
            false
        }
        Tag::Prim => match PrimOp::from_u32(b.data[i][0]) {
            Some(
                PrimOp::Add | PrimOp::Sub | PrimOp::Mul | PrimOp::Neg | PrimOp::Shl | PrimOp::Shr,
            ) => wraps,
            Some(
                PrimOp::BitAnd
                | PrimOp::BitOr
                | PrimOp::BitXor
                | PrimOp::Not
                | PrimOp::Eq
                | PrimOp::Ne
                | PrimOp::Lt
                | PrimOp::Le
                | PrimOp::Gt
                | PrimOp::Ge
                | PrimOp::Conv
                | PrimOp::Min
                | PrimOp::Max,
            ) => true,
            _ => false,
        },
        _ => false,
    }
}

/// Whether `t` is an integer or `bool`.
fn scalar(t: Ty) -> bool {
    Prim::ALL
        .into_iter()
        .any(|p| (p.is_integer() || p == Prim::Bool) && t == Ty::prim(p))
}

fn block_step(b: &Body, topo: &Topology, roots: &[bool], blk: u32) -> Step {
    if topo.is_root[blk as usize] {
        let sub = topo.sub[blk as usize] as usize;
        return if roots.get(sub).copied().unwrap_or(false) {
            Step::Exit
        } else {
            Step::Out
        };
    }
    let owner = topo.owner[blk as usize];
    if owner == NONE {
        return Step::Out;
    }
    let [a, w] = b.data[owner as usize];
    let arm = match b.tags[owner as usize] {
        Tag::If | Tag::SwitchTag | Tag::SwitchInt => true,
        // Not the decision block, whose way out is a `ToArm`.
        Tag::Match => b.record(w).first() != Some(&blk),
        // Its body: no cleanup suite is left to run at its end.
        Tag::Scope => a == blk,
        _ => false,
    };
    if arm && b.ty[blk as usize] == b.ty[owner as usize] {
        Step::To(owner)
    } else {
        Step::Out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{OwnCx, Pass};
    use super::mark;
    use crate::ir::{Body, BodyKind, Callee, PrimOp, Providers, Ref, Tag, TirBuilder};
    use hd_base::{DefId, NodeIdx};
    use hd_types::{Prim, Ty, TyList};

    const I64: Ty = Ty::prim(Prim::I64);
    const F64: Ty = Ty::prim(Prim::F64);
    const ME: u32 = 1;

    /// A body that never suspends and counts nothing.
    struct Plain;

    impl OwnCx for Plain {
        fn temporary_owner_name(&self) -> hd_base::Symbol {
            hd_base::Symbol::NONE
        }
        fn suspending(&self, _: DefId) -> bool {
            false
        }
        fn counted(&self, _: Ty) -> bool {
            false
        }
        fn pass(&self, _: &Callee, _: usize, _: usize) -> Pass {
            Pass::Lent
        }
        fn pass_value(&self, _: Ty, _: usize, _: usize) -> Pass {
            Pass::Lent
        }
        fn may_write(&self, _: &Callee) -> bool {
            true
        }
        fn parts(&self, _: Ty, _: Option<u32>, _: &mut Vec<Ty>) -> bool {
            false
        }
        fn received(&self, _: DefId, _: usize, _: usize) -> Pass {
            Pass::Lent
        }
        fn holds_coll(&self, _: Ty) -> bool {
            false
        }
    }

    /// `if c: (if c: ... callee() + 0 + 1 + ... ) else: 0`, `depth` deep,
    /// with `width` adds of constants after the call, of type `ty`.
    fn nested(callee: u32, width: u64, depth: usize, ty: Ty) -> (Body, u32) {
        fn level(b: &mut TirBuilder, callee: u32, width: u64, d: usize, ty: Ty) -> (Ref, u32) {
            let n = NodeIdx::NONE;
            if d == 0 {
                let def = DefId::from_raw(callee);
                let targs = TyList::EMPTY;
                let call = b.call(&Callee::Item { def, targs }, &[], Providers::None, ty, n);
                let mut v = call;
                for k in 0..width {
                    let c = b.const_value(ty, k);
                    v = b.prim(PrimOp::Add as u32, &[v, c], ty, n);
                }
                return (v, call.0);
            }
            let yes = b.const_value(Ty::BOOL, 1);
            let then = b.open_block();
            let (inner, call) = level(b, callee, width, d - 1, ty);
            let then = b.close_block(then, Some(inner), ty, n);
            let other = b.open_block();
            let zero = b.const_value(ty, 0);
            let other = b.close_block(other, Some(zero), ty, n);
            let arms = b.refs_record(&[then, other]);
            (b.emit(Tag::If, yes.0, arms, ty, n), call)
        }
        let mut b = TirBuilder::new(DefId::from_raw(ME), BodyKind::Fn);
        let root = b.open_block();
        let (value, call) = level(&mut b, callee, width, depth, ty);
        let root = b.close_block(root, Some(value), ty, NodeIdx::NONE);
        let body = b.finish(root, &[]).unwrap_or_else(|e| panic!("{e:?}"));
        (body, call)
    }

    #[test]
    fn a_call_of_itself_that_wrapping_adds_take_is_marked() {
        let (mut b, call) = nested(ME, 3, 2, I64);
        mark(&mut b, &Plain, true);
        assert_eq!(b.tail_calls, [call]);
        // Where `+` panics on overflow, another function's call, and a
        // float sum: no mark.
        for (wraps, callee, ty) in [(false, ME, I64), (true, ME + 1, I64), (true, ME, F64)] {
            let (mut b, _) = nested(callee, 3, 2, ty);
            mark(&mut b, &Plain, wraps);
            assert_eq!(b.tail_calls, [], "{wraps} {callee}");
        }
    }

    #[test]
    fn marking_work_is_linear_at_width_1000_and_depth_20() {
        for (width, depth) in [(1, 0), (1000, 0), (1, 20), (1000, 20)] {
            let (mut b, call) = nested(ME, width, depth, I64);
            let n = b.len() as u64;
            let ((), work) = crate::work::count_tail_work(|| mark(&mut b, &Plain, true));
            assert_eq!(b.tail_calls, [call]);
            assert!(work <= 12 * n, "{width} x {depth}: {work} for {n}");
        }
    }
}
