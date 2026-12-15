//! Guarded range-check elimination for innermost counted loops.
//!
//! A loop whose header passes only `v < limit` (or the unrolled
//! `v + width <= limit`) bounds `v` along the passing edge. A forward
//! walk of the body gives each local an affine value `a * v + b` where it
//! can prove one, through the copy and the early increment hd's range
//! loops emit. A check `a * v + b >= len` against a length the loop never
//! writes then holds on every trip once `a * (limit - 1) + b < len`, one
//! term per scale and length, computed in i64 at loop entry so neither
//! side wraps.
//!
//! As LLVM's `LoopVersioning` does, the guard selects a copy without the
//! proven checks and keeps the original loop otherwise, so a failing check
//! panics at the same trip, after the same effects. The terms follow
//! LLVM's `LoopPredication`, which widens `guardStart + i u< guardLimit`
//! to a loop-invariant test; hd reads the bound from the header test
//! instead of the latch, so the step needs no proof, and it admits a
//! scale `a`, where `LoopPredication` takes a unit step only. A term the
//! header already implies (`i < len` under `i < len`) needs no guard, and
//! that loop keeps one copy; a limit loaded from the length word just
//! before the loop (`for x in &xs`) is that length. A flag test rides
//! with a range term but versions no loop alone.
//! <https://github.com/llvm/llvm-project/blob/main/llvm/lib/Transforms/Utils/LoopVersioning.cpp>
//! <https://github.com/llvm/llvm-project/blob/main/llvm/lib/Transforms/Scalar/LoopPredication.cpp>

use hd_base::HashSet;
use wasm_encoder::BlockType::Empty;

use wasm_encoder::{BlockType, MemArg, ValType};

use super::{Func, I, Ins, Remap};

/// Each block's `end`, each instruction's nesting depth, which `if`s
/// have an `else`, and the count of `loop`s before each instruction.
pub(super) struct Structure {
    pub(super) end: Vec<usize>,
    pub(super) depth: Vec<usize>,
    pub(super) has_else: Vec<bool>,
    pub(super) loops: Vec<usize>,
}

impl Structure {
    pub(super) fn new(body: &[Ins], visit: &mut impl FnMut()) -> Option<Self> {
        let mut out = Self {
            end: vec![usize::MAX; body.len()],
            depth: vec![0; body.len()],
            has_else: vec![false; body.len()],
            loops: vec![0; body.len() + 1],
        };
        let mut stack = Vec::new();
        for (at, ins) in body.iter().enumerate() {
            visit();
            out.depth[at] = stack.len();
            out.loops[at + 1] = out.loops[at] + usize::from(matches!(ins, Ins::Op(I::Loop(_))));
            if matches!(ins, Ins::Op(I::Block(_) | I::Loop(_) | I::If(_))) {
                stack.push(at);
            } else if matches!(ins, Ins::Op(I::End)) {
                out.end[stack.pop()?] = at;
            } else if matches!(ins, Ins::Op(I::Else)) {
                let &start = stack.last()?;
                if !matches!(body[start], Ins::Op(I::If(_))) {
                    return None;
                }
                out.has_else[start] = true;
            }
        }
        stack.is_empty().then_some(out)
    }
}

/// What precedes a removed check's `local.get len`: the instruction that
/// pushed the index.
#[derive(Clone, Copy)]
enum Index {
    /// `local.get x` at this position: removed with the check.
    Get(usize),
    /// `local.tee x` at this position: kept as `local.set x`.
    Tee(usize),
    /// Anything else: the index is dropped.
    Other,
}

/// A range check `index; local.get len; i32.ge_u; if ... end` that the
/// fast copy removes: from its index instruction (or `local.get len`) to
/// past its `end`.
struct Check {
    index: Index,
    len_at: usize,
    end: usize,
    /// A flag test, not a range check.
    flag: bool,
}

impl Check {
    const fn start(&self) -> usize {
        match self.index {
            Index::Get(at) | Index::Tee(at) => at,
            Index::Other => self.len_at,
        }
    }
}

/// The loop's bound: the header passes only `current <= limit - gap`.
#[derive(Clone, Copy)]
enum Limit {
    Local(u32),
    Const(u32),
}

/// The length a check compares with: a local the loop never writes, or
/// the 32-bit load at a fixed offset from one, in a loop that writes no
/// memory and makes no call that returns.
#[derive(Clone, Copy)]
enum Len {
    Local(u32),
    Load(u32, MemArg),
}

impl Len {
    /// The length and the check's `if` at `at`, which reads the index
    /// below it on the stack.
    fn at(body: &[Ins], at: usize, writes: &HashSet<u32>, quiet: bool) -> Option<(Self, usize)> {
        let (len, test) = match (op(body, at)?, op(body, at + 1)?) {
            (I::LocalGet(base), I::I32Load(m)) if quiet => (Self::Load(base, m), at + 2),
            (I::LocalGet(len), _) => (Self::Local(len), at + 1),
            _ => return None,
        };
        let local = match len {
            Self::Local(l) | Self::Load(l, _) => l,
        };
        (matches!(op(body, test), Some(I::I32GeU))
            && matches!(op(body, test + 1), Some(I::If(Empty)))
            && !writes.contains(&local))
        .then_some((len, test + 1))
    }

    /// A key equal for two lengths that are always equal.
    const fn key(self) -> (u32, u64, u32, bool) {
        match self {
            Self::Local(l) => (l, 0, 0, false),
            Self::Load(l, m) => (l, m.offset, m.memory_index, true),
        }
    }

    fn push(self, ops: &mut Vec<I>) {
        match self {
            Self::Local(l) => ops.push(I::LocalGet(l)),
            Self::Load(l, m) => ops.extend([I::LocalGet(l), I::I32Load(m)]),
        }
    }
}

/// A guard term `a * limit + k < len`, evaluated without wrapping.
#[derive(Clone, Copy)]
struct Term {
    a: i64,
    k: i64,
    len: Len,
}

struct Plan {
    start: usize,
    end: usize,
    current: u32,
    limit: Limit,
    /// The unrolled header's `width`: `current + width <= limit` needs
    /// the entry guards that keep that sum from wrapping.
    unrolled: Option<u32>,
    terms: Vec<Term>,
    /// Locals the loop never writes whose zero a removed check panics on.
    flags: Vec<u32>,
    checks: Vec<Check>,
}

impl Plan {
    /// Whether a guard must select between a fast and a checked copy.
    const fn guarded(&self) -> bool {
        self.unrolled.is_some() || !self.terms.is_empty() || !self.flags.is_empty()
    }
}

fn op(body: &[Ins], at: usize) -> Option<I> {
    match body.get(at)? {
        Ins::Op(op) => Some(*op),
        _ => None,
    }
}

/// LLVM `LoopPredication` widens a guard using its controlling edge. A
/// structured branch gives us the exact region dominated by fallthrough:
/// it ends at the target block's end, even if the loop continues there.
/// Use the first transfer so no earlier branch can bypass the test.
struct Header {
    current: u32,
    limit: Limit,
    unrolled: Option<u32>,
    first: usize,
    until: usize,
}

fn header(body: &[Ins], s: &Structure, at: usize, visit: &mut impl FnMut()) -> Option<Header> {
    // Find the first split in the single-entry path. The test need
    // not be the first instruction. Local setup before it participates
    // in the same whole-loop write census as the rest of the body.
    let mut branch = at + 1;
    let depth = loop {
        visit();
        match op(body, branch)? {
            I::BrIf(depth) => break depth as usize,
            I::Block(Empty) => {}
            I::Block(_)
            | I::Br(_)
            | I::BrTable(..)
            | I::If(_)
            | I::Else
            | I::Loop(_)
            | I::Return
            | I::Unreachable => return None,
            _ => {}
        }
        branch += 1;
        if branch >= s.end[at] {
            return None;
        }
    };
    // An unrolled guard also relies on the entry value of current.
    // Its comparison must precede every update.
    let (current, limit) = match &body[at + 1..branch] {
        [
            Ins::Op(I::LocalGet(current)),
            Ins::Op(I::I32Const(width)),
            Ins::Op(I::I32Add),
            Ins::Op(I::LocalGet(bound)),
            Ins::Op(I::I32LeU),
            Ins::Op(I::I32Eqz),
        ] if *width > 0 && depth == 1 => {
            return Some(Header {
                current: *current,
                limit: Limit::Local(*bound),
                unrolled: Some(width.cast_unsigned()),
                first: branch + 1,
                until: s.end[at],
            });
        }
        [
            ..,
            Ins::Op(I::LocalGet(current)),
            Ins::Op(limit),
            Ins::Op(I::I32GeU),
        ]
        | [
            ..,
            Ins::Op(I::LocalGet(current)),
            Ins::Op(limit),
            Ins::Op(I::I32LtU),
            Ins::Op(I::I32Eqz),
        ] => (
            *current,
            match limit {
                I::LocalGet(l) => Limit::Local(*l),
                I::I32Const(k) => Limit::Const(k.cast_unsigned()),
                _ => return None,
            },
        ),
        _ => return None,
    };
    // Resolve the failing label by its nesting depth, ignoring
    // scopes already closed before this branch. A loop backedge or
    // an exit from the loop leaves the entire remaining body guarded.
    let level = s.depth[branch].checked_sub(depth + 1)?;
    let until = if level <= s.depth[at] {
        s.end[at]
    } else {
        let target = (at + 1..branch).rev().find(|&i| {
            visit();
            s.depth[i] == level && matches!(op(body, i), Some(I::Block(Empty))) && s.end[i] > branch
        })?;
        s.end[target]
    };
    Some(Header {
        current,
        limit,
        unrolled: None,
        first: branch + 1,
        until,
    })
}

/// `a * v + b`, where `v` is the induction local's value at the header
/// test; exact integers, so the i32 value is this modulo 2^32.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Affine {
    a: i64,
    b: i64,
}

/// Coefficients stay below 2^30, so a guard's `a * limit + k` stays far
/// inside i64 for any 32-bit limit.
const COEFFICIENT: i64 = 1 << 30;

impl Affine {
    fn new(a: i64, b: i64) -> Option<Self> {
        (a.abs() < COEFFICIENT && b.abs() < COEFFICIENT).then_some(Self { a, b })
    }
    fn add(self, o: Self) -> Option<Self> {
        Self::new(self.a + o.a, self.b + o.b)
    }
    fn sub(self, o: Self) -> Option<Self> {
        Self::new(self.a - o.a, self.b - o.b)
    }
    fn mul(self, o: Self) -> Option<Self> {
        match (self.a, o.a) {
            (0, _) => Self::new(o.a * self.b, o.b * self.b),
            (_, 0) => Self::new(self.a * o.b, self.b * o.b),
            _ => None,
        }
    }
}

/// The induction local and every local the loop body writes, as affine
/// values of the header's `v` where a forward walk proves one: a value
/// written at nesting `depth` holds only while the construct `id` that
/// wrote it is still open, so a join after an `if`, an `else` or a block
/// forgets it. Each instruction is visited once, so a body costs O(n).
struct Walk {
    stack: Vec<Option<Affine>>,
    values: hd_base::HashMap<u32, (Affine, usize, u32)>,
    open: Vec<u32>,
    next: u32,
}

impl Walk {
    fn new(current: u32) -> Self {
        let mut values = hd_base::HashMap::default();
        values.insert(current, (Affine { a: 1, b: 0 }, 0, 0));
        Self {
            stack: Vec::new(),
            values,
            open: vec![0],
            next: 1,
        }
    }

    fn get(&self, local: u32) -> Option<Affine> {
        let &(value, depth, id) = self.values.get(&local)?;
        (self.open.get(depth) == Some(&id)).then_some(value)
    }

    fn set(&mut self, local: u32, value: Option<Affine>) {
        match value {
            Some(value) => {
                let depth = self.open.len() - 1;
                self.values.insert(local, (value, depth, self.open[depth]));
            }
            None => {
                self.values.remove(&local);
            }
        }
    }

    fn pop(&mut self) -> Option<Affine> {
        self.stack.pop().flatten()
    }

    fn binary(&mut self, f: impl Fn(Affine, Affine) -> Option<Affine>) {
        let rhs = self.pop();
        let lhs = self.pop();
        self.stack.push(lhs.zip(rhs).and_then(|(l, r)| f(l, r)));
    }

    fn fresh(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    /// Steps over one instruction. Anything it does not model forgets the
    /// whole operand stack: what lies below is then unknown, never wrong.
    /// A write that `leaves` the iteration (a branch to the loop or out of
    /// it follows) reaches no later instruction of this trip, so the local
    /// keeps the value the rest of the trip reads.
    fn step(&mut self, ins: &Ins, leaves: bool) {
        let Ins::Op(op) = ins else {
            self.stack.clear();
            return;
        };
        match *op {
            I::LocalGet(local) => self.stack.push(self.get(local)),
            I::LocalSet(local) => {
                let value = self.pop();
                if !leaves {
                    self.set(local, value);
                }
            }
            I::LocalTee(local) => {
                let value = self.pop();
                if !leaves {
                    self.set(local, value);
                }
                self.stack.push(value);
            }
            I::I32Const(k) => self.stack.push(Affine::new(0, i64::from(k))),
            I::I32Add => self.binary(Affine::add),
            I::I32Sub => self.binary(Affine::sub),
            I::I32Mul => self.binary(Affine::mul),
            I::I32Shl => self.binary(|l, r| match r {
                Affine { a: 0, b: 0..16 } => l.mul(Affine { a: 0, b: 1 << r.b }),
                _ => None,
            }),
            I::Block(_) | I::Loop(_) | I::If(_) => {
                self.stack.clear();
                let id = self.fresh();
                self.open.push(id);
            }
            I::Else => {
                self.stack.clear();
                let id = self.fresh();
                if let Some(top) = self.open.last_mut() {
                    *top = id;
                }
            }
            I::End => {
                self.stack.clear();
                self.open.pop();
            }
            _ => self.stack.clear(),
        }
    }
}

fn labels_fit(f: &Func, ins: &Ins, inner: usize, visit: &mut impl FnMut()) -> bool {
    let fits = |target: u32| (target as usize) < inner || target.checked_add(1).is_some();
    match ins {
        Ins::Op(I::Br(target) | I::BrIf(target)) => fits(*target),
        Ins::Op(I::BrTable(id, default)) => {
            fits(*default)
                && f.label_list(*id).iter().all(|&t| {
                    visit();
                    fits(t)
                })
        }
        _ => true,
    }
}

/// The unrolled header's counter must only grow by at most `width` before
/// each backedge, so `current + width` never wraps once the guard holds.
fn steps_fit(
    body: &[Ins],
    s: &Structure,
    at: usize,
    loop_at: usize,
    current: u32,
    width: u32,
) -> bool {
    if matches!(body[at], Ins::Op(I::LocalTee(_))) {
        return false;
    }
    let Some(I::Br(target)) = op(body, at + 1) else {
        return false;
    };
    let to_loop = s.depth[at + 1] - s.depth[loop_at] - 1;
    if (target as usize) < to_loop {
        return false;
    }
    // A write followed by a loop exit needs no induction fact.
    // A backedge must preserve current <= limit for the next test.
    target as usize != to_loop
        || at.checked_sub(3).and_then(|from| body.get(from..at)).is_some_and(|w| {
            matches!(w, [Ins::Op(I::LocalGet(local)), Ins::Op(I::I32Const(step)), Ins::Op(I::I32Add)]
                if *local == current && step.cast_unsigned() <= width)
        })
}

fn plan(f: &Func, s: &Structure, loop_at: usize, visit: &mut impl FnMut()) -> Option<Plan> {
    let body = &f.body;
    let start = loop_at.checked_sub(1)?;
    let loop_end = *s.end.get(loop_at)?;
    if !matches!(op(body, start), Some(I::Block(Empty)))
        || !matches!(op(body, loop_at), Some(I::Loop(Empty)))
        || loop_end.checked_add(1)? != s.end[start]
        || s.loops[loop_end] != s.loops[loop_at + 1]
    {
        return None;
    }
    let Header {
        current,
        limit,
        unrolled,
        first,
        until,
    } = header(body, s, loop_at, visit)?;
    let gap = unrolled.unwrap_or(1);
    let unrolled = unrolled.is_some();
    let mut writes = HashSet::default();
    // No store, and no call that returns: a load from a local the loop
    // never writes then reads the same word on every trip.
    let mut quiet = true;
    for at in loop_at + 1..loop_end {
        visit();
        quiet &= !writes_memory(&body[at]) || matches!(op(body, at + 1), Some(I::Unreachable));
        let inner = s.depth[at] - s.depth[start];
        if !labels_fit(f, &body[at], inner, visit) || matches!(body[at], Ins::LoadAll) {
            return None;
        }
        if let Ins::Op(I::LocalSet(local) | I::LocalTee(local)) = body[at] {
            writes.insert(local);
            if unrolled && local == current && !steps_fit(body, s, at, loop_at, current, gap) {
                return None;
            }
        }
    }
    if let Limit::Local(limit) = limit
        && writes.contains(&limit)
    {
        return None;
    }
    // A limit loaded from the word a check reads, in a loop that writes
    // neither the word nor its base, is that check's length.
    let source = match limit {
        Limit::Local(l) if quiet => {
            loaded_limit(body, start, l, visit).filter(|(base, _)| !writes.contains(base))
        }
        _ => None,
    };
    // The header passes `v <= limit - gap`, so a check of `a * v + b`
    // against a length the loop never writes holds on every trip once
    // `a * (limit - gap) + b < len`: one term per check, at loop entry.
    let mut checks = Vec::new();
    let mut terms: Vec<Term> = Vec::new();
    let mut by_scale = hd_base::HashMap::default();
    let mut flags = Vec::new();
    let mut flagged = HashSet::default();
    let mut walk = Walk::new(current);
    let mut at = first;
    let mut straight = true;
    while at < until {
        visit();
        // A copied value survives leaving a leading block only while
        // every instruction since the comparison ran on the same edge.
        // A jump across consecutive ends is fallthrough for locals, but
        // clears the operand stack. Consume the ends once, or stop.
        match op(body, at) {
            Some(I::End) if walk.open.len() == 1 => {
                if !straight {
                    break;
                }
                walk.stack.clear();
                at += 1;
                continue;
            }
            Some(I::Br(depth)) if straight && walk.open.len() == 1 => {
                let next = at.checked_add(2)?.checked_add(depth as usize)?;
                if next > until
                    || !body[at + 1..next].iter().all(|ins| {
                        visit();
                        matches!(ins, Ins::Op(I::End))
                    })
                {
                    break;
                }
                walk.stack.clear();
                at = next;
                continue;
            }
            Some(I::Br(_) | I::BrIf(_) | I::BrTable(..) | I::If(_)) => straight = false,
            _ => {}
        }
        // `if !flag: panic` on a flag the loop never writes fails on the
        // first trip that reaches it or never: the guard tests the flag.
        if let Some(I::LocalGet(flag)) = op(body, at)
            && matches!(op(body, at + 1), Some(I::I32Eqz))
            && matches!(op(body, at + 2), Some(I::If(Empty)))
            && !s.has_else[at + 2]
            && !writes.contains(&flag)
            && matches!(op(body, s.end[at + 2] - 1), Some(I::Unreachable))
        {
            if flagged.insert(flag) {
                flags.push(flag);
            }
            checks.push(Check {
                index: Index::Get(at),
                len_at: at,
                end: s.end[at + 2] + 1,
                flag: true,
            });
            at = s.end[at + 2] + 1;
            continue;
        }
        if let Some((len, test)) = Len::at(body, at, &writes, quiet)
            && !s.has_else[test]
            && let Some(Some(index)) = walk.stack.last().copied()
            && index.a >= 0
            && index.b >= 0
        {
            let len = match (len, source, limit) {
                (Len::Load(..), Some((b, word)), Limit::Local(l))
                    if len.key() == Len::Load(b, word).key() =>
                {
                    Len::Local(l)
                }
                _ => len,
            };
            let term = Term {
                a: index.a,
                k: index.b - index.a * i64::from(gap),
                len,
            };
            let index_at = match op(body, at - 1) {
                Some(I::LocalGet(_)) => Index::Get(at - 1),
                Some(I::LocalTee(_)) => Index::Tee(at - 1),
                _ => Index::Other,
            };
            // A term that fails whenever the loop runs leaves the fast
            // copy dead: the check can fail, so the loop keeps one copy.
            if term.fails(limit) {
                return None;
            }
            // Of two terms over one scale and length, the larger offset
            // implies the other; a term the header implies needs no test.
            if !term.holds(limit) {
                if let Some(&i) = by_scale.get(&(term.a, len.key())) {
                    let t: &mut Term = &mut terms[i];
                    t.k = t.k.max(term.k);
                } else {
                    by_scale.insert((term.a, len.key()), terms.len());
                    terms.push(term);
                }
            }
            checks.push(Check {
                index: index_at,
                len_at: at,
                end: s.end[test] + 1,
                flag: false,
            });
            // The fast copy never enters the check's `if`, so the walk
            // resumes after it with the index popped.
            walk.stack.pop();
            at = s.end[test] + 1;
            continue;
        }
        let leaves = match op(body, at + 1) {
            Some(I::Br(target)) => target as usize >= s.depth[at + 1] - s.depth[loop_at] - 1,
            Some(I::Return) => true,
            _ => false,
        };
        walk.step(&body[at], leaves);
        at += 1;
    }
    // A flag's test is one predictable branch per trip: it rides along
    // with a version that drops a range check, but does not pay for a
    // copy of the loop alone (plb2-sudoku's short row loops run 4.5%
    // slower on Wasmtime when versioned for their flags).
    if terms.is_empty() && !unrolled && !flags.is_empty() {
        flags.clear();
        checks.retain(|c| !c.flag);
    }
    (!checks.is_empty()).then_some(Plan {
        start,
        end: loop_end + 2,
        current,
        limit,
        unrolled: unrolled.then_some(gap),
        flags,
        terms,
        checks,
    })
}

/// The word `local.get base; i32.load m; local.set limit` loads into
/// `limit` in the straight-line run just before the loop at `start`,
/// when nothing between that load and the loop writes memory, `base` or
/// `limit`. Each loop scans only its own run, which ends at the control
/// instruction before it, so the scans are disjoint.
fn loaded_limit(
    body: &[Ins],
    start: usize,
    limit: u32,
    visit: &mut impl FnMut(),
) -> Option<(u32, MemArg)> {
    let mut written = HashSet::default();
    for at in (0..start).rev() {
        visit();
        if writes_memory(&body[at]) {
            return None;
        }
        let ins = op(body, at)?;
        if let I::LocalSet(l) | I::LocalTee(l) = ins {
            if l == limit {
                let (I::LocalGet(base), I::I32Load(m)) =
                    (op(body, at.checked_sub(2)?)?, op(body, at - 1)?)
                else {
                    return None;
                };
                return (!written.contains(&base)).then_some((base, m));
            }
            written.insert(l);
        }
        if matches!(
            ins,
            I::Block(_)
                | I::Loop(_)
                | I::If(_)
                | I::Else
                | I::End
                | I::Br(_)
                | I::BrIf(_)
                | I::BrTable(..)
                | I::Return
                | I::Unreachable
        ) {
            return None;
        }
    }
    None
}

impl Term {
    /// `a * limit + k >= limit = len` for every `limit >= 1`, when the
    /// length is the limit; or a constant bound past every length.
    fn fails(self, limit: Limit) -> bool {
        match (limit, self.len) {
            (Limit::Local(l), Len::Local(len)) => l == len && self.a >= 1 && self.k >= 1 - self.a,
            (Limit::Const(limit), _) => self.a * i64::from(limit) + self.k > i64::from(u32::MAX),
            (Limit::Local(_), Len::Load(..)) => false,
        }
    }

    /// `a * limit + k <= limit - 1 < len` when the length is the limit.
    fn holds(self, limit: Limit) -> bool {
        matches!((limit, self.len), (Limit::Local(l), Len::Local(len))
            if l == len && self.a == 1 && self.k < 0)
    }
}

/// Pushes `a * limit + k < len`, computed in i64 so neither side wraps:
/// `a < 2^30` and `limit < 2^32` keep the product below 2^62. A unit
/// scale with `k` of -1 or 0 is the same test in i32. A loaded length is
/// read only when its word lies inside memory, and the term is false
/// otherwise: the guard never traps where the loop would not.
fn guard_term(out: &mut Vec<Ins>, limit: Limit, t: Term) {
    let mut ops = Vec::with_capacity(24);
    if let Len::Load(base, m) = t.len {
        // `base >> 16` is the page `p` of `base`; `p + 1 < memory.size`
        // puts every byte below `base + 2^16`, and so the word at
        // `base + offset`, inside memory: seven i32 operations, against
        // nine in i64 for the exact test a larger offset takes. Near the
        // top page the test fails early, and the checked loop runs.
        if m.offset + 4 <= 1 << 16 {
            ops.extend([
                I::LocalGet(base),
                I::I32Const(16),
                I::I32ShrU,
                I::I32Const(1),
                I::I32Add,
                I::MemorySize(m.memory_index),
                I::I32LtU,
                I::If(BlockType::Result(ValType::I32)),
            ]);
        } else {
            ops.extend([
                I::LocalGet(base),
                I::I64ExtendI32U,
                // ruled out: a wasm32 offset is below 2^32.
                I::I64Const(i64::try_from(m.offset).unwrap_or(i64::MAX - 4) + 4),
                I::I64Add,
                I::MemorySize(m.memory_index),
                I::I64ExtendI32U,
                I::I64Const(16),
                I::I64Shl,
                I::I64LeU,
                I::If(BlockType::Result(ValType::I32)),
            ]);
        }
    }
    match limit {
        Limit::Const(limit) => {
            let bound = t.a * i64::from(limit) + t.k;
            if bound < 0 {
                ops.push(I::I32Const(1));
            } else if let Ok(bound) = u32::try_from(bound) {
                ops.push(I::I32Const(bound.cast_signed()));
                t.len.push(&mut ops);
                ops.push(I::I32LtU);
            } else {
                ops.push(I::I32Const(0));
            }
        }
        Limit::Local(limit) if t.a == 1 && (t.k == -1 || t.k == 0) => {
            ops.push(I::LocalGet(limit));
            t.len.push(&mut ops);
            ops.push(if t.k == -1 { I::I32LeU } else { I::I32LtU });
        }
        Limit::Local(limit) => {
            ops.extend([I::LocalGet(limit), I::I64ExtendI32U]);
            if t.a != 1 {
                ops.extend([I::I64Const(t.a), I::I64Mul]);
            }
            if t.k != 0 {
                ops.extend([I::I64Const(t.k), I::I64Add]);
            }
            t.len.push(&mut ops);
            ops.extend([I::I64ExtendI32U, I::I64LtS]);
        }
    }
    if matches!(t.len, Len::Load(..)) {
        ops.extend([I::Else, I::I32Const(0), I::End]);
    }
    out.extend(ops.into_iter().map(Ins::Op));
}

/// Whether `ins` can write memory: a store, a bulk or atomic write, or a
/// call.
pub(super) fn writes_memory(ins: &Ins) -> bool {
    let Ins::Op(op) = ins else {
        return matches!(ins, Ins::Call(..) | Ins::CallIndirect(..));
    };
    match *op {
        I::SimdMem(code, _) => matches!(
            code,
            crate::op::simd::STORE
                | crate::op::simd::STORE8_LANE
                | crate::op::simd::STORE16_LANE
                | crate::op::simd::STORE32_LANE
                | crate::op::simd::STORE64_LANE
        ),
        I::F32Store(_)
        | I::F64Store(_)
        | I::I32Store(_)
        | I::I32Store8(_)
        | I::I32Store16(_)
        | I::I64Store(_)
        | I::I32AtomicStore(_)
        | I::I64AtomicStore(_)
        | I::I32AtomicRmwAdd(_)
        | I::I32AtomicRmwCmpxchg(_)
        | I::I32AtomicRmwSub(_)
        | I::I32AtomicRmwAnd(_)
        | I::I32AtomicRmwOr(_)
        | I::I32AtomicRmwXchg(_)
        | I::I32AtomicRmwXor(_)
        | I::I64AtomicRmwAdd(_)
        | I::I64AtomicRmwAnd(_)
        | I::I64AtomicRmwCmpxchg(_)
        | I::I64AtomicRmwOr(_)
        | I::I64AtomicRmwSub(_)
        | I::I64AtomicRmwXchg(_)
        | I::I64AtomicRmwXor(_)
        | I::MemoryCopy { .. }
        | I::MemoryFill(_)
        | I::MemoryAtomicNotify(_)
        | I::MemoryAtomicWait32(_) => true,
        _ => false,
    }
}

#[cfg(feature = "testing")]
pub fn run(f: &mut Func) -> bool {
    rewrite(f, &mut || {})
}

// O(N+B) time/storage. Only innermost loops are planned, so their bodies
// are disjoint. Each is emitted at most twice, once in each version; no
// retry or depth multiplication. B counts branch-table entries inspected.
#[cfg(feature = "testing")]
pub fn rewrite(f: &mut Func, visit: &mut impl FnMut()) -> bool {
    version(f, visit, &mut |_| {})
}

pub(super) fn version(
    f: &mut Func,
    visit: &mut impl FnMut(),
    fallback: &mut impl FnMut(usize),
) -> bool {
    if !f.body.iter().any(|ins| {
        visit();
        matches!(ins, Ins::Op(I::Loop(_)))
    }) {
        return false;
    }
    let Some(s) = Structure::new(&f.body, visit) else {
        return false;
    };
    let mut plans = Vec::new();
    for at in 0..f.body.len() {
        visit();
        if matches!(op(&f.body, at), Some(I::Loop(Empty)))
            && let Some(p) = plan(f, &s, at, visit)
        {
            plans.push(p);
        }
    }
    if plans.is_empty() {
        return false;
    }
    crate::work::loop_versions(plans.iter().filter(|p| p.guarded()).count());
    let mut origins = Remap::new(f.origins.as_deref());
    let source = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(source.len());
    let mut at = 0;
    for p in plans {
        out.extend_from_slice(&source[at..p.start]);
        origins.copy(at..p.start);
        visit();
        if !p.guarded() {
            // Every check holds on every trip: one copy, no selection.
            emit(
                f,
                &source,
                &s,
                &p,
                (true, 0),
                (&mut out, &mut origins),
                visit,
            );
            at = p.end;
            continue;
        }
        let before = out.len();
        let mut terms = 0;
        if let (Some(width), Limit::Local(limit)) = (p.unrolled, p.limit) {
            out.extend(
                [
                    I::LocalGet(p.current),
                    I::LocalGet(limit),
                    I::I32LeU,
                    I::LocalGet(limit),
                    I::I32Const((u32::MAX - width).cast_signed()),
                    I::I32LeU,
                    I::I32And,
                ]
                .map(Ins::Op),
            );
            terms += 1;
        }
        for &flag in &p.flags {
            out.extend([I::LocalGet(flag), I::I32Const(0), I::I32Ne].map(Ins::Op));
            if terms > 0 {
                out.push(Ins::Op(I::I32And));
            }
            terms += 1;
        }
        for &t in &p.terms {
            guard_term(&mut out, p.limit, t);
            if terms > 0 {
                out.push(Ins::Op(I::I32And));
            }
            terms += 1;
        }
        out.push(Ins::Op(I::If(Empty)));
        origins.merged(p.start..p.start + 2, out.len() - before);
        emit(
            f,
            &source,
            &s,
            &p,
            (true, 1),
            (&mut out, &mut origins),
            visit,
        );
        out.push(Ins::Op(I::Else));
        origins.merged(p.start..p.start + 2, 1);
        // Each copy starts with the exit block followed by its loop.
        fallback(out.len() + 1);
        emit(
            f,
            &source,
            &s,
            &p,
            (false, 1),
            (&mut out, &mut origins),
            visit,
        );
        out.push(Ins::Op(I::End));
        origins.merged(p.start..p.start + 2, 1);
        at = p.end;
    }
    out.extend_from_slice(&source[at..]);
    origins.copy(at..source.len());
    f.body = out;
    origins.finish(f);
    true
}

fn emit(
    f: &mut Func,
    source: &[Ins],
    s: &Structure,
    p: &Plan,
    (fast, shift): (bool, u32),
    output: (&mut Vec<Ins>, &mut Remap),
    visit: &mut impl FnMut(),
) {
    let (out, origins) = output;
    let mut check = 0;
    let mut at = p.start;
    while at < p.end {
        visit();
        if fast
            && let Some(c) = p.checks.get(check)
            && at == c.start()
        {
            match c.index {
                Index::Tee(_) => {
                    if let Ins::Op(I::LocalTee(local)) = source[at] {
                        out.push(Ins::Op(I::LocalSet(local)));
                        origins.copy(at..at + 1);
                    }
                }
                Index::Other => {
                    out.push(Ins::Op(I::Drop));
                    origins.copy(at..at + 1);
                }
                Index::Get(_) => {}
            }
            at = c.end;
            check += 1;
            continue;
        }
        let inner = s.depth[at] - s.depth[p.start];
        // ruled out: planning checked every escaping label has room for
        // the one enclosing version-selection If added here.
        out.push(super::relabel(f, source[at], |t| {
            t + shift * u32::from(t as usize >= inner)
        }));
        origins.copy(at..at + 1);
        at += 1;
    }
}
