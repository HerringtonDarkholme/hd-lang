//! Tail calls (#2422): the calls of a release body a backend may lower
//! as a jump that reuses the caller's frame (`Body::tail_calls`), as
//! LLVM's `TailCallElim` marks a call `tail` and its instruction
//! selection then checks the call is in tail position
//! (`isInTailCallPosition`). The mark is an optimization, never a
//! language guarantee, and it does not turn recursion into a loop.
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
//!
//! The backend adds its own frame (`crates/hd_wasm/DESIGN.md` §23.42):
//! it lowers a marked call only where its exit adds nothing but popping
//! a frame that no argument points into, and the Wasm result types
//! agree. Release only: dev keeps every frame, so a panic's backtrace
//! stays whole.
//!
//! Cost: one census of the block lists and the count records, O(N), and
//! one walk up the blocks per instruction asked, memoized, so O(N) in
//! all; [`super::frame::uses`] once, only for a body with a frame slot
//! or frame cell and a call in tail position.

use super::{OwnCx, Tri};
use crate::ir::count::{At, Info, Part};
use crate::ir::{
    Body, BodyKind, CaptureMode, IntrinsicOp, NONE, Storage, Tag, Topology, return_word, sub_flags,
    u32_of,
};

/// Whether each instruction's value is its sub-body's result with nothing
/// run after it: not asked yet, being asked, yes or no.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tail {
    Unknown,
    Asking,
    Yes,
    No,
}

/// Writes `b.tail_calls` for elaborated body `b` (`Phase::Elaborated`).
pub fn mark(b: &mut Body, cx: &dyn OwnCx) {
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
        for &x in b.record(b.data[blk][0]).iter().rev() {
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
    let mut walk = Walk {
        b,
        topo: &topo,
        next: &next,
        roots: &roots,
        chain_quiet: &chain_quiet,
        memo: vec![Tail::Unknown; n],
    };
    let mut marked = Vec::new();
    for c in 0..n {
        if !matches!(b.tags[c], Tag::Call | Tag::CallValue) || counted_after[c] {
            continue;
        }
        let sub = topo.sub[c] as usize;
        if !roots.get(sub).copied().unwrap_or(false)
            || b.ty[c] != b.ty[b.sub_root[sub] as usize]
            || !in_tail(&mut walk, u32_of(c))
        {
            continue;
        }
        marked.push(u32_of(c));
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
        super::frame::uses(b, &topo, cx, &mut t, |i, l, in_frame, _| {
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
/// own-loan or uniqueness record; a pointer loan's end; the drop of an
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
        Tag::Block | Tag::OwnLoans | Tag::MakeUnique => true,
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
/// owner. Each step goes to an enclosing instruction, so the chain ends;
/// every instruction on it takes the answer, so each is walked once.
fn in_tail(w: &mut Walk<'_>, x: u32) -> bool {
    let mut chain = Vec::new();
    let mut at = x;
    let answer = loop {
        match w.memo[at as usize] {
            Tail::Yes => break true,
            Tail::No | Tail::Asking => break false,
            Tail::Unknown => {}
        }
        w.memo[at as usize] = Tail::Asking;
        chain.push(at);
        let step = if w.b.tags[at as usize] == Tag::Block {
            block_step(w.b, w.topo, w.roots, at)
        } else {
            value_step(w, at)
        };
        match step {
            Step::Exit => break true,
            Step::Out => break false,
            Step::To(up) => at = up,
        }
    };
    for k in chain {
        w.memo[k as usize] = if answer { Tail::Yes } else { Tail::No };
    }
    answer
}

/// What the chain of rule 1 reads, and its memo.
struct Walk<'a> {
    b: &'a Body,
    topo: &'a Topology,
    next: &'a [u32],
    roots: &'a [bool],
    chain_quiet: &'a [bool],
    memo: Vec<Tail>,
}

enum Step {
    /// The value leaves the sub-body here.
    Exit,
    /// Something runs after it, or it is not the result.
    Out,
    /// It is the value of this enclosing instruction.
    To(u32),
}

fn value_step(w: &Walk<'_>, x: u32) -> Step {
    let (b, topo) = (w.b, w.topo);
    let blk = topo.blk[x as usize];
    if blk == NONE {
        return Step::Out;
    }
    let after = w.next[x as usize];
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
