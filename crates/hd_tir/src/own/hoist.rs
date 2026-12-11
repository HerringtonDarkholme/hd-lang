//! Hoisting (`docs/compiler/tir-v2.md`, "Hoisting"): an `IsUnique` of a
//! collection place `p` inside a loop moves to just before the loop,
//! guarded by the loop's entry test, so the loop makes the buffer its own
//! once instead of on every change; and the same proof marks the loop's
//! **stable list places**, whose header and buffer nothing in the loop
//! replaces, in `Body::stable_lists`, which the backend reads to keep a
//! buffer's address and length in locals for the loop.
//!
//! An `IsUnique` hoists when:
//!
//! 1. it runs on every iteration that is entered: it is a statement of the
//!    loop's iteration block, the arm of the **entry test** (the loop
//!    body's first `If`, one arm of which exits the loop) that
//!    goes on, through unconditional pattern bindings and the blocks of
//!    `Scope`s (an inlined call's copy) if present, or of the
//!    iteration block of an inner loop that stands there in turn, at any depth, so it runs
//!    whenever that inner loop is entered. An exit before the check defers
//!    it to the first reached write, with one shared decision for the loop;
//!    and the statements before the
//!    entry test are pure, so the backend can run them once more before
//!    the loop as its guard. A loop with no entry test (`while true`)
//!    runs its body block whenever it is entered: that block is its
//!    iteration block, and the hoisted check runs unguarded;
//! 2. the loop never copies `p` or a place holding it, takes no `Ref` of a
//!    place that overlaps it, writes no place that holds it, pins nothing
//!    and holds no suspension point. A local reference to one element of
//!    `p` that the loop uses up (`for x in &mut xs`, or a `&xs[i]` passed
//!    to a comparison) is an address in the buffer, which counts nothing
//!    and is no second owner of the header, so it is allowed. A shared one
//!    never makes a loop hoist on its own: its check is rule 1's only when
//!    a change stands behind it (the backend's short loans drop a check
//!    that serves a shared reference alone, and a hoisted one would be a
//!    check the loop did not have);
//! 3. no call in the loop may write, unless the body is an exclusive copy
//!    (`sub_flags::EXCLUSIVE`) and `p` is behind a `&T` or `&mut T`
//!    parameter the body never stores: its callers leave nothing else able
//!    to reach `p` during the call (`own::exclusive_call`), and a call that
//!    received the reference is a read this section already refuses, so a
//!    call in the loop cannot; a plain body reports the parameter in
//!    `relies` and keeps its checks. Or `p`'s root is a local that no
//!    reference reaches in the loop and no closure captures, whose every
//!    stored value is fresh (a
//!    call's or a new collection's, or moved out of a local whose own
//!    values are fresh and that nothing else reaches), and `p` is that
//!    whole local, and not a parameter's. Any other
//!    `p` (behind a reference, a field, a parameter's or a shared header)
//!    may also be reached through another reference or list, so nothing
//!    in the loop may write through a dereference or into a list's buffer
//!    unless its place is `p` or below it (through a loop local whose
//!    every store is such an element reference counts as below), or
//!    change, copy or pin another collection. A change in another `&T` or
//!    `&mut T` parameter's place, through its one leading dereference and
//!    no other, is apart when `p` is behind such a parameter too: the two
//!    places never overlap (`ref.excl.params.disjoint`), and the check
//!    before the loop leaves `p`'s buffer owned by `p` alone;
//!
//! `p` is the place the `IsUnique`'s header read reads (`%h = Read
//! [*$0]` makes `IsUnique [%h]` one of `[*$0]`), rooted at a local that
//! no closure captures and no reference reaches while the loop runs (a
//! local reference taken and used up before or after the loop reaches
//! nothing in it, even if the local lives in a frame slot), with one
//! leading dereference at most and
//! fields; its header is read nowhere in the body with a use that keeps
//! that very header (a store, an owned argument, a block's value, a
//! coercion, a pin; a copy outside the loop has a header of its own,
//! which the hoisted check separates from `p`'s), no
//! `borrow` of it lives across the loop's entry, and its type names no
//! type parameter. When the loop hoists `p`, every other `IsUnique` of `p`
//! in it, at any depth, goes too. The same-place proof covers physical
//! dereferences as well. A same-place `REPEAT` whose in-block check goes
//! also goes, so the verifier never needs a no-op predecessor marker.
//! Loops are taken outermost first, so an outer loop's hoist covers the
//! inner loops' `IsUnique`s.
//!
//! A stable list place is a place of that form, read by an element read,
//! an element store or a `ListLen` in the loop, that passes rules 2 and 3
//! and has no `IsUnique` left in the loop and no push. One with an
//! `IsUnique` left keeps only its length, and its row says so. Each row
//! also bounds the list's region around its loop ([`regions`]).
//!
//! Why it is sound: a buffer made unique before the loop stays unique,
//! since nothing in the loop can make a second owner of it (rule 2: no
//! copy or reference of the header, which is held nowhere
//! else) and nothing outside the body can reach the place while the loop
//! runs (rule 3). An empty loop runs no `IsUnique`, and uniqueness is never
//! observable but through its cost. One taken from an inner loop costs a
//! copy the loop did not need only when the buffer is shared and no
//! iteration enters that inner loop: one copy per entry at most, against
//! a check per entry of the inner loop.
//!
//! The same argument holds past the loop: a later loop's hoisted check
//! of the same place in the block, with nothing between that can add an
//! owner, is **carried** ([`carry`], `unique_word::CARRIED`): it runs only
//! when the earlier guarded check did not.
//!
//! Data layout: dense tables per instruction and local, reused; the uses
//! of every value in compressed rows; one scan to gather a loop's
//! candidates and one to check them, both over the loop's instruction
//! range, a loop's instructions being the range from its first to itself;
//! the edits join the other passes' for the one rebuild.

use std::ops::Range;

use hd_base::SliceSort as _;
use hd_types::Ty;

use super::flow::{BitArena, Flow, Forward, Suites, forward};
use super::splice;
use super::{Operand, OwnCx, Role, fill, operands};
use crate::ir::{
    Body, BodyKind, DEREF, ELEM, IntrinsicOp, NONE, PlaceView, Proj, ReadMode, Ref, Root, Tag,
    Topology, VARIANT, Word, local_flags, place, ref_word, slots, sub_flags, u32_of, unique_word,
};

/// The longest chain of reads a place is resolved through.
const DEPTH: usize = 8;

/// The most candidates one loop checks.
const MAX: usize = 64;

/// A loop's entry test (`docs/compiler/tir-v2.md`, "Hoisting"): the first
/// `If` of the loop's body block with an exiting arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryTest {
    /// The `If`.
    pub test: u32,
    /// The arm that goes on: the iteration block.
    pub iteration: u32,
    /// Whether the loop leaves when the condition holds (the `If`'s first
    /// arm breaks).
    pub leaves_on_true: bool,
    /// How many statements of the body block stand before the `If`.
    pub prefix: usize,
}

/// The entry test of `Loop` `l`, if it has one: its [`loop_test`], with
/// an arm that goes on.
#[must_use]
pub fn entry_test(b: &Body, topo: &Topology, l: u32) -> Option<EntryTest> {
    let (test, prefix, [then, els]) = loop_test_with(b, l, |exit| {
        // The exit suite may do work before the final break. No edge
        // may resume this loop or bypass the suite into its iteration.
        let start = topo.first[exit as usize];
        (start..exit).all(|i| {
            let tag = b.tags[i as usize];
            if !matches!(tag, Tag::Break | Tag::Continue) {
                return true;
            }
            let label = b.data[i as usize][0];
            b.label_inst.get(label as usize).is_some_and(|&target| {
                (target != l || tag == Tag::Break)
                    && (target < topo.first[l as usize]
                        || target >= l
                        || (start..=exit).contains(&target))
            })
        })
    })?;
    let arms = b.record(b.data[test as usize][1]);
    let iteration = arms.get(usize::from(then)).copied().unwrap_or(NONE);
    (then != els && iteration != NONE).then_some(EntryTest {
        test,
        iteration,
        leaves_on_true: then,
        prefix,
    })
}

/// The statements of `Loop` `l`'s body block, without the blocks among
/// them.
pub fn loop_statements(b: &Body, l: u32) -> impl Iterator<Item = u32> + '_ {
    let body = b.data[l as usize][0];
    b.record(b.data[body as usize][0])
        .iter()
        .copied()
        .filter(|&x| b.tags[x as usize] != Tag::Block)
}

/// The test of `Loop` `l`: the first `If` among its statements, how many
/// statements stand before it, and whether each of its arms (then, else)
/// only breaks out of the loop.
#[must_use]
pub fn loop_test(b: &Body, l: u32) -> Option<(u32, usize, [bool; 2])> {
    loop_test_with(b, l, |_| false)
}

fn loop_test_with(
    b: &Body,
    l: u32,
    exit_prefix: impl Fn(u32) -> bool,
) -> Option<(u32, usize, [bool; 2])> {
    if b.tags.get(l as usize) != Some(&Tag::Loop) {
        return None;
    }
    let (prefix, test) = loop_statements(b, l)
        .enumerate()
        .find(|&(_, x)| b.tags[x as usize] == Tag::If)?;
    let arms = b.record(b.data[test as usize][1]);
    let breaks = |k: usize| {
        let Some(&blk) = arms.get(k).filter(|&&a| a != NONE) else {
            return false;
        };
        if b.tags.get(blk as usize) != Some(&Tag::Block) {
            return false;
        }
        let mut items = b
            .record(b.data[blk as usize][0])
            .iter()
            .filter(|&&x| b.tags[x as usize] != Tag::Block);
        let Some(&x) = items.next_back() else {
            return false;
        };
        let label = b.data[x as usize][0];
        b.tags[x as usize] == Tag::Break
            && b.label_inst.get(label as usize) == Some(&l)
            && (items.next().is_none() || exit_prefix(blk))
    };
    Some((test, prefix, [breaks(0), breaks(1)]))
}

/// The arm of a match whose decision binds values and takes one edge.
fn unconditional_arm(b: &Body, i: usize) -> Option<u32> {
    let [decision, arm] = *b.record(b.data[i][1]) else {
        return None;
    };
    let items = b.record(b.data[decision as usize][0]);
    let (&last, prefix) = items.split_last()?;
    if b.tags[last as usize] != Tag::ToArm || b.data[last as usize][0] != 0 {
        return None;
    }
    let straight = prefix.iter().all(|&x| {
        let mut branches = matches!(
            b.tags[x as usize],
            Tag::Break | Tag::Continue | Tag::Return | Tag::ToArm
        );
        slots(b, x as usize, |_, _, word| branches |= word == Word::Block);
        !branches
    });
    straight.then_some(arm)
}

/// One place a loop may hoist or keep: a local root and its steps (`len`
/// codes of `Tables::csteps` from `start`).
#[derive(Clone, Copy, Debug, Default)]
struct Cand {
    local: u32,
    start: u32,
    len: u32,
    /// From an `IsUnique` of the iteration block (rule 1).
    hoist: bool,
    /// A check runs before any exit can skip it.
    eager: bool,
    /// Rule 3's case for calls: not the whole of a fresh, private local.
    external: bool,
    /// Rules 2 and 3 hold so far.
    ok: bool,
    /// An intrinsic can replace its header (growth or entry insertion).
    pushes: bool,
    /// An element read or store, or a `ListLen`, reads it.
    used: bool,
    /// An `IsUnique` of it stands in the loop.
    unique: bool,
    /// A shared element reference ([`lent_elem_ref`]) passed rule 2: it
    /// holds only when a change's check hoists it.
    lent: bool,
    /// A call that may write passed rule 3 only because the place is behind
    /// an exclusive parameter ([`Tables::excl`]).
    relied: bool,
    /// The whole of a local no reference reaches, checked again with no
    /// rule 3 for calls ([`candidate`]). It gives only a length row.
    lent_param: bool,
}

/// The hoisting pass's dense tables, reused across bodies.
#[derive(Default)]
pub(crate) struct Tables {
    pending: splice::Pending,
    /// The loops, outermost first.
    loops: Vec<(u32, u32)>,
    /// Per local: a `Ref` roots at it; a closure captures it; a parameter;
    /// every value stored into all of it is fresh; a read of it keeps a
    /// value that may share a buffer or reach a place (rule 2's copies,
    /// anywhere in the body).
    addressed: Vec<bool>,
    captured: Vec<bool>,
    /// Per local: a `Ref` of it may outlive its uses' span (it is no local
    /// reference, or a use keeps it or makes a value that may hold it).
    held: Vec<bool>,
    /// The `Ref`s of a local's storage, by local: (local, ref). Each one
    /// that is not `held` reaches the local from itself to its last use.
    refs: Vec<(u32, u32)>,
    /// The loop being checked: its first instruction and itself.
    span: (u32, u32),
    param: Vec<bool>,
    fresh: Vec<bool>,
    escapes: Vec<bool>,
    /// Per local: a read through it keeps a value that holds a reference,
    /// which may reach any place of the local.
    reaches: Vec<bool>,
    /// Per local: its parameter index when an exclusive copy could rely on
    /// nothing else reaching what it refers to, else `NONE`.
    excl: Vec<u32>,
    /// Per local: a `&T` or `&mut T` parameter the body never stores
    /// over. Two such parameters lend places that never overlap when
    /// either is `&mut` (`ref.excl.params.disjoint`), so a change in one's
    /// place, short of a further dereference, never reaches the other's.
    disjoint: Vec<bool>,
    /// The parameters a hoist relied on or, in a plain body, would have
    /// ([`crate::own::OwnScratch::relies`]).
    pub(crate) relies: u64,
    /// The places of the other such kept reads, each a second owner of
    /// what that place holds: (local, start, len) into `kept_steps`.
    kept_places: Vec<(u32, u32, u32)>,
    kept_steps: Vec<u32>,
    /// The stores of a whole local moved from another local: (to, from).
    moves: Vec<(u32, u32)>,
    /// Per local: its stores of all of it.
    stores: Vec<u32>,
    /// The loop's element reference locals: (local, candidate), a local
    /// whose every store is a local `&mut` reference to an element of the
    /// candidate that the loop uses up ([`elem_ref`]).
    elems: Vec<(u32, u32)>,
    /// Per value: its uses (user and role), in compressed rows, and its
    /// last use.
    use_start: Vec<u32>,
    use_at: Vec<(u32, Role)>,
    last_use: Vec<u32>,
    /// The `borrow` reads of a local's own place (no element step), by
    /// local: (local, read).
    borrows: Vec<(u32, u32)>,
    /// Per instruction: an `IsUnique` already removed or proved unnecessary.
    gone: Vec<bool>,
    leaves: Vec<bool>,
    cands: Vec<Cand>,
    csteps: Vec<u32>,
    /// The `IsUnique`s of each candidate in the loop: (candidate, inst).
    hits: Vec<(u32, u32)>,
    /// (candidate, inner loop): a check of the candidate that inner loop
    /// runs on each iteration before any exit, so that loop's own hoist
    /// makes it eager; sorted before use.
    inner_eager: Vec<(u32, u32)>,
    /// Per `Body::stable_lists` row in push order, its candidate, whose
    /// steps are in `rsteps` ([`regions`]).
    rkeys: Vec<Cand>,
    rsteps: Vec<u32>,
    /// The hoisted checks, in loop order, inserted after [`carry`]; their
    /// places' steps and their loops' original checks.
    waits: Vec<Wait>,
    wsteps: Vec<u32>,
    whits: Vec<u32>,
    /// [`carry`]'s available facts: (local, steps start, steps len, word,
    /// first instruction of the loop whose check made it).
    facts: Vec<(u32, u32, u32, u32, u32)>,
    steps: Vec<u32>,
    raw: Vec<u32>,
    ops: Vec<Operand>,
}

/// A hoisted `IsUnique` waiting for its insertion before loop `l`, at
/// `at` (its block and position), of place `word` with `kind` its
/// `unique_word`: candidate `local`'s place with steps `steps` (start, len
/// in `Tables::wsteps`), and the loop's checks of it, `hits` (start, len
/// in `Tables::whits`).
#[derive(Clone, Copy)]
struct Wait {
    l: u32,
    at: (u32, u32),
    word: u32,
    kind: u32,
    local: u32,
    steps: (u32, u32),
    hits: (u32, u32),
}

impl Tables {
    /// Whether a kept read may hold the buffer of the place in `steps` at
    /// local `l`, or reach it: one of a value holding a reference read
    /// through `l`, or of a place that holds that place (a prefix of
    /// `steps`) or lies in it. A kept copy of a part beside it (a `usize`
    /// or a string field) is a second owner of that part only.
    fn kept_through(&self, l: u32) -> bool {
        self.reaches[l as usize]
            || self.kept_places.iter().any(|&(k, start, len)| {
                let e = &self.kept_steps[start as usize..(start + len) as usize];
                k == l && (prefix(e, &self.steps) || prefix(&self.steps, e))
            })
    }

    /// Whether a reference may reach local `l` while the loop in `span`
    /// runs: one taken in it, or one that lives across its entry. A local
    /// reference taken and used up before the loop, or after it, reaches
    /// nothing there, so a frame-slot local is then as private as a Wasm
    /// local in it (#1353).
    fn reached_in_loop(&self, l: u32) -> bool {
        if !self.addressed[l as usize] {
            return false;
        }
        if self.held[l as usize] {
            return true;
        }
        let (lo, lp) = self.span;
        let from = self.refs.partition_point(|&(x, _)| x < l);
        self.refs[from..]
            .iter()
            .take_while(|&&(x, _)| x == l)
            .any(|&(_, r)| ref_in_loop(r, self.last_use[r as usize], lo, lp))
    }
}

/// Resolves the place at `word` through the reads its value roots come
/// from (`%h = Read [$xs]` makes `[%h [%i]]` the place `[$xs [%i]]`): its
/// local root, or `NONE`, with every step into `out`. Also whether the
/// place's own root is a value and none of its own steps goes into memory:
/// a place inside a temporary, which no write of it reaches.
pub(crate) fn resolve(b: &Body, word: u32, out: &mut Vec<u32>, raw: &mut Vec<u32>) -> (u32, bool) {
    out.clear();
    raw.clear();
    let mut views = [b.view(word); DEPTH];
    let mut depth = 0;
    let mut word = word;
    let mut temp = false;
    let local = loop {
        let p = b.view(word);
        if depth < DEPTH {
            views[depth] = p;
        }
        depth += 1;
        // Hoisting tracks only a local's and a value's steps.
        if depth == 1 && matches!(p.root, Root::Local(_) | Root::Value(_)) {
            let memory = p.push_steps(b, raw) != (0, false);
            temp = p.value().is_some() && !memory;
        }
        match p.root {
            Root::Local(l) => break l,
            Root::Value(v) if depth < DEPTH && b.tags[v as usize] == Tag::Read => {
                word = b.data[v as usize][0];
            }
            _ => break NONE,
        }
    };
    if depth > DEPTH || local == NONE {
        return (NONE, temp);
    }
    for p in views[..depth].iter().rev() {
        p.push_steps(b, out);
    }
    (local, temp)
}

/// Whether `a` is a prefix of `c` (or equal).
pub(crate) fn prefix(a: &[u32], c: &[u32]) -> bool {
    a.len() <= c.len() && a.iter().zip(c).all(|(x, y)| x == y)
}

/// Whether steps `s` are a hoistable place's: one leading dereference at
/// most, then fields.
pub(crate) fn hoistable(s: &[u32]) -> bool {
    s.iter()
        .enumerate()
        .all(|(k, &c)| (c == DEREF && k == 0) || c < VARIANT)
}

/// A value-producing call: may it reach memory outside its arguments? A
/// call that writes nothing may still return a copy of a header that
/// `p` holds, a second owner of its buffer, unless its result is uncounted.
pub(crate) fn writes(b: &Body, cx: &dyn OwnCx, x: usize) -> bool {
    match b.tags[x] {
        Tag::Call => b.callee(x).is_none_or(|c| cx.may_write(&c)) || cx.counted(b.ty[x]),
        Tag::CallValue | Tag::DefaultCall => true,
        _ => false,
    }
}

/// Intrinsics that can replace the collection header rather than just its elements.
pub(crate) fn changes_header(op: Option<IntrinsicOp>) -> bool {
    !matches!(
        op,
        Some(
            IntrinsicOp::ListLen
                | IntrinsicOp::MapLen
                | IntrinsicOp::MapGet
                | IntrinsicOp::MapSlots
                | IntrinsicOp::MapSlotNext
                | IntrinsicOp::MapSlotEntry
        )
    )
}

/// An intrinsic that changes, copies or pins its collection, or calls std code that may.
fn changes(op: Option<IntrinsicOp>) -> bool {
    !matches!(
        op,
        Some(
            IntrinsicOp::ListLen
                | IntrinsicOp::MapLen
                | IntrinsicOp::MapGet
                | IntrinsicOp::MapEntry
                | IntrinsicOp::MapSlots
                | IntrinsicOp::MapSlotNext
                | IntrinsicOp::MapSlotEntry
                | IntrinsicOp::StrIndex
                | IntrinsicOp::StrConcat
                | IntrinsicOp::StrEq
        )
    )
}

/// Whether statement `x` of an entry test's prefix may run once more
/// before its loop, as the guard of what hoists there (rule 1): a copy of
/// a value with no counted leaf, a `borrow` and its kept `Drop`, a
/// primitive, a scalar coercion, a length, or `and` and `or` of such.
fn pure(b: &Body, cx: &dyn OwnCx, x: u32, budget: &mut usize) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    let i = x as usize;
    let [a, w] = b.data[i];
    let scalar = !cx.counted(b.ty[i]);
    match b.tags[i] {
        Tag::Read => (w == ReadMode::Copy as u32 && scalar) || w == ReadMode::Borrow as u32,
        // The matching end of a header borrow: it neither owns a copy
        // nor replaces the header, so repeating this loan end is pure.
        Tag::Drop => unique_header(b, a).is_some_and(|v| b.is_borrow(v)),
        Tag::Prim => true,
        Tag::Coerce => scalar,
        Tag::Intrinsic => matches!(
            IntrinsicOp::from_u32(a),
            Some(IntrinsicOp::ListLen | IntrinsicOp::MapLen)
        ),
        Tag::And | Tag::Or => {
            let blk = w as usize;
            b.tags.get(blk) == Some(&Tag::Block)
                && b.record(b.data[blk][0])
                    .iter()
                    .filter(|&&m| b.tags[m as usize] != Tag::Block)
                    .all(|&m| pure(b, cx, m, budget))
        }
        _ => false,
    }
}

impl Tables {
    fn cand_steps(&self, c: &Cand) -> &[u32] {
        &self.csteps[c.start as usize..(c.start + c.len) as usize]
    }

    /// The uses of value `v`.
    fn uses(&self, v: u32) -> &[(u32, Role)] {
        let v = v as usize;
        &self.use_at[self.use_start[v] as usize..self.use_start[v + 1] as usize]
    }

    /// Whether a read's value is kept by a use (rule 2's copy): stored,
    /// passed owned or as an argument, a block's value, coerced, or
    /// copied by an intrinsic.
    fn kept(&self, b: &Body, r: u32) -> bool {
        self.uses(r).iter().any(|&(u, role)| keeps(b, u, role))
    }
}

/// Whether a use by `user` in role `role` keeps the value it uses, so a
/// read of a header used so makes another holder of it (rule 2).
pub(crate) fn keeps(b: &Body, user: u32, role: Role) -> bool {
    !matches!(role, Role::Lend | Role::Dropped)
        || b.tags[user as usize] == Tag::Coerce
        || (b.tags[user as usize] == Tag::Intrinsic
            && IntrinsicOp::from_u32(b.data[user as usize][0]) == Some(IntrinsicOp::Item))
}

/// Whether a `Ref` with data word `w` makes a local reference, which never
/// outlives its uses unless one of them holds it ([`holds_use`]).
pub(crate) fn spent_ref(w: u32) -> bool {
    w & ref_word::LOCAL != 0 && w & ref_word::TAKES == 0
}

/// Whether a use of a reference by `user` in role `role` may hold it past
/// the use: it stores it, yields it from a block, coerces it, or makes a
/// value that may hold a reference (one derived from it, or a call's
/// result).
pub(crate) fn holds_use(b: &Body, cx: &dyn OwnCx, user: u32, role: Role) -> bool {
    matches!(role, Role::Consume | Role::Tail)
        || b.tags[user as usize] == Tag::Coerce
        || cx.holds_ref(b.ty[user as usize])
}

/// Whether a local reference from `Ref` `r`, used last at `last`, may reach
/// its local while loop `lp`, whose first instruction is `lo`, runs: it is
/// taken in the loop, or lives across its entry. One taken and used up
/// before the loop, or after it, reaches nothing there.
pub(crate) fn ref_in_loop(r: u32, last: u32, lo: u32, lp: u32) -> bool {
    (lo..=lp).contains(&r) || (r < lo && last >= lo)
}

/// Runs hoisting over `b`, as the pending edits leave it, adding its own.
pub(crate) fn run(
    b: &mut Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    edits: &mut splice::Tables,
) {
    b.stable_lists.clear();
    t.relies = 0;
    let n = b.len();
    let fresh = fresh_buffers(b, cx);
    let element_checks = super::ElementChecks::new(b);
    let users = Users::default();
    let mut marked = Vec::new();
    for i in 0..n {
        if b.tags[i] == Tag::IsUnique
            && b.data[i][1] == 0
            && fresh_level(b, &fresh, b.data[i][0]) >= UNIQUE
        {
            b.data[i][1] = unique_word::FRESH;
            marked.push(i);
        }
    }
    for i in 0..n {
        // Not in a loop, whose checks hoisting may move.
        if b.tags[i] == Tag::IsUnique
            && b.data[i][1] == 0
            && (topo.loop_of[i] == NONE || param_place(b, b.data[i][0], &mut Vec::new()).is_some())
            && (element_checks.repeats_unique(i) || repeats(b, topo, &users, i))
        {
            b.data[i][1] = unique_word::REPEAT;
            marked.push(i);
        }
    }
    if !b.tags.contains(&Tag::Loop) {
        return;
    }
    t.leaves = leaves(b, topo);
    t.pending.build(n, edits);
    t.loops.clear();
    for i in (0..n).filter(|&i| b.tags[i] == Tag::Loop) {
        t.loops.push((topo.first[i], u32_of(i)));
    }
    // Outermost first: an outer loop starts no later and ends later.
    t.loops
        .sort_stable_by_key(|&(f, l)| (f, std::cmp::Reverse(l)));
    facts(b, cx, t);
    exclusive_params(b, cx, t);
    fill(&mut t.gone, n, false);
    // A fresh buffer's checks run nowhere: none hoists.
    for i in marked {
        t.gone[i] = true;
    }
    t.rkeys.clear();
    t.rsteps.clear();
    t.waits.clear();
    t.wsteps.clear();
    t.whits.clear();
    for k in 0..t.loops.len() {
        let l = t.loops[k].1;
        hoist_loop(b, topo, cx, t, edits, l);
    }
    carry(b, topo, t, edits, &users);
    regions(b, cx, topo, t);
    b.stable_lists.sort_stable();
    b.stable_lists.dedup();
}

/// Whether `b` runs in exclusive mode (`sub_flags::EXCLUSIVE`).
pub(crate) fn is_exclusive(b: &Body) -> bool {
    b.sub_flags
        .first()
        .is_some_and(|f| f & sub_flags::EXCLUSIVE != 0)
}

/// Whether the place at parameter `l`, with steps `s`, lies behind a `&T`
/// or `&mut T` parameter of a body that can have an exclusive copy: an
/// exclusive call leaves nothing else able to reach it.
pub(crate) fn exclusive_place(b: &Body, cx: &dyn OwnCx, l: u32, s: &[u32]) -> bool {
    let params = super::params(b);
    s.first() == Some(&DEREF)
        && matches!(b.kind, BodyKind::Fn | BodyKind::DeriveInstance)
        && !b.tags.iter().any(|&tag| tag.is_await())
        && params
            .iter()
            .position(|&p| p == l)
            .is_some_and(|k| k < 64 && cx.local_ref_param(b.item, k, params.len()))
}

/// Fills `t.excl` for the body: in release (a probe in a plain body), each
/// parameter whose reference the body never stores over.
/// Also fills `t.disjoint`, in every body.
fn exclusive_params(b: &Body, cx: &dyn OwnCx, t: &mut Tables) {
    fill(&mut t.excl, b.local_ty.len(), NONE);
    fill(&mut t.disjoint, b.local_ty.len(), false);
    let excl = is_exclusive(b) || cx.summarizes();
    for (k, &l) in super::params(b).iter().enumerate() {
        if t.stores[l as usize] == 0 && exclusive_place(b, cx, l, &[DEREF]) {
            t.disjoint[l as usize] = true;
            if excl {
                t.excl[l as usize] = u32_of(k);
            }
        }
    }
}

/// Whether a change at local `l` with `steps` stays in another parameter's
/// place than candidate `c`'s, both [`Tables::disjoint`]: one leading
/// dereference and none after it, since a reference or pointer stored in
/// that place may lead anywhere. LLVM's `noalias` arguments and Rust's
/// `&mut` give the same scoped guarantee. cost: O(steps), within the
/// candidate scan [`check`] already makes over them.
fn apart_param(t: &Tables, c: &Cand, l: u32, steps: &[u32]) -> bool {
    l != c.local
        && t.disjoint.get(l as usize) == Some(&true)
        && t.disjoint.get(c.local as usize) == Some(&true)
        && t.cand_steps(c).first() == Some(&DEREF)
        && steps.first() == Some(&DEREF)
        && !steps[1..].contains(&DEREF)
}

/// The users of each value, in compressed rows built in one pass over the
/// body on first use, as LLVM keeps a use-list per value: the question "is
/// every use of this borrow between two checks" then reads the borrow's
/// own users, not the whole body.
#[derive(Default)]
pub(crate) struct Users(std::cell::OnceCell<UserRows>);

/// The row starts per value, and the (user, role) entries they index.
type UserRows = (Vec<u32>, Vec<(u32, Role)>);

impl Users {
    fn of(&self, b: &Body, v: u32) -> &[(u32, Role)] {
        let (start, at) = self.0.get_or_init(|| {
            crate::work::hoist_scan_work(b.len());
            let n = b.len();
            let mut ops = Vec::new();
            let mut start = vec![0u32; n + 1];
            for i in 0..n {
                operands(b, i, &mut ops);
                for op in &ops {
                    start[op.value as usize + 1] += 1;
                }
            }
            for v in 0..n {
                start[v + 1] += start[v];
            }
            let mut fill = start[..n].to_vec();
            let mut at = vec![(NONE, Role::Lend); start[n] as usize];
            for i in 0..n {
                operands(b, i, &mut ops);
                for op in &ops {
                    let k = &mut fill[op.value as usize];
                    at[*k as usize] = (u32_of(i), op.role);
                    *k += 1;
                }
            }
            (start, at)
        });
        let rows = &at[start[v as usize] as usize..start[v as usize + 1] as usize];
        crate::work::hoist_scan_work(1 + rows.len());
        rows
    }
}

/// Whether `IsUnique` `i`, of all of a local, repeats an earlier one of
/// the same local in its block with nothing between that can share the
/// buffer (step 15b): the statements between are reads, stores, operators,
/// constructions, drops and intrinsics other than a std call's, none of
/// them naming all of the local (no whole read, store or drop of it: an
/// element or field access is fine), so no copy, call or block between
/// makes a second owner of the buffer the first check left unique. A
/// `Retain` of a value made between the checks counts that value, which
/// names none of the local ([`retained_between`]).
pub(crate) fn repeats(b: &Body, topo: &Topology, users: &Users, i: usize) -> bool {
    let p = b.view(b.data[i][0]);
    let (Some(l), true) = (p.local(), p.whole()) else {
        return repeats_through(b, topo, users, i);
    };
    let blk = topo.blk[i];
    if blk == NONE {
        return false;
    }
    let list = b.record(b.data[blk as usize][0]);
    let pos = topo.pos[i] as usize;
    let mut retained = Vec::new();
    for k in (0..pos).rev() {
        let m = list[k] as usize;
        let q = b.view(b.data[m][0]);
        let names_all = q.whole() && q.local() == Some(l);
        match b.tags[m] {
            Tag::Retain if value_retain(b, m) => retained.push(b.data[m][0]),
            Tag::Retain
                if crate::ir::count::Info::read(b, m)
                    .is_some_and(|c| c.at == crate::ir::count::At::Operation) => {}
            Tag::Release | Tag::FlagSet | Tag::FlagClear => {}
            Tag::IsUnique if names_all => return retained_between(topo, blk, k, &retained),
            Tag::Read | Tag::Store | Tag::Drop | Tag::IsUnique if !names_all => {}
            Tag::Prim | Tag::NewStruct | Tag::NewTuple | Tag::NewVariant | Tag::Coerce => {}
            Tag::Intrinsic if IntrinsicOp::from_u32(b.data[m][0]) != Some(IntrinsicOp::Item) => {}
            _ => return false,
        }
    }
    false
}

/// The steps of a place behind a parameter reference, `[*$p .f .g]`: one
/// leading dereference of a parameter, then fields. Into `out`; the
/// parameter. Its target was there before the body ran, so it is none of
/// the body's own locals.
pub(crate) fn param_place(b: &Body, word: u32, out: &mut Vec<u32>) -> Option<u32> {
    let p = b.view(word);
    let l = p.local()?;
    if b.local_flags
        .get(l as usize)
        .is_none_or(|f| f & local_flags::PARAM == 0)
    {
        return None;
    }
    out.clear();
    p.push_steps(b, out);
    (out.first() == Some(&DEREF) && out[1..].iter().all(|&s| s < VARIANT)).then_some(l)
}

/// [`repeats`] for a place behind a parameter reference ([`param_place`],
/// step 15c): an earlier `IsUnique` of the same place in the block, and
/// between them only operators, constructions, intrinsics other than a std
/// call's, `IsUnique`s (which only make a buffer unique), drops of values
/// and of places that do not hold the buffer, `borrow` reads of the place
/// whose every use is between them and keeps nothing, and reads and stores
/// that cannot reach its header: under the parameter, of another field or
/// below the place with no second dereference; of a local's or a
/// temporary's own storage. A read or store through any other dereference,
/// a pointer or a global may alias the place, so it stops the search, as
/// does a call, a block, a copy or move of the place or of what holds it,
/// and a store over either. A `Retain` of a value made between the checks
/// counts only that value ([`retained_between`]). No second owner of the
/// buffer the first check left unique can appear.
fn repeats_through(b: &Body, topo: &Topology, users: &Users, i: usize) -> bool {
    let mut ts = Vec::new();
    let Some(pl) = param_place(b, b.data[i][0], &mut ts) else {
        return false;
    };
    let blk = topo.blk[i];
    if blk == NONE {
        return false;
    }
    let list = b.record(b.data[blk as usize][0]);
    let pos = topo.pos[i] as usize;
    let (mut qs, mut raw, mut lent) = (Vec::new(), Vec::new(), Vec::new());
    let mut retained = Vec::new();
    let mut start = None;
    for k in (0..pos).rev() {
        let m = list[k] as usize;
        let tag = b.tags[m];
        match tag {
            Tag::Retain if value_retain(b, m) => {
                retained.push(b.data[m][0]);
                continue;
            }
            Tag::Retain
                if crate::ir::count::Info::read(b, m)
                    .is_some_and(|c| c.at == crate::ir::count::At::Operation) =>
            {
                continue;
            }
            Tag::Release
            | Tag::FlagSet
            | Tag::FlagClear
            | Tag::Prim
            | Tag::NewStruct
            | Tag::NewTuple
            | Tag::NewVariant
            | Tag::Coerce => continue,
            Tag::Intrinsic if IntrinsicOp::from_u32(b.data[m][0]) != Some(IntrinsicOp::Item) => {
                continue;
            }
            Tag::Read | Tag::Store | Tag::Drop | Tag::IsUnique => {}
            _ => return false,
        }
        let (l, temp) = resolve(b, b.data[m][0], &mut qs, &mut raw);
        let ours = l == pl;
        let holds = ours && prefix(&qs, &ts);
        if tag == Tag::IsUnique {
            if holds && qs.len() == ts.len() {
                start = Some(k);
                break;
            }
            continue;
        }
        if tag == Tag::Drop {
            if holds && b.view(b.data[m][0]).local().is_some() {
                return false;
            }
            continue;
        }
        if tag == Tag::Read && b.data[m][1] == ReadMode::Borrow as u32 {
            if holds {
                lent.push(u32_of(m));
            }
            continue;
        }
        // A copy, a move or a store.
        let apart = if ours {
            !holds && !qs[1..].contains(&DEREF)
        } else if l == NONE {
            temp || matches!(b.view(b.data[m][0]).root, Root::Const(_))
        } else {
            !qs.contains(&DEREF)
        };
        if !apart {
            return false;
        }
    }
    let Some(start) = start else {
        return false;
    };
    if !retained_between(topo, blk, start, &retained) {
        return false;
    }
    if lent.is_empty() {
        return true;
    }
    // Each borrow of the place is used only between the checks, by uses
    // that keep nothing.
    // A user is between them when it is a member of this block's list after
    // the first check and before this one.
    let between = |x: u32| {
        topo.blk[x as usize] == blk && (start + 1..pos).contains(&(topo.pos[x as usize] as usize))
    };
    lent.iter().all(|&v| {
        users
            .of(b, v)
            .iter()
            .all(|&(x, role)| between(x) && !keeps(b, x, role))
    })
}

/// Whether `Retain` `m` counts its value's own result (`At::Value`): the
/// count a copy read takes, which retains planning places after hoisting.
fn value_retain(b: &Body, m: usize) -> bool {
    crate::ir::count::Info::read(b, m).is_some_and(|c| {
        c.at == crate::ir::count::At::Value && c.part == crate::ir::count::Part::Result
    })
}

/// Whether each value in `retained` is an instruction of block `blk` after
/// position `start`, the first check: a value the scan between the checks
/// let through, which holds no header of the checked place, so its count
/// adds no owner of that buffer. A value made before the first check may
/// be that buffer, uncounted until its `Retain`, which would then share
/// what the check left unique.
fn retained_between(topo: &Topology, blk: u32, start: usize, retained: &[u32]) -> bool {
    retained.iter().all(|&v| {
        Ref(v).as_inst().is_some_and(|x| {
            let x = x.0 as usize;
            topo.blk[x] == blk && topo.pos[x] as usize > start
        })
    })
}

/// Whether instruction `x`, between a check that left the buffer of place
/// `(pl, ts)` unique and a later check of it, adds no owner of that
/// buffer (#2919): an operator, a construction, a coercion, a release, a
/// drop flag, an `IsUnique` (which only makes a buffer unique), an
/// intrinsic other than a std call's, a `Retain` of a value made at
/// `from` or later (a value made before the first check may be the
/// buffer, uncounted until then), or a read, store or drop that cannot
/// reach the header as [`repeats_through`] reads them; a `borrow` read of
/// the place passes when no use keeps it. A call, a suspension, a
/// reference, a branch, a loop and anything else may, so it stops. It
/// never copies a buffer, so the scans that call it pay one resolve each.
fn leaves_unique(
    b: &Body,
    users: &Users,
    x: usize,
    (pl, ts): (u32, &[u32]),
    from: u32,
    (qs, raw): (&mut Vec<u32>, &mut Vec<u32>),
) -> bool {
    let tag = b.tags[x];
    match tag {
        Tag::Retain if value_retain(b, x) => {
            return Ref(b.data[x][0]).as_inst().is_some_and(|v| v.0 >= from);
        }
        Tag::Retain => {
            return crate::ir::count::Info::read(b, x)
                .is_some_and(|c| c.at == crate::ir::count::At::Operation);
        }
        Tag::Release
        | Tag::FlagSet
        | Tag::FlagClear
        | Tag::Prim
        | Tag::NewStruct
        | Tag::NewTuple
        | Tag::NewVariant
        | Tag::Coerce
        | Tag::IsUnique => return true,
        Tag::Intrinsic => {
            return IntrinsicOp::from_u32(b.data[x][0]) != Some(IntrinsicOp::Item);
        }
        Tag::Read | Tag::Store | Tag::Drop => {}
        _ => return false,
    }
    let (l, temp) = resolve(b, b.data[x][0], qs, raw);
    let ours = l == pl;
    let holds = ours && prefix(qs, ts);
    if tag == Tag::Drop {
        return !(holds && b.view(b.data[x][0]).local().is_some());
    }
    if tag == Tag::Read && b.data[x][1] == ReadMode::Borrow as u32 {
        return !holds || (users.of(b, u32_of(x)).iter()).all(|&(u, role)| !keeps(b, u, role));
    }
    // A copy, a move or a store. `holds` is false only for nonempty steps.
    if ours {
        !holds && !qs[1..].contains(&DEREF)
    } else if l == NONE {
        temp || matches!(b.view(b.data[x][0]).root, Root::Const(_))
    } else {
        !qs.contains(&DEREF)
    }
}

/// **Carried uniqueness** (#2919, `docs/compiler/tir-v2.md`, "Carried
/// uniqueness"): a hoisted check of place `p` before loop `L2` repeats
/// an earlier hoisted check of `p` before loop `L1` in the same block
/// when nothing between them can add an owner of the buffer: `L1` itself
/// keeps it unique (the rules that hoisted its check), and each statement
/// after it passes [`leaves_unique`]. A loop between with its own check of
/// `p` carries the fact through; any other loop, branch or call stops it.
/// The first check runs only when `L1`'s entry test lets it, so the later
/// one becomes `unique_word::CARRIED`: the backend runs it only when no
/// check of its place word ran, as the last hoisted one's guard and any
/// carried check since record in one flag. A deferred decision before
/// `L2` becomes that carried check too, and its loop's checks go. Followed: LLVM's `EarlyCSE`, a scoped table of
/// available facts walked in dominance order (here a block's statements,
/// which run in order) and invalidated by what may write; Swift's
/// `COWArrayOpts` hoists a `make_mutable` out of a loop by the same "no
/// retain of the array in between" proof. Where hd differs: the first
/// check is guarded, so a flag, not dominance alone, carries the fact.
/// Cost: the waits sorted, then one walk over the statements between two
/// waited loops of one block, each instruction asked once per fact
/// (at most the places hoisted before one loop); a statement holding a
/// stop is skipped whole by a prefix count. O(n + waits log waits + the
/// region's instructions × facts).
fn carry(b: &Body, topo: &Topology, t: &mut Tables, edits: &mut splice::Tables, users: &Users) {
    let mut order: Vec<u32> = (0..u32_of(t.waits.len())).collect();
    order.sort_stable_by_key(|&w| t.waits[w as usize].at);
    let shared = order
        .windows(2)
        .any(|p| t.waits[p[0] as usize].at.0 == t.waits[p[1] as usize].at.0);
    if shared {
        crate::work::hoist_scan_work(b.len());
        // Per instruction: how many before it stop every fact.
        let mut stops = vec![0u32; b.len() + 1];
        for x in 0..b.len() {
            let quiet = matches!(
                b.tags[x],
                Tag::Retain
                    | Tag::Release
                    | Tag::FlagSet
                    | Tag::FlagClear
                    | Tag::Prim
                    | Tag::NewStruct
                    | Tag::NewTuple
                    | Tag::NewVariant
                    | Tag::Coerce
                    | Tag::IsUnique
                    | Tag::Read
                    | Tag::Store
                    | Tag::Drop
            ) || (b.tags[x] == Tag::Intrinsic
                && IntrinsicOp::from_u32(b.data[x][0]) != Some(IntrinsicOp::Item));
            stops[x + 1] = stops[x] + u32::from(!quiet);
        }
        let (mut qs, mut raw) = (Vec::new(), Vec::new());
        let mut k = 0;
        while k < order.len() {
            let blk = t.waits[order[k] as usize].at.0;
            let list = b.record(b.data[blk as usize][0]);
            t.facts.clear();
            let mut prev: Option<u32> = None;
            while k < order.len() && t.waits[order[k] as usize].at.0 == blk {
                let (l, pos) = {
                    let w = t.waits[order[k] as usize];
                    (w.l, w.at.1)
                };
                // The statements since the last waited loop.
                for &s in prev.map_or(&[][..], |q| &list[q as usize + 1..pos as usize]) {
                    if t.facts.is_empty() {
                        break;
                    }
                    let s = s as usize;
                    crate::work::hoist_scan_work(1);
                    if b.tags[s] == Tag::Block && topo.owner[s] != NONE {
                        continue;
                    }
                    let lo = topo.first[s] as usize;
                    if stops[s + 1] != stops[lo] {
                        t.facts.clear();
                        break;
                    }
                    for x in lo..=s {
                        crate::work::hoist_scan_work(t.facts.len());
                        let mut f = 0;
                        while f < t.facts.len() {
                            let (pl, st, len, _, from) = t.facts[f];
                            let ts = &t.wsteps[st as usize..(st + len) as usize];
                            if leaves_unique(b, users, x, (pl, ts), from, (&mut qs, &mut raw)) {
                                f += 1;
                            } else {
                                t.facts.swap_remove(f);
                            }
                        }
                    }
                }
                // This loop's checks: a fact of the same place carries
                // each; the loop keeps only its own places' facts.
                let mut next = Vec::new();
                while k < order.len() && t.waits[order[k] as usize].l == l {
                    let wi = order[k] as usize;
                    k += 1;
                    let w = t.waits[wi];
                    let ws = &t.wsteps[w.steps.0 as usize..(w.steps.0 + w.steps.1) as usize];
                    let same = t.facts.iter().copied().find(|&(pl, st, len, _, _)| {
                        pl == w.local && &t.wsteps[st as usize..(st + len) as usize] == ws
                    });
                    match (same, w.kind) {
                        (Some(f), _) => {
                            t.waits[wi].kind = unique_word::CARRIED;
                            t.waits[wi].word = f.3;
                            if w.kind != unique_word::HOISTED {
                                // The deferred decision's checks in the
                                // loop go with it.
                                for h in w.hits.0..w.hits.0 + w.hits.1 {
                                    edits.remove(t.whits[h as usize]);
                                }
                            }
                            next.push(f);
                        }
                        (None, unique_word::HOISTED) => {
                            next.push((
                                w.local,
                                w.steps.0,
                                w.steps.1,
                                w.word,
                                topo.first[l as usize],
                            ));
                        }
                        (None, _) => {}
                    }
                }
                t.facts.clear();
                t.facts.extend(next);
                prev = Some(pos);
            }
        }
    }
    // Inserted per loop, a carried check first: it runs where it stands,
    // so the reads the proofs add before a loop's hoisted checks follow it.
    let mut k = 0;
    while k < t.waits.len() {
        let l = t.waits[k].l;
        let end = k + t.waits[k..].iter().take_while(|w| w.l == l).count();
        for carried in [true, false] {
            for w in &t.waits[k..end] {
                if (w.kind == unique_word::CARRIED) == carried {
                    edits.insert(
                        w.at.0,
                        w.at.1,
                        Tag::IsUnique,
                        [w.word, w.kind],
                        Ty::VOID,
                        b.syn[w.l as usize],
                    );
                }
            }
        }
        k = end;
    }
}

/// Whether `IsUnique` `i`, carried, repeats a hoisted or carried check of
/// the same place word earlier in its block with nothing between that can
/// add an owner ([`carry`]): back from it, each statement passes
/// [`leaves_unique`] until a loop; the statements before that loop are
/// those quiet ones and hoisted checks, among them one of the place word,
/// which is that loop's own and keeps its buffer unique through it. A
/// `Retain` between counts only a value made after that check. Read by
/// the owned verifier on the final body. O(the statements between).
pub(crate) fn carries(b: &Body, topo: &Topology, users: &Users, i: usize) -> bool {
    use unique_word::{CARRIED, DEFERRED_CACHE, DEFERRED_INIT, HOISTED};
    let word = b.data[i][0];
    let (mut ts, mut qs, mut raw) = (Vec::new(), Vec::new(), Vec::new());
    let (pl, _) = resolve(b, word, &mut ts, &mut raw);
    let blk = topo.blk[i];
    if pl == NONE || !hoistable(&ts) || blk == NONE {
        return false;
    }
    let list = b.record(b.data[blk as usize][0]);
    let mut crossed = false;
    // The retains between, judged once the first check is found.
    let mut retained = Vec::new();
    for &s in list[..topo.pos[i] as usize].iter().rev() {
        let s = s as usize;
        let tag = b.tags[s];
        if tag == Tag::IsUnique && matches!(b.data[s][1], HOISTED | CARRIED) && b.data[s][0] == word
        {
            let at = u32_of(s);
            return crossed && retained.iter().all(|&v| v > at);
        }
        let skip = match tag {
            Tag::Block => topo.owner[s] != NONE,
            Tag::IsUnique => matches!(
                b.data[s][1],
                HOISTED | CARRIED | DEFERRED_INIT | DEFERRED_CACHE
            ),
            // Only the loop a check of the place waits for.
            Tag::Loop if !crossed => {
                crossed = true;
                true
            }
            Tag::Loop => return false,
            _ => false,
        };
        if skip {
            continue;
        }
        for x in topo.first[s] as usize..=s {
            if b.tags[x] == Tag::Retain && value_retain(b, x) {
                if let Some(v) = Ref(b.data[x][0]).as_inst() {
                    retained.push(v.0);
                    continue;
                }
                return false;
            }
            if !leaves_unique(b, users, x, (pl, &ts), 0, (&mut qs, &mut raw)) {
                return false;
            }
        }
    }
    false
}

/// The loop carried `IsUnique` `i` stands before: the next statement of
/// its block that is a loop, past hoisted checks and statements that pass
/// [`leaves_unique`] (the length reads the proofs add), whose rules the
/// owned verifier then checks as a hoisted check's. O(those statements).
pub(crate) fn carried_loop(b: &Body, topo: &Topology, users: &Users, i: usize) -> Option<u32> {
    use unique_word::{CARRIED, DEFERRED_CACHE, DEFERRED_INIT, HOISTED};
    let (mut ts, mut qs, mut raw) = (Vec::new(), Vec::new(), Vec::new());
    let (pl, _) = resolve(b, b.data[i][0], &mut ts, &mut raw);
    let blk = topo.blk[i];
    if pl == NONE || blk == NONE {
        return None;
    }
    let list = b.record(b.data[blk as usize][0]);
    for &s in &list[topo.pos[i] as usize + 1..] {
        let x = s as usize;
        match b.tags[x] {
            Tag::Loop => return Some(s),
            Tag::Block if topo.owner[x] != NONE => {}
            Tag::IsUnique
                if matches!(
                    b.data[x][1],
                    HOISTED | CARRIED | DEFERRED_INIT | DEFERRED_CACHE
                ) => {}
            _ => {
                // The proofs' header code for the loop stands here too
                // (`hd_opt::prove` waits only on hoisted checks), a
                // conditional among it: a branch adds no owner, so only
                // what its arms run is judged.
                let all = (topo.first[x] as usize..=x).all(|y| {
                    matches!(b.tags[y], Tag::If | Tag::Block)
                        || leaves_unique(b, users, y, (pl, &ts), NONE, (&mut qs, &mut raw))
                });
                if !all {
                    return None;
                }
            }
        }
    }
    None
}

/// [`fresh_buffers`]' levels: a buffer nothing else holds, maybe static
/// and empty; and a nonempty one this body allocated, one count.
pub(crate) const UNIQUE: u8 = 1;
pub(crate) const OWNED: u8 = 2;

/// The [`fresh_buffers`] level of all of the local or value `word` names.
pub(crate) fn fresh_level(b: &Body, fresh: &[u8], word: u32) -> u8 {
    let p = b.view(word);
    match p.root {
        _ if !p.whole() => 0,
        Root::Local(l) => fresh[l as usize],
        Root::Value(v) => fresh[b.local_ty.len() + v as usize],
        _ => 0,
    }
}

/// The level of new collection `v`: a body's nonempty literal is a buffer
/// of its own. An empty one may be the static empty buffer, count 0, yet
/// is [`UNIQUE`]: an unchecked change writes below its length, 0, or grows
/// first, its capacity being 0, so never writes into it. A top-level
/// binding's literal may be static data (`static_scalar_list`): 0.
fn new_level(b: &Body, v: usize) -> u8 {
    if !matches!(b.tags[v], Tag::NewList | Tag::NewMap) || b.top_level_initializer(v) {
        0
    } else if b.record(b.data[v][1]).is_empty() {
        UNIQUE
    } else {
        OWNED
    }
}

/// The **fresh buffers** of `b` (step 15a, #2201): per local, then per
/// value, the level of the buffer it holds, for an `IsUnique` with no
/// check and a `Drop` that frees. A value is a new collection
/// ([`new_level`]) or a move of all of a local. A local is no parameter,
/// never captured, stored at least once, each whole store a new
/// collection or a move of another such local: the lowest level. Each
/// one's every use lets nothing share its header. A read either moves all of it out, or is used only by a
/// collection intrinsic that lends it (`ListPush`, `ListFill`, `ListReserve`,
/// `MapSet`, `MapGet`, a length, an entry walk), an operator, a `Drop`,
/// or as the root of a read or a store (an element or a field). A copy of
/// all of it, a count of it, a call argument (the callee may keep it), a
/// store of it, a `Ref` into it, or any other use makes it 0. A `Ref` of
/// all of a local does not, when that reference is only read whole,
/// coerced to its own type, ended, or passed first to a call that changes
/// the list in place and leaves its buffer unique (`OwnCx::keeps_unique`:
/// a reserve, as Swift's `reserveCapacity` ends in `end_cow_mutation
/// [keep_unique]`). O(n + operands), and nothing without a new collection.
pub(crate) fn fresh_buffers(b: &Body, cx: &dyn OwnCx) -> Vec<u8> {
    let n = b.len();
    let locals = b.local_ty.len();
    let mut level = vec![0; locals + n];
    if !b.tags.contains(&Tag::NewList) && !b.tags.contains(&Tag::NewMap) {
        return level;
    }
    for (l, flags) in b.local_flags.iter().enumerate() {
        // An address taken sets `CAPTURED` too: a capture is judged by
        // the captures below, an address by its `Ref`s.
        level[l] = OWNED * u8::from(flags & local_flags::PARAM == 0);
    }
    for sub in 1..b.sub_params.len() {
        for &x in b.sub_param_locals(sub) {
            if let Some(o) = level.get_mut(x as usize) {
                *o = 0;
            }
        }
    }
    for &c in &b.cap_local {
        if let Some(o) = level.get_mut(c.idx()) {
            *o = 0;
        }
    }
    let mut stored = vec![false; locals];
    // Per instruction: the local or value (`locals + v`) whose buffer it
    // is all of without moving it, or `NONE`.
    let mut read_of = vec![NONE; n];
    // Per instruction: the local whose whole reference it is, or `NONE`.
    let mut ref_of = vec![NONE; n];
    // (local, local it moves all of out of): no fresher than that one.
    let mut moved_from = Vec::new();
    for i in 0..n {
        level[locals + i] = new_level(b, i);
        if level[locals + i] > 0 {
            read_of[i] = u32_of(locals + i);
        }
        let p = b.view(b.data[i][0]);
        let Some(l) = (match b.tags[i] {
            Tag::Read | Tag::Store | Tag::Ref => p.local(),
            _ => None,
        }) else {
            continue;
        };
        let li = l as usize;
        match b.tags[i] {
            Tag::Store if p.whole() => {
                stored[li] = true;
                let mut v = b.data[i][1] as usize;
                if v < n && b.tags[v] == Tag::Scope {
                    v = b.wrapper_value(v).map_or(v, |x| x as usize);
                }
                if let Some(m) = (v < n && b.tags[v] == Tag::Read)
                    .then(|| b.view(b.data[v][0]))
                    .filter(|q| q.whole() && b.data[v][1] == ReadMode::Move as u32)
                    .and_then(PlaceView::local)
                {
                    moved_from.push((l, m));
                    continue;
                }
                let inst = Ref(b.data[i][1]).as_inst().is_some() && v < n;
                level[li] = level[li].min(if inst { new_level(b, v) } else { 0 });
            }
            Tag::Ref if p.whole() => ref_of[i] = l,
            Tag::Ref => level[li] = 0,
            Tag::Read if p.whole() => {
                if b.data[i][1] == ReadMode::Copy as u32 {
                    level[li] = 0;
                } else if b.data[i][1] == ReadMode::Move as u32 {
                    // The value holds the local's buffer, as a store
                    // moving it into another local does.
                    level[locals + i] = OWNED;
                    read_of[i] = u32_of(locals + i);
                    moved_from.push((u32_of(locals + i), l));
                } else {
                    read_of[i] = l;
                }
            }
            _ => {}
        }
    }
    let mut ops = Vec::new();
    for i in 0..n {
        // A whole reference to a local, read whole or coerced to its own
        // type, is that reference again; one ended (its `Drop`, which the
        // last pass makes a `LoanEnd`) is used up.
        let again = match b.tags[i] {
            Tag::Read | Tag::LoanEnd | Tag::Drop => {
                let q = b.view(b.data[i][0]);
                match q.root {
                    Root::Value(v) if q.whole() => Some(v as usize),
                    _ => None,
                }
            }
            Tag::Coerce => Ref(b.data[i][0]).as_inst().map(|x| x.0 as usize),
            _ => None,
        };
        if let Some(v) = again.filter(|&v| v < n && ref_of[v] != NONE) {
            if b.ty[v] == b.ty[i] {
                ref_of[i] = ref_of[v];
                continue;
            }
            if matches!(b.tags[i], Tag::LoanEnd | Tag::Drop) {
                continue;
            }
        }
        // A count of all of it: a second owner, or one less.
        if let (Tag::Retain | Tag::Release, Some(&o)) =
            (b.tags[i], read_of.get(b.data[i][0] as usize))
            && o != NONE
        {
            level[o as usize] = 0;
        }
        operands(b, i, &mut ops);
        for op in &ops {
            let v = op.value as usize;
            if v < n && ref_of[v] != NONE {
                let kept = b.tags[i] == Tag::Call
                    && b.call_args(i).first() == Some(&op.value)
                    && b.callee(i).is_some_and(|c| cx.keeps_unique(&c));
                if !kept {
                    level[ref_of[v] as usize] = 0;
                }
                continue;
            }
            if v >= n || read_of[v] == NONE {
                continue;
            }
            let lends = match b.tags[i] {
                Tag::Intrinsic => {
                    op.role == Role::Lend
                        && matches!(
                            IntrinsicOp::from_u32(b.data[i][0]),
                            Some(
                                IntrinsicOp::ListLen
                                    | IntrinsicOp::ListPush
                                    | IntrinsicOp::ListFill
                                    | IntrinsicOp::ListReserve
                                    | IntrinsicOp::MapLen
                                    | IntrinsicOp::MapGet
                                    | IntrinsicOp::MapRemove
                                    | IntrinsicOp::MapSet
                                    | IntrinsicOp::MapSlots
                                    | IntrinsicOp::MapSlotNext
                                    | IntrinsicOp::MapEntry
                                    | IntrinsicOp::MapSlotEntry
                                    | IntrinsicOp::MapSlotEntryMut
                            )
                        )
                }
                Tag::Prim | Tag::Drop => true,
                tag => op.role == Role::Lend && matches!(tag, Tag::Read | Tag::Store),
            };
            if !lends {
                level[read_of[v] as usize] = 0;
            }
        }
        // A read or store rooted at such a read's value reaches an element
        // or a field of it; one of all of it (`Read copy [%h]`) copies
        // the header, and a reference into it may outlive the read.
        if matches!(
            b.tags[i],
            Tag::Read | Tag::Store | Tag::Ref | Tag::IsUnique | Tag::Drop
        ) {
            let p = b.view(b.data[i][0]);
            // Any other place through a whole reference reaches the list.
            if let Root::Value(v) = p.root
                && ref_of.get(v as usize).is_some_and(|&l| l != NONE)
            {
                level[ref_of[v as usize] as usize] = 0;
            }
            if let Root::Value(v) = p.root
                && (v as usize) < n
                && read_of[v as usize] != NONE
                && (matches!(b.tags[i], Tag::Ref | Tag::IsUnique)
                    || (p.whole() && b.tags[i] != Tag::Drop))
            {
                level[read_of[v as usize] as usize] = 0;
            }
        }
    }
    for (o, s) in level.iter_mut().zip(&stored) {
        *o *= u8::from(*s);
    }
    // A local or value a move fills is no fresher than its source: each
    // lowered local lowers its dependents, O(L + D log D).
    moved_from.sort_stable_by_key(|&(_, m)| m);
    let mut stack: Vec<u32> = (0..locals)
        .filter(|&l| level[l] < OWNED)
        .map(u32_of)
        .collect();
    while let Some(m) = stack.pop() {
        let at = moved_from.partition_point(|&(_, x)| x < m);
        for &(l, _) in moved_from[at..].iter().take_while(|&&(_, x)| x == m) {
            if level[m as usize] < level[l as usize] {
                level[l as usize] = level[m as usize];
                stack.push(l);
            }
        }
    }
    level
}

/// Marks `drop_word::FRESH` each `Drop` of all of an [`OWNED`] buffer
/// that holds it on every path reaching the drop, so it frees with no null
/// test. A drop at a join that a path reaches with the place empty (moved
/// on one arm or one operand of `&&` and `||`, dropped, or never stored)
/// keeps the tested release, which reads the zero a move leaves (#2517).
/// This is rustc's `ElaborateDrops` split over `MaybeUninitializedPlaces`:
/// a static drop where the place is surely held, a conditional one
/// elsewhere, the null test being hd's drop flag. Known-null's forward
/// walk per sub-body, one bit per buffer such a drop names: O(N × W) per
/// round for N instructions and W words of bits, a loop running to its
/// fixed point as there, the bits only growing; nothing without such a
/// drop.
pub(crate) fn mark_fresh_drops(b: &mut Body, cx: &dyn OwnCx, topo: &Topology) {
    let fresh = fresh_buffers(b, cx);
    let n = b.len();
    let drops: Vec<usize> = (0..n)
        .filter(|&i| b.tags[i] == Tag::Drop && fresh_level(b, &fresh, b.data[i][0]) == OWNED)
        .collect();
    if drops.is_empty() {
        return;
    }
    let locals = b.local_ty.len();
    let mut walk = MaybeEmpty {
        locals,
        bit: vec![NONE; locals + n],
        unsure: vec![false; n],
    };
    let mut bits = 0;
    for &i in &drops {
        let k = walk.key(b.view(b.data[i][0]).root);
        if walk.bit[k] == NONE {
            walk.bit[k] = bits;
            bits += 1;
        }
    }
    let mut s = Flow::default();
    s.arena.words = (bits as usize).div_ceil(64);
    for &root in &b.sub_root {
        // A local holds nothing before its first store; a value nothing
        // before it is made.
        let st = s.arena.alloc(None);
        s.arena.row_mut(st).fill(!0);
        forward(b, topo, &mut s, &mut walk, root, st);
        s.arena.free(st);
    }
    for i in drops {
        if !walk.unsure[i] {
            b.data[i][1] |= crate::ir::drop_word::FRESH;
        }
    }
}

/// [`mark_fresh_drops`]' walk: per buffer, whether a path reaches the
/// point with its place empty; per `Drop`, whether one reached it so.
struct MaybeEmpty {
    locals: usize,
    /// Per local, then per value: its bit, or `NONE`.
    bit: Vec<u32>,
    unsure: Vec<bool>,
}

impl MaybeEmpty {
    fn key(&self, root: Root) -> usize {
        match root {
            Root::Local(l) => l as usize,
            Root::Value(v) => self.locals + v as usize,
            _ => usize::MAX,
        }
    }

    fn bit_of(&self, root: Root) -> u32 {
        self.bit.get(self.key(root)).copied().unwrap_or(NONE)
    }
}

impl Forward for MaybeEmpty {
    const SUITES: Suites = Suites::FromEnd { union: true };
    const ALL_ROUNDS: bool = true;

    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, st: usize) {
        let i = x as usize;
        let tag = b.tags[i];
        if matches!(
            tag,
            Tag::Read | Tag::Store | Tag::Ref | Tag::Drop | Tag::LoanEnd
        ) {
            let p = b.view(b.data[i][0]);
            let bit = self.bit_of(p.root);
            if bit != NONE {
                if tag == Tag::Drop && s.get(st, bit) {
                    self.unsure[i] = true;
                }
                let empties = match tag {
                    Tag::Read => b.data[i][1] == ReadMode::Move as u32,
                    Tag::Ref => b.data[i][1] & ref_word::TAKES != 0,
                    Tag::Store => {
                        if p.whole() {
                            s.set(st, bit, false);
                        }
                        false
                    }
                    _ => true,
                };
                if empties {
                    s.set(st, bit, true);
                }
            }
        }
        self.leave(b, x, s, st);
    }

    fn enter(&mut self, _: &Body, _: u32, _: &mut BitArena, _: usize) {}

    /// `x`'s value is made: a new buffer, or one a move took.
    fn leave(&mut self, _: &Body, x: u32, s: &mut BitArena, st: usize) {
        let bit = self.bit_of(Root::Value(x));
        if bit != NONE {
            s.set(st, bit, false);
        }
    }
}

/// Whether a kept value of `ty` may share a buffer or reach a place: it
/// is counted, holds a list or a map, or holds a reference.
fn shares(cx: &dyn OwnCx, ty: Ty) -> bool {
    cx.counted(ty) || cx.holds_coll(ty) || cx.holds_ref(ty)
}

/// The per-local facts and the uses of every value.
fn facts(b: &Body, cx: &dyn OwnCx, t: &mut Tables) {
    let n = b.len();
    let locals = b.local_ty.len();
    fill(&mut t.addressed, locals, false);
    fill(&mut t.captured, locals, false);
    fill(&mut t.held, locals, false);
    t.refs.clear();
    fill(&mut t.param, locals, false);
    fill(&mut t.fresh, locals, true);
    fill(&mut t.escapes, locals, false);
    fill(&mut t.reaches, locals, false);
    t.kept_places.clear();
    t.kept_steps.clear();
    fill(&mut t.stores, locals, 0);
    t.moves.clear();
    for (l, flags) in b.local_flags.iter().enumerate() {
        t.param[l] = flags & local_flags::PARAM != 0;
    }
    for sub in 0..b.sub_params.len() {
        for &local in b.sub_param_locals(sub) {
            if let Some(x) = t.param.get_mut(local as usize) {
                *x = true;
            }
        }
    }
    for l in &b.cap_local {
        t.captured[l.idx()] = true;
    }
    // The uses of each value, in compressed rows, and each value's last
    // user (0 for none): the last of its row.
    let dead = &t.pending.dead;
    let keep = |i: usize, op: &Operand| (!dead[i]).then_some(op.role);
    super::use_rows(
        b,
        &mut t.ops,
        keep,
        Role::Lend,
        (&mut t.use_start, &mut t.use_at),
    );
    fill(&mut t.last_use, n, 0);
    for v in 0..n {
        t.last_use[v] = t.uses(u32_of(v)).last().map_or(0, |&(u, _)| u);
    }
    // Per local: references, fresh stores, reads that keep the value, and
    // borrows of its own place.
    t.borrows.clear();
    let (mut steps, mut raw) = (std::mem::take(&mut t.steps), std::mem::take(&mut t.raw));
    for i in 0..n {
        if t.pending.dead[i] {
            continue;
        }
        let [a, w] = b.data[i];
        match b.tags[i] {
            Tag::Ref => {
                if let Some(l) = b.local_in_place(a) {
                    t.addressed[l.idx()] = true;
                    t.refs.push((u32_of(l.idx()), u32_of(i)));
                    if !spent_ref(w)
                        || t.uses(u32_of(i))
                            .iter()
                            .any(|&(u, role)| holds_use(b, cx, u, role))
                    {
                        t.held[l.idx()] = true;
                    }
                }
            }
            Tag::Store => {
                let p = b.view(a);
                if let Some(l) = p.local().filter(|_| p.whole()) {
                    t.stores[l as usize] += 1;
                    // Through coercions that keep the value.
                    let mut v = w;
                    while Ref(v).as_inst().is_some() && b.same_value_coercion(v as usize) {
                        v = b.data[v as usize][0];
                    }
                    // A copy read is one more count of the buffer, which a
                    // change elsewhere copies first. A borrow read makes
                    // the local a binding local (`borrow.rs`): its place
                    // changes nowhere while the local lives, the loop
                    // included.
                    let fresh = Ref(v).as_inst().is_none_or(|_| {
                        matches!(
                            b.tags.get(v as usize),
                            Some(
                                Tag::Call
                                    | Tag::CallValue
                                    | Tag::DefaultCall
                                    | Tag::NewList
                                    | Tag::NewMap
                            )
                        ) || (b.tags.get(v as usize) == Some(&Tag::Read)
                            && matches!(
                                b.data[v as usize][1],
                                m if m == ReadMode::Copy as u32 || m == ReadMode::Borrow as u32
                            ))
                    });
                    // A move out of another local is fresh when that
                    // local's own value is, settled below.
                    let moved = Ref(v)
                        .as_inst()
                        .filter(|_| b.data[v as usize][1] == ReadMode::Move as u32)
                        .and_then(|_| b.local_read(v as usize));
                    match moved {
                        Some(k) if !fresh => t.moves.push((l, u32_of(k.idx()))),
                        _ => t.fresh[l as usize] &= fresh,
                    }
                }
            }
            Tag::Read if w != ReadMode::Move as u32 => {
                let (l, _) = resolve(b, a, &mut steps, &mut raw);
                if l == NONE || steps.contains(&ELEM) {
                    continue;
                }
                // A kept value with no count, collection or reference
                // (a `usize` field) neither shares a buffer nor reaches
                // the local's storage: it lets nothing escape.
                if t.uses(u32_of(i)).iter().any(|&(u, role)| keeps(b, u, role))
                    && shares(cx, b.ty[i])
                {
                    t.escapes[l as usize] = true;
                    // Past a second dereference the place may be any
                    // place of the local again.
                    if cx.holds_ref(b.ty[i]) || steps.iter().skip(1).any(|&s| s == DEREF) {
                        t.reaches[l as usize] = true;
                    } else {
                        let start = u32_of(t.kept_steps.len());
                        t.kept_steps.extend_from_slice(&steps);
                        t.kept_places.push((l, start, u32_of(steps.len())));
                    }
                }
                if w == ReadMode::Borrow as u32 {
                    t.borrows.push((l, u32_of(i)));
                }
            }
            _ => {}
        }
    }
    t.steps = steps;
    t.raw = raw;
    t.refs.sort_stable();
    t.borrows.sort_stable();
    // The capture flags also mark a local a reference was taken of (the
    // checker's former closure form of references); `cap_local` lists the
    // closures' captures. Without a `Ref` here, keep the flags' word.
    for (l, flags) in b.local_flags.iter().enumerate() {
        if flags & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED) != 0 && !t.addressed[l]
        {
            t.captured[l] = true;
        }
    }
    // A local moved from another is fresh when that one is fresh and no
    // reference, capture or kept read reaches its value: the move hands
    // over the only holder. Down to the greatest fixed point.
    let mut changed = true;
    while changed {
        changed = false;
        for &(l, k) in &t.moves {
            let (l, k) = (l as usize, k as usize);
            if t.fresh[l] && !(t.fresh[k] && !t.addressed[k] && !t.captured[k] && !t.escapes[k]) {
                t.fresh[l] = false;
                changed = true;
            }
        }
    }
}

/// Adds a candidate for the place resolved into `t.steps` at local `l`,
/// or marks the one there; returns its index.
fn candidate(t: &mut Tables, l: u32, hoist: bool) -> Option<usize> {
    let found = t.cands.iter().position(|c| {
        !c.lent_param
            && c.local == l
            && t.csteps[c.start as usize..(c.start + c.len) as usize] == t.steps[..]
    });
    if let Some(k) = found {
        t.cands[k].hoist |= hoist;
        return Some(k);
    }
    if t.cands.len() == MAX {
        return None;
    }
    let start = u32_of(t.csteps.len());
    t.csteps.extend_from_slice(&t.steps);
    let external = !t.steps.is_empty() || t.param[l as usize] || !t.fresh[l as usize];
    let c = Cand {
        local: l,
        start,
        len: u32_of(t.steps.len()),
        hoist,
        external,
        ok: true,
        ..Cand::default()
    };
    t.cands.push(c);
    let k = t.cands.len() - 1;
    // A whole local no reference, capture or kept read reaches keeps its
    // list's length across calls that may write: a caller lends a by-value
    // parameter, and a binding local borrows, only where no call may change
    // the source, and else they copy it; a counted holder's buffer changes
    // in place only through itself. Its twin, right after it, checks it as
    // a private local.
    let li = l as usize;
    if external
        && t.steps.is_empty()
        && !(t.captured[li] || t.addressed[li] || t.escapes[li])
        && k + 1 < MAX
    {
        t.cands.push(Cand {
            external: false,
            lent_param: true,
            ..c
        });
    }
    Some(k)
}

/// The place an `IsUnique`, an element access or a `ListLen` makes a
/// candidate of: the header its place or operand reads, resolved, when it
/// has the hoistable form at a usable local and its type is a counted
/// collection's in every instance. Into `t.steps`; its local.
fn header_place(b: &Body, cx: &dyn OwnCx, t: &mut Tables, header: u32) -> Option<u32> {
    let (ty, word) = match Ref(header).as_inst() {
        Some(h) if b.tags[h.0 as usize] == Tag::Read => {
            (b.ty[h.0 as usize], b.data[h.0 as usize][0])
        }
        _ => return None,
    };
    if !cx.counted(ty) || b.data[header as usize][1] == ReadMode::Move as u32 {
        return None;
    }
    let (l, _) = resolve(b, word, &mut t.steps, &mut t.raw);
    if l == NONE || !hoistable(&t.steps) {
        return None;
    }
    if t.reached_in_loop(l) || t.captured[l as usize] || t.kept_through(l) {
        return None;
    }
    Some(l)
}

/// The list place a place rooted at a local names, as [`header_place`]
/// checks a header read's (the places the checker roots at their local,
/// `crate::ir::root_places`): with `elem`, the list whose element the
/// place's first element step reads (`[*$0 [%i] .x]` reads one of
/// `[*$0]`); without, all of the place (an `IsUnique`'s). Into `t.steps`;
/// its local.
fn rooted_place(b: &Body, t: &mut Tables, word: u32, elem: bool) -> Option<u32> {
    let p = b.view(word);
    let l = p.local()?;
    let to = if elem {
        (p.from..p.to).find(|&x| b.extra[x as usize] & place::PROJ_KIND == place::PROJ_ELEM)?
    } else {
        p.to
    };
    t.steps.clear();
    if (PlaceView { to, ..p }).push_steps(b, &mut t.steps).1 {
        return None;
    }
    if !hoistable(&t.steps) {
        return None;
    }
    if t.reached_in_loop(l) || t.captured[l as usize] || t.kept_through(l) {
        return None;
    }
    Some(l)
}

/// The header value an `IsUnique` at `word` reads: a bare local's place
/// is its own header (none here: the forms come from reads), a value's is
/// the value.
fn unique_header(b: &Body, word: u32) -> Option<u32> {
    let p = b.view(word);
    p.value().filter(|_| p.whole())
}

/// Whether an instruction can exit past its end. Structured targets form an
/// ancestor chain; the largest target is outermost in postorder. Zero means
/// no exit, target + 1 names a label, and NONE means a return (or missing label).
/// Joining summaries and passing them to each parent once costs O(N) time and
/// space, independent of jump count and nesting depth. Sub-body roots stop it.
fn leaves(b: &Body, topo: &Topology) -> Vec<bool> {
    leaves_counted(b, topo, &mut || {})
}

fn leaves_counted(b: &Body, topo: &Topology, visit: &mut impl FnMut()) -> Vec<bool> {
    let mut out = vec![false; b.len()];
    let mut exit = vec![0; b.len()];
    for i in 0..b.len() {
        visit();
        let target = match b.tags[i] {
            Tag::Break | Tag::Continue => b
                .label_inst
                .get(b.data[i][0] as usize)
                .filter(|&&target| target != NONE)
                .map_or(NONE, |&target| target + 1),
            Tag::Return => NONE,
            _ => 0,
        };
        exit[i] = exit[i].max(target);
        let target = exit[i];
        if target == 0 || (target != NONE && (topo.first[i]..=u32_of(i)).contains(&(target - 1))) {
            continue;
        }
        out[i] = true;
        if topo.is_root[i] {
            continue;
        }
        let parent = if topo.owner[i] == NONE {
            topo.blk[i]
        } else {
            topo.owner[i]
        };
        if parent != NONE {
            exit[parent as usize] = exit[parent as usize].max(target);
        }
    }
    out
}

/// Loop `l`'s iteration block, and whether its hoist could make a check
/// there eager (rule 1): the entry test's prefix is pure, or there is no
/// entry test.
fn iteration(b: &Body, topo: &Topology, cx: &dyn OwnCx, l: u32) -> (u32, bool) {
    match entry_test(b, topo, l) {
        Some(e) => {
            let mut budget = b.len();
            let pure = loop_statements(b, l)
                .take(e.prefix)
                .all(|x| pure(b, cx, x, &mut budget));
            (e.iteration, pure)
        }
        None => (b.data[l as usize][0], true),
    }
}

fn hoist_loop(
    b: &mut Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    edits: &mut splice::Tables,
    l: u32,
) {
    let lo = topo.first[l as usize];
    t.span = (lo, l);
    t.cands.clear();
    t.csteps.clear();
    t.hits.clear();
    t.inner_eager.clear();
    // Rule 1: the `IsUnique`s of the iteration block, behind a pure
    // prefix; a loop with no entry test runs its body block whenever it
    // is entered. Each block also carries whether its innermost loop
    // reaches it on every iteration before any exit, by the rule that
    // loop's own hoist applies, and that loop.
    let mut blocks = match iteration(b, topo, cx, l) {
        (blk, true) => vec![(blk, true, true, l)],
        (_, false) => Vec::new(),
    };
    while let Some((blk, mut eager, mut inner, m)) = blocks.pop() {
        for k in 0..b.record(b.data[blk as usize][0]).len() {
            let x = b.record(b.data[blk as usize][0])[k];
            let i = x as usize;
            if (b.tags[i] == Tag::Block && topo.owner[i] != NONE) || t.pending.dead[i] {
                continue;
            }
            if b.tags[i] == Tag::Loop {
                let (body, pure) = iteration(b, topo, cx, x);
                blocks.push((body, eager, pure, x));
            } else if b.tags[i] == Tag::Match {
                if let Some(arm) = unconditional_arm(b, i) {
                    blocks.push((arm, eager, inner, m));
                }
            } else if b.tags[i] == Tag::Scope {
                // A scope runs its block whenever it is reached: an
                // inlined call's copy, whose early returns break only to
                // the copy's own root (`t.leaves` stays clear for them).
                blocks.push((b.data[i][0], eager, inner, m));
            } else if b.tags[i] == Tag::IsUnique && !t.gone[i] {
                let word = b.data[i][0];
                let local = match unique_header(b, word) {
                    Some(h) => header_place(b, cx, t, h),
                    None => rooted_place(b, t, word, false),
                };
                let hoist = !serves_shared_ref(b, t, blk, k);
                if let Some(local) = local
                    && let Some(c) = candidate(t, local, hoist)
                {
                    t.cands[c].eager |= eager && hoist;
                    if inner && hoist && m != l {
                        t.inner_eager.push((u32_of(c), m));
                    }
                }
            }
            eager &= !t.leaves[i];
            inner &= !t.leaves[i];
        }
    }
    t.inner_eager.sort_stable();
    // The stable list candidates: the headers element accesses and
    // `ListLen` read.
    for x in lo..l {
        let i = x as usize;
        if t.pending.dead[i] {
            continue;
        }
        let header = match b.tags[i] {
            Tag::Read | Tag::Store => match b.view(b.data[i][0]) {
                p if p.value().is_some() => p
                    .value()
                    .filter(|_| matches!(p.first(b), Some(Proj::Elem(_)))),
                // An element of a list a place rooted at a local names.
                p if p.local().is_some() => {
                    if let Some(local) = rooted_place(b, t, b.data[i][0], true) {
                        candidate(t, local, false);
                    }
                    None
                }
                _ => None,
            },
            Tag::Intrinsic if IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::ListLen) => {
                b.record(b.data[i][1]).first().copied()
            }
            _ => None,
        };
        if let Some(h) = header
            && let Some(local) = header_place(b, cx, t, h)
        {
            candidate(t, local, false);
        }
    }
    if t.cands.is_empty() {
        return;
    }
    // No `borrow` of a candidate's place lives across the loop's entry,
    // where its `IsUnique` will stand.
    for k in 0..t.cands.len() {
        let c = t.cands[k];
        let from = t.borrows.partition_point(|&(x, _)| x < c.local);
        for &(x, r) in &t.borrows[from..] {
            if x != c.local {
                break;
            }
            if r < lo && t.last_use[r as usize] >= lo {
                t.cands[k].ok = false;
            }
        }
    }
    elem_locals(b, t, lo, l);
    // Rules 2 and 3 over the loop's instructions.
    for x in lo..l {
        let i = x as usize;
        if t.pending.dead[i] {
            continue;
        }
        check(b, cx, t, x, l, 0..t.cands.len());
    }
    let at = (topo.blk[l as usize], topo.pos[l as usize]);
    let mut rowed = false;
    for k in 0..t.cands.len() {
        let c = t.cands[k];
        // The list keeps its length through the loop, whatever its buffer
        // does: what the counter proofs ask of a region ([`regions`]). A
        // parameter's twin rows only where the parameter has no row.
        let length = c.ok && c.used && !c.pushes && (!c.relied || c.hoist && is_exclusive(b));
        // Where the local rowed, its region takes the twin's externality:
        // the twin exists only for a local no reference, capture or kept
        // read reaches, so only the local's own changes close it (#2190).
        if c.lent_param && rowed {
            if let Some(r) = t.rkeys.last_mut() {
                r.external = false;
            }
            rowed = false;
            continue;
        }
        let (word, stable) = 'hoist: {
            if !c.ok || (c.lent && !c.hoist) || c.lent_param {
                break 'hoist (None, false);
            }
            // The emitter checks a write through a counted pointer at the
            // original IsUnique. A loan can start after the preheader, even
            // through another root. A local reference bound inside the body
            // can also carry a counted pointer (for example after inlining).
            let local = c.local as usize;
            if c.hoist
                && t.cand_steps(&c).first() == Some(&DEREF)
                && (!t.param[local]
                    || t.stores[local] != 0
                    || !cx.plain_reference(b.local_ty[local]))
            {
                break 'hoist (None, false);
            }
            if c.relied {
                if !c.hoist {
                    break 'hoist (None, false);
                }
                t.relies |= 1 << t.excl[c.local as usize];
                if !is_exclusive(b) {
                    break 'hoist (None, false);
                }
            }
            // A deferred decision whose checks all stand in inner loops
            // that each check on every iteration before any exit would
            // test its flag on each of their iterations and keep their
            // buffer out of locals. Each such inner loop hoists its own
            // check eagerly instead, once per entry, as LLVM's LICM hoists
            // to the innermost preheader a guard allows. An inner loop
            // that would defer too keeps the flag tests and adds a check
            // per entry, so the outer loop keeps the decision then.
            // cost: one pass over the loop's hits per candidate, as the
            // edits below make, with a binary search each.
            if c.hoist
                && !c.eager
                && (t.hits.iter())
                    .filter(|&&(kk, _)| kk as usize == k)
                    .all(|&(_, x)| {
                        let m = topo.loop_of[x as usize];
                        m != l && t.inner_eager.binary_search(&(u32_of(k), m)).is_ok()
                    })
            {
                break 'hoist (None, false);
            }
            let stable = c.used && !c.pushes && ((c.hoist && c.eager) || !c.unique);
            if !c.hoist && !stable {
                break 'hoist (None, false);
            }
            let word = place_word(b, t, &c);
            if c.hoist {
                // Inserted after [`carry`], which may carry it.
                let hits = u32_of(t.whits.len());
                t.whits.extend(
                    (t.hits.iter())
                        .filter(|&&(kk, _)| kk as usize == k)
                        .map(|&(_, x)| x),
                );
                let start = u32_of(t.wsteps.len());
                t.wsteps
                    .extend_from_slice(&t.csteps[c.start as usize..(c.start + c.len) as usize]);
                t.waits.push(Wait {
                    l,
                    at,
                    word,
                    kind: if c.eager {
                        unique_word::HOISTED
                    } else if !c.pushes {
                        unique_word::DEFERRED_CACHE
                    } else {
                        unique_word::DEFERRED_INIT
                    },
                    local: c.local,
                    steps: (start, c.len),
                    hits: (hits, u32_of(t.whits.len()) - hits),
                });
                for h in 0..t.hits.len() {
                    let (kk, x) = t.hits[h];
                    if kk as usize != k {
                        continue;
                    }
                    t.gone[x as usize] = true;
                    if c.eager {
                        edits.remove(x);
                    } else {
                        // All covered writes share the loop's deferred
                        // decision. A repeat keeps following the check
                        // before it in its block, which stays.
                        let repeat = b.data[x as usize][1] == unique_word::REPEAT;
                        b.data[x as usize] = [
                            word,
                            if repeat {
                                unique_word::REPEAT
                            } else {
                                unique_word::DEFERRED
                            },
                        ];
                    }
                }
            }
            (Some(word), stable)
        };
        rowed = stable || length;
        if rowed {
            let word = word.unwrap_or_else(|| place_word(b, t, &c));
            b.stable_lists
                .push([l, word, NONE, NONE, u32::from(stable)]);
            let start = u32_of(t.rsteps.len());
            t.rsteps
                .extend_from_slice(&t.csteps[c.start as usize..(c.start + c.len) as usize]);
            t.rkeys.push(Cand {
                start,
                ok: true,
                ..c
            });
        }
    }
}

/// A change the region sweep finds ([`regions`]): of every place (a
/// suspension point), of every external place but those of one local, or
/// of one stable place.
#[derive(Clone, Copy)]
enum Kill {
    All,
    External(u32),
    Place(u32),
}

/// The latest positions of `Kill::External` events, kept for two distinct
/// locals, so the latest that changes a place of any one local is O(1).
#[derive(Clone, Copy)]
struct ExternalKills([(u32, u32); 2]);

impl ExternalKills {
    const EMPTY: ExternalKills = ExternalKills([(NONE, NONE); 2]);

    fn add(&mut self, at: u32, local: u32) {
        if self.0[0].1 != local {
            self.0[1] = self.0[0];
        }
        self.0[0] = (at, local);
    }

    /// The latest event that changes a place of `local`.
    fn except(&self, local: u32) -> u32 {
        let [(p1, l1), (p2, _)] = self.0;
        if l1 == local { p2 } else { p1 }
    }
}

/// Fills each stable row's region (`Body::stable_lists`, its third and
/// fourth words): the last instruction before its loop and the first one
/// after it that may change its list (`NONE`: none), so a length read or
/// an access `a` before the loop, and the statement `s` that holds the
/// loop in `a`'s block, keep the list's length from `a` through `s` when
/// the third word is below `a` and the fourth above `s`.
///
/// What may change a place is what `check` refuses in a loop, asked over
/// the whole body once with every distinct stable place as a candidate:
/// per instruction, the places of the local it names, and one external
/// candidate at no local, which stands for every other local's external
/// places. A local reference changes its local's places from itself to
/// its last use. Then one forward and one backward sweep meet each row at
/// its loop. Followed: Go's prove pass, which asks a bound's memory state
/// at the loop rather than walking each path; this is its per-place last
/// clobber, as LLVM's `MemorySSA` caches it. Cost: O(instructions + the
/// distinct stable places of each instruction's local + rows log rows),
/// one pass over the body however many loops share a length read.
fn regions(b: &mut Body, cx: &dyn OwnCx, topo: &Topology, t: &mut Tables) {
    let rows = b.stable_lists.len();
    if rows == 0 {
        return;
    }
    // The distinct places, sorted by local and steps.
    let mut order: Vec<u32> = (0..u32_of(rows)).collect();
    {
        let (keys, steps) = (&t.rkeys, &t.rsteps);
        let key = |r: u32| {
            let c = &keys[r as usize];
            (
                c.local,
                &steps[c.start as usize..(c.start + c.len) as usize],
                c.external,
            )
        };
        order.sort_stable_by(|&x, &y| key(x).cmp(&key(y)));
    }
    t.cands.clear();
    t.csteps.clear();
    t.elems.clear();
    let mut place = vec![0u32; rows];
    for &r in &order {
        let c = t.rkeys[r as usize];
        let steps = &t.rsteps[c.start as usize..(c.start + c.len) as usize];
        let same = t.cands.last().is_some_and(|d| {
            d.local == c.local
                && d.external == c.external
                && t.csteps[d.start as usize..(d.start + d.len) as usize] == *steps
        });
        if !same {
            let start = u32_of(t.csteps.len());
            t.csteps.extend_from_slice(steps);
            t.cands.push(Cand {
                local: c.local,
                start,
                len: c.len,
                external: c.external,
                ok: true,
                ..Cand::default()
            });
        }
        place[r as usize] = u32_of(t.cands.len() - 1);
    }
    let other = t.cands.len();
    t.cands.push(Cand {
        local: u32_of(b.local_ty.len()),
        start: u32_of(t.csteps.len()),
        external: true,
        ok: true,
        ..Cand::default()
    });
    let of_local = |t: &Tables, l: u32| {
        let from = t.cands[..other].partition_point(|c| c.local < l);
        from..from + t.cands[from..other].partition_point(|c| c.local == l)
    };
    let mut kills: Vec<(u32, Kill)> = Vec::new();
    let mut ends: Vec<(u32, u32)> = Vec::new();
    let (mut steps, mut raw) = (Vec::new(), Vec::new());
    for x in 0..b.len() {
        if t.pending.dead[x] {
            continue;
        }
        let xi = u32_of(x);
        let (tag, [a, w]) = (b.tags[x], b.data[x]);
        if tag.is_await() {
            kills.push((xi, Kill::All));
            continue;
        }
        let local = match tag {
            Tag::Read | Tag::Store | Tag::Drop | Tag::Ref | Tag::IsUnique => {
                resolve(b, a, &mut steps, &mut raw).0
            }
            Tag::Intrinsic => match Ref(b.record(w).first().copied().unwrap_or(NONE)).as_inst() {
                Some(h) if b.tags[h.0 as usize] == Tag::Read => {
                    resolve(b, b.data[h.0 as usize][0], &mut steps, &mut raw).0
                }
                _ => NONE,
            },
            _ => NONE,
        };
        let mine = of_local(t, local);
        check(b, cx, t, xi, NONE, mine.clone());
        check(b, cx, t, xi, NONE, other..other + 1);
        for k in mine.chain(other..=other) {
            let c = &mut t.cands[k];
            if !c.ok || c.pushes || c.relied {
                kills.push((
                    xi,
                    if k == other {
                        Kill::External(local)
                    } else {
                        Kill::Place(u32_of(k))
                    },
                ));
            }
            (c.ok, c.pushes, c.relied) = (true, false, false);
        }
        t.hits.clear();
        // A local reference reaches every place of its local until its
        // last use.
        if tag == Tag::Ref
            && let Some(l) = b.local_in_place(a)
        {
            for k in of_local(t, u32_of(l.idx())) {
                kills.push((xi, Kill::Place(u32_of(k))));
                ends.push((t.last_use[x].max(xi), u32_of(k)));
            }
        }
    }
    ends.sort_stable();
    let mut last = vec![NONE; other];
    let state = |last: &[u32], all: u32, ext: &ExternalKills, k: u32| {
        let c = &t.cands[k as usize];
        let ext = if c.external {
            ext.except(c.local)
        } else {
            NONE
        };
        [last[k as usize], all, ext]
    };
    // Forward: the last change before each row's loop.
    order.sort_stable_by_key(|&r| topo.first[b.stable_lists[r as usize][0] as usize]);
    let (mut all, mut ext) = (NONE, ExternalKills::EMPTY);
    let (mut ki, mut ei) = (0, 0);
    for &r in &order {
        let lo = topo.first[b.stable_lists[r as usize][0] as usize];
        while ki < kills.len() && kills[ki].0 < lo {
            match kills[ki].1 {
                Kill::All => all = kills[ki].0,
                Kill::External(l) => ext.add(kills[ki].0, l),
                Kill::Place(k) => last[k as usize] = kills[ki].0,
            }
            ki += 1;
        }
        while ei < ends.len() && ends[ei].0 < lo {
            let (at, k) = ends[ei];
            last[k as usize] = last[k as usize].max(at);
            ei += 1;
        }
        let seen = state(&last, all, &ext, place[r as usize]);
        b.stable_lists[r as usize][2] = seen
            .into_iter()
            .filter(|&p| p != NONE)
            .max()
            .unwrap_or(NONE);
    }
    // Backward: the first change after it.
    fill(&mut last, other, NONE);
    order.sort_stable_by_key(|&r| std::cmp::Reverse(b.stable_lists[r as usize][0]));
    let (mut all, mut ext) = (NONE, ExternalKills::EMPTY);
    let mut ki = kills.len();
    for &r in &order {
        let l = b.stable_lists[r as usize][0];
        while ki > 0 && kills[ki - 1].0 > l {
            ki -= 1;
            match kills[ki].1 {
                Kill::All => all = kills[ki].0,
                Kill::External(lo) => ext.add(kills[ki].0, lo),
                Kill::Place(k) => last[k as usize] = kills[ki].0,
            }
        }
        let seen = state(&last, all, &ext, place[r as usize]);
        b.stable_lists[r as usize][3] = seen.into_iter().min().unwrap_or(NONE);
    }
}

/// A place record for candidate `c`.
fn place_word(b: &mut Body, t: &Tables, c: &Cand) -> u32 {
    let steps = t.cand_steps(c);
    if steps.is_empty() {
        return c.local | place::BARE_LOCAL;
    }
    let at = u32_of(b.extra.len());
    b.extra.push(2 + c.len);
    b.extra.extend([place::ROOT_LOCAL, c.local]);
    for &s in steps {
        b.extra.push(if s == DEREF {
            place::PROJ_DEREF
        } else {
            place::PROJ_FIELD | s
        });
    }
    at
}

/// Whether `Ref` `x` (data word `w`) of an element of a candidate is a
/// local `&mut` reference that loop `lp` uses up: an address in the
/// buffer the hoisted check made unique, which makes no second owner of
/// the header (call-scoped element references, model E). A shared one
/// stays: the backend's short loans skip the check that serves it.
fn elem_ref(t: &Tables, x: u32, w: u32, lp: u32) -> bool {
    let local_mut = ref_word::MUT | ref_word::LOCAL;
    x != NONE && w & local_mut == local_mut && t.last_use[x as usize] < lp
}

/// Whether `Ref` word `w` makes a plain shared local reference: one with
/// none of the marks that give it a count, a frame slot or a pin of its own.
pub(crate) fn lent_ref_word(w: u32) -> bool {
    let marks = ref_word::MUT | ref_word::TAKES | ref_word::FRAME | ref_word::PINS;
    w & ref_word::LOCAL != 0 && w & marks == 0
}

/// Whether `Ref` `x` (data word `w`) of an element of a candidate is a
/// shared local reference that loop `lp` uses up: an element reference
/// counts nothing, so it leaves the header's holders as they are.
fn lent_elem_ref(t: &Tables, x: u32, w: u32, lp: u32) -> bool {
    x != NONE && lent_ref_word(w) && t.last_use[x as usize] < lp
}

/// Whether the `IsUnique` at position `k` of block `blk` only serves a
/// shared reference: what insertion put right before it, the checks of the
/// lists on its path and the read it roots at, ends at a shared `Ref`.
fn serves_shared_ref(b: &Body, t: &Tables, blk: u32, k: usize) -> bool {
    for &x in &b.record(b.data[blk as usize][0])[k + 1..] {
        let i = x as usize;
        match b.tags[i] {
            Tag::Block => {}
            Tag::IsUnique => {}
            _ if t.pending.dead[i] => {}
            Tag::Read if b.data[i][1] == ReadMode::Borrow as u32 => {}
            Tag::Ref => return lent_ref_word(b.data[i][1]),
            _ => return false,
        }
    }
    false
}

/// Fills `t.elems` for the loop `lo..l`: the locals stored only inside
/// it, each store a local `&mut` reference to an element of one
/// candidate, or a read of all of one ([`elem_ref`]). A write through
/// such a local writes the candidate's buffer, below its place (rule 3).
fn elem_locals(b: &Body, t: &mut Tables, lo: u32, l: u32) {
    t.elems.clear();
    let mut steps = std::mem::take(&mut t.steps);
    let mut raw = std::mem::take(&mut t.raw);
    // (local, candidate, stores seen), until a store disagrees.
    let mut seen: Vec<(u32, u32, u32)> = Vec::new();
    for x in lo..l {
        let i = x as usize;
        if t.pending.dead[i] || b.tags[i] != Tag::Store {
            continue;
        }
        let p = b.view(b.data[i][0]);
        let Some(y) = p.local().filter(|_| p.whole()) else {
            continue;
        };
        let mut v = b.data[i][1];
        if Ref(v).as_inst().is_some() && b.tags[v as usize] == Tag::Read {
            let r = b.view(b.data[v as usize][0]);
            v = r.value().filter(|_| r.whole()).unwrap_or(NONE);
        }
        let cand = (v != NONE && Ref(v).as_inst().is_some() && b.tags[v as usize] == Tag::Ref)
            .then(|| {
                let (rl, _) = resolve(b, b.data[v as usize][0], &mut steps, &mut raw);
                t.cands.iter().position(|c| {
                    let cs = t.cand_steps(c);
                    rl == c.local
                        && steps.len() == cs.len() + 1
                        && prefix(cs, &steps)
                        && steps[cs.len()] == ELEM
                        && elem_ref(t, v, b.data[v as usize][1], l)
                })
            })
            .flatten()
            .map_or(NONE, u32_of);
        match seen.iter_mut().find(|e| e.0 == y) {
            Some(e) if e.1 == cand => e.2 += 1,
            Some(e) => e.1 = NONE,
            None => seen.push((y, cand, 1)),
        }
    }
    for (y, k, n) in seen {
        let yi = y as usize;
        if k != NONE
            && n == t.stores[yi]
            && !t.param[yi]
            && !t.addressed[yi]
            && !t.captured[yi]
            && !t.escapes[yi]
        {
            t.elems.push((y, k));
        }
    }
    t.steps = steps;
    t.raw = raw;
}

/// Checks instruction `x` of loop `lp` against every candidate (rules 2
/// and 3).
fn check(b: &Body, cx: &dyn OwnCx, t: &mut Tables, x: u32, lp: u32, ks: Range<usize>) {
    let (tag, [a, w]) = (b.tags[x as usize], b.data[x as usize]);
    if tag.is_await() {
        for c in &mut t.cands[ks] {
            c.ok = false;
        }
        return;
    }
    if writes(b, cx, x as usize) {
        for c in &mut t.cands[ks.clone()] {
            if c.external {
                if t.excl.get(c.local as usize).is_some_and(|&e| e != NONE)
                    && t.csteps.get(c.start as usize) == Some(&DEREF)
                {
                    c.relied = true;
                } else {
                    c.ok = false;
                }
            }
        }
    }
    let mut steps = std::mem::take(&mut t.steps);
    let mut raw = std::mem::take(&mut t.raw);
    match tag {
        Tag::Read | Tag::Store | Tag::Drop | Tag::Ref | Tag::IsUnique => {
            let (l, temp) = resolve(b, a, &mut steps, &mut raw);
            let memory = raw.iter().any(|&s| s == ELEM || s == DEREF);
            for k in ks {
                let c = t.cands[k];
                let apart = apart_param(t, &c, l, &steps);
                let mine = l == c.local;
                // Through an element reference local: into the buffer.
                let through = steps.first() == Some(&DEREF) && t.elems.contains(&(l, u32_of(k)));
                let (covers, below, next_elem) = {
                    let cs = t.cand_steps(&c);
                    (
                        mine && prefix(&steps, cs),
                        mine && steps.len() > cs.len() && prefix(cs, &steps),
                        steps.get(cs.len()) == Some(&ELEM),
                    )
                };
                let exact = covers && steps.len() == c.len as usize;
                let mine = mine || through;
                let ok = match tag {
                    Tag::Read if w == ReadMode::Move as u32 => temp || !covers,
                    // A read of the header, or of a place holding it, whose
                    // value a use keeps; for a place another reference or
                    // list may reach, such a copy of any collection through
                    // memory.
                    Tag::Read => {
                        !t.kept(b, x)
                            || (!covers
                                && (mine
                                    || apart
                                    || !c.external
                                    || !memory
                                    || !cx.holds_coll(b.ty[x as usize])))
                    }
                    Tag::Store | Tag::Drop => {
                        temp || (!covers && (mine || apart || !c.external || !memory))
                    }
                    Tag::Ref => {
                        let elem = below && next_elem;
                        let lent = elem && lent_elem_ref(t, x, w, lp);
                        t.cands[k].lent |= lent && !temp;
                        temp || !(covers || below) || lent || (elem && elem_ref(t, x, w, lp))
                    }
                    // A repeat has no run-time effect, but its verifier
                    // requires the earlier in-block check. Track it in the
                    // existing hit list so both go when this place hoists.
                    // An outer loop's removed eager check stays ignored.
                    // A deferred check can still replace the header here,
                    // so an inner loop cannot cache it on entry.
                    _ if t.gone[x as usize] => {
                        if exact && w == unique_word::REPEAT {
                            t.hits.push((u32_of(k), x));
                        }
                        if exact && w == unique_word::DEFERRED {
                            t.cands[k].unique = true;
                        }
                        true
                    }
                    _ => {
                        if exact {
                            t.hits.push((u32_of(k), x));
                            t.cands[k].unique = true;
                        }
                        mine || apart || !c.external
                    }
                };
                if !ok {
                    t.cands[k].ok = false;
                }
                if below && next_elem && matches!(tag, Tag::Read | Tag::Store) {
                    t.cands[k].used = true;
                }
            }
        }
        Tag::Intrinsic => {
            let op = IntrinsicOp::from_u32(a);
            let coll = b.record(w).first().copied().unwrap_or(NONE);
            let (l, _) = match Ref(coll).as_inst() {
                Some(h) if b.tags[h.0 as usize] == Tag::Read => {
                    resolve(b, b.data[h.0 as usize][0], &mut steps, &mut raw)
                }
                _ => {
                    steps.clear();
                    (NONE, false)
                }
            };
            for k in ks {
                let apart = apart_param(t, &t.cands[k], l, &steps);
                let c = &mut t.cands[k];
                let cs = &t.csteps[c.start as usize..(c.start + c.len) as usize];
                let mine = l == c.local && prefix(cs, &steps);
                let exact = mine && steps.len() == cs.len();
                if exact && changes_header(op) {
                    c.pushes = true;
                }
                if exact && op == Some(IntrinsicOp::ListLen) {
                    c.used = true;
                }
                if c.external && !mine && !apart && changes(op) {
                    c.ok = false;
                }
            }
        }
        _ => {}
    }
    t.steps = steps;
    t.raw = raw;
}

#[cfg(test)]
mod exit_tests {
    use super::*;
    use crate::ir::TirBuilder;
    use hd_base::{DefId, NodeIdx};

    /// The latest external change of a place of each local, kept in two
    /// slots: one local's own changes never hide another's.
    #[test]
    fn external_kills_answer_each_local_from_two_slots() {
        let mut k = ExternalKills::EMPTY;
        assert_eq!(k.except(3), NONE);
        k.add(10, 3);
        assert_eq!((k.except(3), k.except(4)), (NONE, 10));
        k.add(12, 3);
        k.add(15, 4);
        assert_eq!((k.except(3), k.except(4), k.except(5)), (15, 12, 15));
        k.add(20, NONE);
        assert_eq!((k.except(3), k.except(4)), (20, 20));
    }

    #[test]
    fn exit_summary_visits_once_at_width_1000_and_depth_20() -> Result<(), String> {
        for width in [1, 1000] {
            for tag in [Tag::Break, Tag::Continue, Tag::Return] {
                for external in [false, true] {
                    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
                    let root = b.open_block();
                    let outer = b.open_loop();
                    let outer_body = b.open_block();
                    let mut nesting = Vec::new();
                    for _ in 0..20 {
                        nesting.push((b.open_loop(), b.open_block()));
                    }
                    let inner_label = nesting.last().ok_or("missing inner loop")?.0.0;
                    for _ in 0..width {
                        b.emit(
                            Tag::Break,
                            inner_label.raw(),
                            NONE,
                            Ty::NEVER,
                            NodeIdx::NONE,
                        );
                        if external || tag == Tag::Return {
                            b.emit(tag, outer.0.raw(), NONE, Ty::NEVER, NodeIdx::NONE);
                        }
                    }
                    let mut loops = Vec::new();
                    while let Some((lp, block)) = nesting.pop() {
                        let block = b.close_block(block, None, Ty::VOID, NodeIdx::NONE);
                        loops.push(b.close_loop(lp, block, Ty::VOID, NodeIdx::NONE).0);
                    }
                    let outer_body = b.close_block(outer_body, None, Ty::VOID, NodeIdx::NONE);
                    let outer_inst = b.close_loop(outer, outer_body, Ty::VOID, NodeIdx::NONE).0;
                    let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
                    let b = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                    let topo = Topology::new(&b);
                    let mut visits = 0;
                    let leaves = leaves_counted(&b, &topo, &mut || visits += 1);
                    assert_eq!(visits, b.len());
                    for lp in loops {
                        assert_eq!(leaves[lp as usize], external || tag == Tag::Return);
                    }
                    assert_eq!(leaves[outer_inst as usize], tag == Tag::Return);
                }
            }
        }
        Ok(())
    }
}
