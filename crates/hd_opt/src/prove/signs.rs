//! Integer ranges, and the two proofs that read them.
//! - Division (#2922): which signed `/` and `%` divide two nonnegative
//!   operands, so that the backend divides unsigned ([`PrimOp::NONNEG`]).
//!   Go's `prove` does the same: where its fact table shows both operands
//!   of an `OpDiv64` or `OpMod64` nonnegative it rewrites them to
//!   `OpDiv64u` and `OpMod64u` (`prove.go`, `simplifyBlock`), and the
//!   lowering then needs no sign correction.
//! - Overflow (#3370): where arithmetic is checked, which integer `+`,
//!   `-`, `*` and unary `-` have an exact result within their type, so
//!   that the backend writes no overflow test ([`PrimOp::EXACT`]). This is
//!   LLVM's `nsw`/`nuw` inference from `ConstantRange`
//!   (`InstCombine`'s `willNotOverflowSignedAdd` and its kin, and
//!   `CorrelatedValuePropagation`'s `processBinOp`), and what Go's
//!   `prove` does for a bounds check from an induction variable's limits.
//!
//! Each integer value gets a range of exact values, as Go's `flowLimit`
//! and LLVM's `ConstantRange` compute one from their operands' ranges:
//! `+`, `-`, `*` and unary `-` keep the exact interval when it fits the
//! type. Where arithmetic wraps (release, and the runtime modules), one
//! that may not fit is the type's whole range; where it is checked, a
//! value after it is its exact result, so the interval is clamped to the
//! type, as LLVM narrows the range of an `add nsw`. A product of a value
//! with itself is never negative; `x % c` lies within `c`'s magnitude
//! with `x`'s sign; `x / c`, `&`, `|`, `^`, `>>`, conversions, selects
//! and the value a block or an `if` yields follow from their operands.
//! A load of a field a library invariant bounds is at most that bound
//! ([`Cx::field_max`]): a list's length is below the most elements of
//! its type the heap holds.
//!
//! A local's range is the hull of every value stored to it, which reads
//! other locals' ranges. The locals a store reads form a graph; its
//! strongly connected components (Tarjan) are decided callees first, so
//! a component reads only ranges already decided and its own. A
//! component that reads itself (a loop-carried local: `total = (total +
//! t) % m`, an induction variable) is decided in two rounds, as an
//! inductive proof:
//! 1. its members' stores with each member at its type's whole range,
//!    which always holds: each member's hull;
//! 2. where a hull reaches below zero, its stores again with each member
//!    assumed in its hull's nonnegative part. When every store then stays
//!    inside its member's assumption, the assumption holds before any
//!    store and is kept by each, so it holds throughout; else the first
//!    round's hulls stand.
//!
//! A loop's canonical test `i < n` (or `i <= n`) bounds the `i + c` an
//! iteration stores first, with no store of `i` between the test and
//! it: `i + 1 <= n` cannot wrap. This is Go's `findIndVar`'s induction
//! fact, which proves `for i := 0; i < n; i++` nonnegative. A unit
//! induction over a local or a field ([`BodyFacts::induction_of`], the
//! form a `for` over a range takes) is read in its loop between its
//! initial value's least and the greater of that value's and the
//! bound's largest, as SCEV's range of an `{start,+,1}` recurrence
//! bounded by its exit count; its increment is always exact, since
//! the old value is below a bound of its own type.
//!
//! Where hd differs: the ranges are per local, the hull of its stores,
//! not per SSA value at each use, so a test refines only the guarded
//! increment and the induction's reads, not every read it dominates (Go
//! and LLVM's `LazyValueInfo` keep facts per block). No program in
//! `bench/programs` lost a check to that; a per-use refinement would
//! need the dominator walk this pass does not make.
//!
//! Cost: one pass over the body's instructions for the divisions and
//! sums, and only for a body with one of them: each store's value walked
//! once for the graph, Tarjan over the locals, and at most three
//! evaluations of each instruction (a component's two rounds and a
//! refused round's recomputation), each instruction's operands read once
//! per evaluation; then each candidate's operands read once.

use hd_base::SliceSort as _;
use hd_base::WasmTarget;
use hd_tir::ir::{
    Body, Coercion, LocalStores, NONE, PrimOp, Proj, Ref, Root, Step, Tag, local_flags,
};
use hd_types::{Prim, Ty};

use super::{BodyFacts, Cx, scans};

/// A closed interval of exact integer values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    lo: i128,
    hi: i128,
}

impl Span {
    fn hull(self, o: Span) -> Span {
        Span {
            lo: self.lo.min(o.lo),
            hi: self.hi.max(o.hi),
        }
    }

    fn within(self, o: Span) -> bool {
        o.lo <= self.lo && self.hi <= o.hi
    }

    fn nonneg(self) -> bool {
        self.lo >= 0
    }
}

/// An integer type: its width and signedness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Int {
    bits: u32,
    signed: bool,
}

impl Int {
    /// Whether integer type `t` is signed, `None` for any other type: what
    /// a census reads, which no target's width changes.
    fn signed(t: Ty) -> Option<bool> {
        Int::of(t, WasmTarget::Wasm32).map(|t| t.signed)
    }

    /// Integer type `t`'s width and sign; a `usize` has the width of
    /// `target`'s addresses (`types.usize.behavior`).
    fn of(t: Ty, target: WasmTarget) -> Option<Int> {
        let p = *Prim::ALL.get(t.0 as usize)?;
        let bits = match p {
            Prim::I8 | Prim::U8 => 8,
            Prim::I16 | Prim::U16 => 16,
            Prim::I32 | Prim::U32 => 32,
            Prim::Usize => u32::from(target.ptr_bits()),
            Prim::I64 | Prim::U64 => 64,
            _ => return None,
        };
        Some(Int {
            bits,
            signed: !p.is_unsigned(),
        })
    }

    fn full(self) -> Span {
        if self.signed {
            Span {
                lo: -(1i128 << (self.bits - 1)),
                hi: (1i128 << (self.bits - 1)) - 1,
            }
        } else {
            Span {
                lo: 0,
                hi: (1i128 << self.bits) - 1,
            }
        }
    }

    /// The exact interval `[lo, hi]` where it fits, else the whole type:
    /// release arithmetic wraps.
    fn fit(self, lo: i128, hi: i128) -> Span {
        let s = Span { lo, hi };
        if s.within(self.full()) {
            s
        } else {
            self.full()
        }
    }

    /// `[lo, hi]` within the type, for an operation that traps rather
    /// than leave it (`MIN / -1`).
    fn clamp(self, lo: i128, hi: i128) -> Span {
        let f = self.full();
        let (lo, hi) = (lo.max(f.lo), hi.min(f.hi));
        if lo <= hi { Span { lo, hi } } else { f }
    }
}

/// One instruction's evaluation: its span, the round that computed it,
/// and whether it read a member of the component that round decided.
#[derive(Clone, Copy)]
struct Entry {
    span: Span,
    round: u32,
    dep: bool,
}

/// A loop's first store of `i + c` after its test `i < n` (`strict`) or
/// `i <= n`: the local, the test, the store and its value, and the bound
/// `n`.
#[derive(Clone, Copy)]
struct Guard {
    local: usize,
    test: u32,
    store: u32,
    value: u32,
    bound: u32,
    strict: bool,
}

/// A unit induction's facts ([`BodyFacts::induction_of`]): its loop, its
/// initial value and its bound.
#[derive(Clone, Copy)]
struct Rise {
    l: u32,
    initial: u32,
    len: u32,
}

struct Signs<'a> {
    b: &'a Body,
    f: &'a BodyFacts,
    cx: &'a dyn Cx,
    /// Whether arithmetic panics on overflow rather than wraps.
    checked: bool,
    /// Each candidate local's component, `NONE` for any other local.
    comp: Vec<u32>,
    /// Each local's decided span.
    fact: Vec<Option<Span>>,
    /// A member's assumption in the second round.
    assumed: Vec<Option<Span>>,
    memo: Vec<Option<Entry>>,
    /// The values each block's `Break`s carry out of it: compressed rows.
    exits: (Vec<u32>, Vec<u32>),
    guards: Vec<Guard>,
    /// Places with one guarded unit step. Keep the loop id so this fact
    /// never leaks to another use of storage.
    rising: hd_base::HashMap<super::Counter, Rise>,
    /// Each unit induction's increment `i + 1`.
    increments: Vec<u32>,
    /// The component being decided, its first round and this round.
    scc: u32,
    first: u32,
    round: u32,
    /// The rounds whose assumption failed.
    refused: Vec<bool>,
    /// Instructions on the evaluation stack.
    open: Vec<bool>,
}

/// Whether instruction `i` is a signed `/` or `%`.
fn division(b: &Body, i: usize) -> bool {
    b.tags[i] == Tag::Prim
        && matches!(
            PrimOp::from_u32(b.data[i][0]),
            Some(PrimOp::Div | PrimOp::Rem)
        )
        && Int::signed(b.ty[i]) == Some(true)
}

/// Whether instruction `i` is an integer `+`, `-`, `*` or unary `-`: the
/// operations a checked build tests for overflow.
fn sum(b: &Body, i: usize) -> bool {
    b.tags[i] == Tag::Prim
        && matches!(
            PrimOp::from_u32(b.data[i][0]),
            Some(PrimOp::Add | PrimOp::Sub | PrimOp::Mul | PrimOp::Neg)
        )
        && Int::signed(b.ty[i]).is_some()
}

/// Whether `b` has a signed `/` or `%`, and whether it has an integer
/// `+`, `-`, `*` or unary `-`. One pass over its instructions.
pub(super) fn census(b: &Body) -> (bool, bool) {
    scans(b.len());
    let (mut divides, mut sums) = (false, false);
    for i in 0..b.len() {
        divides |= division(b, i);
        sums |= sum(b, i);
        if divides && sums {
            break;
        }
    }
    (divides, sums)
}

/// Marks each signed `/` and `%` of `b` whose operands are nonnegative
/// ([`PrimOp::NONNEG`]) when `divisions`; and where arithmetic is
/// `checked`, each `+`, `-`, `*` and unary `-` whose exact result is within
/// its type ([`PrimOp::EXACT`]).
pub(super) fn run(b: &mut Body, f: &BodyFacts, cx: &dyn Cx, divisions: bool, checked: bool) {
    let mut s = Signs::new(b, f, cx, checked);
    s.decide();
    s.scc = NONE;
    s.first = NONE;
    let mut nonneg = Vec::new();
    let mut exact = Vec::new();
    let mut guard_of = hd_base::HashMap::default();
    if checked {
        for g in &s.guards {
            guard_of.insert(g.value, *g);
        }
    }
    for i in 0..b.len() {
        if divisions && division(b, i) {
            let [x, y] = *b.record(b.data[i][1]) else {
                continue;
            };
            if s.eval(x).is_some_and(Span::nonneg) && s.eval(y).is_some_and(Span::nonneg) {
                nonneg.push(i);
            }
        } else if checked && sum(b, i) && s.exact(i, guard_of.get(&hd_tir::ir::u32_of(i))) {
            exact.push(i);
        }
    }
    for i in nonneg {
        b.data[i][0] |= PrimOp::NONNEG;
    }
    for i in exact {
        b.data[i][0] |= PrimOp::EXACT;
    }
}

impl<'a> Signs<'a> {
    fn new(b: &'a Body, f: &'a BodyFacts, cx: &'a dyn Cx, checked: bool) -> Self {
        let n = b.len();
        let locals = b.local_ty.len();
        let stores: &LocalStores = &f.sets.stores;
        let shared: Vec<usize> = b.storage.iter().map(|&(_, l, _)| l.idx()).collect();
        let mut comp = vec![NONE; locals];
        for (l, c) in comp.iter_mut().enumerate() {
            let candidate = Int::signed(b.local_ty[l]).is_some()
                && b.local_flags[l] & (local_flags::PARAM | local_flags::CAPTURED_ASSIGNED) == 0
                && !f.sets.referenced[l]
                && !stores[l].is_empty()
                && stores[l].iter().all(|&(_, v)| v != NONE);
            if candidate {
                *c = 0;
            }
        }
        for l in shared {
            comp[l] = NONE;
        }
        let exits = hd_tir::ir::csr(
            n,
            (0..n)
                .filter(|&x| b.tags[x] == Tag::Break && b.data[x][1] != NONE)
                .filter_map(|x| {
                    let blk = *b.label_inst.get(b.data[x][0] as usize)?;
                    ((blk as usize) < n).then_some((blk, b.data[x][1]))
                }),
        );
        let mut s = Signs {
            b,
            f,
            cx,
            checked,
            comp,
            fact: vec![None; locals],
            assumed: vec![None; locals],
            memo: vec![None; n],
            exits,
            guards: Vec::new(),
            rising: hd_base::HashMap::default(),
            increments: Vec::new(),
            scc: NONE,
            first: NONE,
            round: 0,
            refused: vec![false],
            open: vec![false; n],
        };
        s.guards = s.loop_guards();
        s
    }

    /// The canonical loops' guarded increments ([`Guard`]): loop `l`'s
    /// entry test `i < n` or `i <= n`, a conjunct of it where the
    /// iteration runs on true, or its negation where it runs on false;
    /// every store of `i` in the loop listed in the iteration, the first
    /// of them `i = i + c`. A sub-body with an await is left alone: a
    /// resume enters the loop past its test.
    fn loop_guards(&mut self) -> Vec<Guard> {
        let (b, f) = (self.b, self.f);
        let mut out = Vec::new();
        for l in (0..b.len()).filter(|&l| b.tags[l] == Tag::Loop) {
            let l = hd_tir::ir::u32_of(l);
            if f.awaits[f.topo.sub[l as usize] as usize] {
                continue;
            }
            if let Some(ind) = f.induction_of(b, l) {
                self.rising.insert(
                    ind.current,
                    Rise {
                        l,
                        initial: ind.initial,
                        len: ind.len,
                    },
                );
                self.increments.push(ind.increment);
            }
            let Some(t) = hd_tir::own::entry_test(b, &f.topo, l) else {
                continue;
            };
            let mut cond = b.data[t.test as usize][0];
            while !t.leaves_on_true
                && Ref(cond).as_inst().is_some()
                && b.tags[cond as usize] == Tag::And
            {
                cond = b.data[cond as usize][0];
            }
            let Some((local, bound, strict)) = self.test_bound(cond, t.leaves_on_true) else {
                continue;
            };
            let body = b.data[l as usize][0];
            let after = f.topo.pos[t.test as usize];
            // Where each store of the local runs in an iteration: the
            // iteration block's statements, then the body's after the test.
            let mut first: Option<((u32, u32), u32, u32)> = None;
            let mut listed = true;
            for &(x, v) in &f.sets.stores[local] {
                if !f.nest.in_loop(x, l) {
                    continue;
                }
                let (blk, pos) = (f.topo.blk[x as usize], f.topo.pos[x as usize]);
                let key = if blk == t.iteration {
                    (0, pos)
                } else if blk == body && pos > after {
                    (1, pos)
                } else {
                    listed = false;
                    break;
                };
                if first.is_none_or(|(k, _, _)| key < k) {
                    first = Some((key, x, v));
                }
            }
            if let (true, Some((_, store, v))) = (listed, first)
                && self.increment(v, local).is_some()
            {
                out.push(Guard {
                    local,
                    test: t.test,
                    store,
                    value: v,
                    bound,
                    strict,
                });
            }
        }
        scans(out.len());
        self.increments.sort_stable();
        out
    }

    /// The candidate local `i`, the bound `n` and whether it is strict, of
    /// a comparison that holds `i < n` or `i <= n`: `cond` itself, or its
    /// negation when `negated`.
    fn test_bound(&self, cond: u32, negated: bool) -> Option<(usize, u32, bool)> {
        let b = self.b;
        let i = Ref(cond).as_inst()?.0 as usize;
        if b.tags[i] != Tag::Prim {
            return None;
        }
        let [x, y] = *b.record(b.data[i][1]) else {
            return None;
        };
        let op = PrimOp::from_u32(b.data[i][0])?;
        let op = if negated {
            match op {
                PrimOp::Lt => PrimOp::Ge,
                PrimOp::Le => PrimOp::Gt,
                PrimOp::Gt => PrimOp::Le,
                PrimOp::Ge => PrimOp::Lt,
                _ => return None,
            }
        } else {
            op
        };
        // `i < n`, `i <= n`, `n > i`, `n >= i`.
        let (i_side, n_side, strict) = match op {
            PrimOp::Lt => (x, y, true),
            PrimOp::Le => (x, y, false),
            PrimOp::Gt => (y, x, true),
            PrimOp::Ge => (y, x, false),
            _ => return None,
        };
        let local = self.candidate_read(i_side)?;
        Int::of(b.value_ty(n_side)?, self.cx.target())
            .filter(|&t| Some(t) == Int::of(b.local_ty[local], self.cx.target()))
            .map(|_| (local, n_side, strict))
    }

    /// The candidate local value `r` reads, when it is a plain read.
    fn candidate_read(&self, r: u32) -> Option<usize> {
        let l = super::read_local(self.b, r)?;
        (self.comp[l] != NONE).then_some(l)
    }

    /// The positive constant `c` of `v = i + c` or `c + i`.
    fn increment(&self, v: u32, local: usize) -> Option<i128> {
        let b = self.b;
        let i = Ref(v).as_inst()?.0 as usize;
        if b.tags[i] != Tag::Prim || PrimOp::from_u32(b.data[i][0]) != Some(PrimOp::Add) {
            return None;
        }
        let [x, y] = *b.record(b.data[i][1]) else {
            return None;
        };
        let (read, c) = if Ref(x).as_inst().is_some() {
            (x, y)
        } else {
            (y, x)
        };
        let c = self.konst(c)?;
        (super::read_local(b, read) == Some(local) && c > 0).then_some(c)
    }

    /// The value of integer constant `r`.
    fn konst(&self, r: u32) -> Option<i128> {
        if r == NONE || Ref(r).as_inst().is_some() {
            return None;
        }
        let (ty, bits) = *self.b.consts.get((r & !Ref::CONST_BIT) as usize)?;
        let t = Int::of(ty, self.cx.target())?;
        let low = if t.bits == 64 {
            bits
        } else {
            bits & ((1u64 << t.bits) - 1)
        };
        Some(if t.signed && low >> (t.bits - 1) == 1 {
            i128::from(low) - (1i128 << t.bits)
        } else {
            i128::from(low)
        })
    }

    /// The values instruction `i`'s span follows from, into `out`, by its
    /// kind; `false` for a leaf, whose span is its own: a local read, or
    /// any value of another kind (a call, a load), its type's whole range.
    fn operands(&self, i: usize, out: &mut Vec<u32>) -> bool {
        let b = self.b;
        out.clear();
        let [a, w] = b.data[i];
        match b.tags[i] {
            // A select's condition decides nothing of its span.
            Tag::Prim if PrimOp::from_u32(a) == Some(PrimOp::Select) => {
                out.extend(b.record(w).iter().skip(1));
            }
            Tag::Prim => out.extend_from_slice(b.record(w)),
            Tag::Read if let Some(v) = self.struct_field(i) => out.push(v),
            // An induction's read follows from its initial value and bound.
            Tag::Read if let Some(r) = self.rise_of(i) => out.extend([r.initial, r.len]),
            Tag::Coerce if b.record(w).first() == Some(&(Coercion::Identity as u32)) => out.push(a),
            Tag::Block => {
                if w != NONE {
                    out.push(w);
                }
                out.extend_from_slice(self.exits_of(i));
            }
            Tag::Scope => out.push(a),
            Tag::If => out.extend(b.record(w).iter().copied()),
            _ => return false,
        }
        true
    }

    /// The induction read `i` reads in its loop, unless it reads a field
    /// of a just-built struct ([`Self::struct_field`]).
    fn rise_of(&self, i: usize) -> Option<Rise> {
        let b = self.b;
        if b.tags[i] != Tag::Read || self.rising.is_empty() || self.struct_field(i).is_some() {
            return None;
        }
        let place = self.f.counters(b).place(b, hd_tir::ir::u32_of(i))?;
        let r = *self.rising.get(&place)?;
        self.f.nest.in_loop(hd_tir::ir::u32_of(i), r.l).then_some(r)
    }

    /// The bound a library invariant puts on the field load `i`
    /// ([`Cx::field_max`]): the type of the value holding the last field
    /// of its place, from its root's through each step.
    fn field_max(&self, i: usize) -> Option<u64> {
        let b = self.b;
        let view = b.view(b.data[i][0]);
        let mut t = match view.root {
            Root::Local(l) => *b.local_ty.get(l as usize)?,
            Root::Value(v) => *b.ty.get(v as usize)?,
            _ => return None,
        };
        let mut last = None;
        for step in view.steps(b) {
            scans(1);
            match step {
                Proj::Field(k) => {
                    last = Some((t, k));
                    t = self.cx.field(t, k)?;
                }
                Proj::Deref => {
                    last = None;
                    t = self.cx.ref_target(t)?.0;
                }
                Proj::Variant(_) => return None,
            }
        }
        let (holder, k) = last?;
        self.cx.field_max(holder, k)
    }

    /// The value a read of a field of a just-built struct reads.
    fn struct_field(&self, i: usize) -> Option<u32> {
        let b = self.b;
        let (from, Step::Field(k)) = b.read_step(i)? else {
            return None;
        };
        let s = Ref(from).as_inst()?.0 as usize;
        (b.tags[s] == Tag::NewStruct)
            .then(|| b.record(b.data[s][1]).get(k as usize).copied())
            .flatten()
    }

    fn exits_of(&self, blk: usize) -> &[u32] {
        let (at, rows) = &self.exits;
        match (at.get(blk), at.get(blk + 1)) {
            (Some(&from), Some(&to)) => &rows[from as usize..to as usize],
            _ => &[],
        }
    }

    /// Each component in callee-first order (Tarjan's), the locals the
    /// stores of each local read as its edges; then each decided.
    fn decide(&mut self) {
        let b = self.b;
        let stores = &self.f.sets.stores;
        let locals = self.comp.len();
        // The edges: the candidates each candidate's stored values read,
        // and a guarded store's bound.
        let mut guard_at = vec![NONE; b.len()];
        for (k, g) in self.guards.iter().enumerate() {
            guard_at[g.store as usize] = hd_tir::ir::u32_of(k);
        }
        let mut seen = vec![NONE; b.len()];
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let mut stack = Vec::new();
        let mut ops = Vec::new();
        for l in (0..locals).filter(|&l| self.comp[l] != NONE) {
            let tag = hd_tir::ir::u32_of(l);
            for &(x, v) in &stores[l] {
                stack.push(v);
                if let Some(g) = self.guards.get(guard_at[x as usize] as usize) {
                    stack.push(g.bound);
                }
                while let Some(r) = stack.pop() {
                    let Some(i) = Ref(r).as_inst().map(|i| i.0 as usize) else {
                        continue;
                    };
                    if seen[i] == tag {
                        continue;
                    }
                    seen[i] = tag;
                    scans(1);
                    if let Some(m) = self.candidate_read(r) {
                        pairs.push((tag, hd_tir::ir::u32_of(m)));
                        // An induction's read also reads its initial value
                        // and bound.
                        if self.operands(i, &mut ops) {
                            stack.extend_from_slice(&ops);
                        }
                        continue;
                    }
                    self.operands(i, &mut ops);
                    stack.extend_from_slice(&ops);
                }
            }
        }
        let (at, to) = hd_tir::ir::csr(locals, pairs.iter().copied());
        let edges = |l: usize| -> &[u32] { &to[at[l] as usize..at[l + 1] as usize] };
        // Tarjan, iterative: (local, next edge).
        let mut index = vec![NONE; locals];
        let mut low = vec![0u32; locals];
        let mut on = vec![false; locals];
        let mut st: Vec<usize> = Vec::new();
        let mut next = 0u32;
        let mut comps = 0u32;
        for root in 0..locals {
            if self.comp[root] == NONE || index[root] != NONE {
                continue;
            }
            let mut work = vec![(root, 0usize)];
            while let Some(&mut (v, ref mut k)) = work.last_mut() {
                if *k == 0 && index[v] == NONE {
                    index[v] = next;
                    low[v] = next;
                    next += 1;
                    st.push(v);
                    on[v] = true;
                }
                if let Some(&w) = edges(v).get(*k) {
                    *k += 1;
                    let w = w as usize;
                    if index[w] == NONE {
                        work.push((w, 0));
                    } else if on[w] {
                        low[v] = low[v].min(index[w]);
                    }
                    continue;
                }
                work.pop();
                if let Some(&(u, _)) = work.last() {
                    low[u] = low[u].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut members = Vec::new();
                    while let Some(w) = st.pop() {
                        on[w] = false;
                        self.comp[w] = comps + 1;
                        members.push(w);
                        if w == v {
                            break;
                        }
                    }
                    comps += 1;
                    let cyclic = members.len() > 1 || edges(v).contains(&hd_tir::ir::u32_of(v));
                    self.decide_component(comps, &members, cyclic, &guard_at);
                }
            }
        }
    }

    fn decide_component(&mut self, id: u32, members: &[usize], cyclic: bool, guard_at: &[u32]) {
        self.scc = id;
        self.first = self.next_round();
        let first = self.hulls(members, guard_at);
        let settle = |s: &mut Self, spans: &[Option<Span>]| {
            for (k, &m) in members.iter().enumerate() {
                s.fact[m] = Some(spans[k].unwrap_or_else(|| s.whole(m)));
                s.assumed[m] = None;
            }
        };
        let below = first.iter().any(|s| s.is_some_and(|s| s.lo < 0));
        let assumptions: Option<Vec<Span>> = first
            .iter()
            .map(|s| {
                let s = (*s)?;
                (s.hi >= 0).then_some(Span {
                    lo: s.lo.max(0),
                    hi: s.hi,
                })
            })
            .collect();
        let (true, true, Some(assume)) = (cyclic, below, assumptions) else {
            settle(self, &first);
            return;
        };
        for (k, &m) in members.iter().enumerate() {
            self.assumed[m] = Some(assume[k]);
        }
        self.next_round();
        let second = self.hulls(members, guard_at);
        let held = second
            .iter()
            .zip(&assume)
            .all(|(s, a)| s.is_none_or(|s| s.within(*a)));
        if held {
            settle(self, &second);
        } else {
            self.refused[self.round as usize] = true;
            settle(self, &first);
        }
    }

    fn next_round(&mut self) -> u32 {
        self.round += 1;
        self.refused.push(false);
        self.round
    }

    /// Each member's hull of its stored values in this round; `None` for
    /// one no store reaches with a value.
    fn hulls(&mut self, members: &[usize], guard_at: &[u32]) -> Vec<Option<Span>> {
        let stores = &self.f.sets.stores;
        members
            .iter()
            .map(|&m| {
                let mut hull: Option<Span> = None;
                for &(x, v) in &stores[m] {
                    let s = match self.guards.get(guard_at[x as usize] as usize) {
                        Some(&g) => self.guarded(m, v, g),
                        None => self.eval(v),
                    };
                    let Some(s) = s else {
                        return Some(self.whole(m));
                    };
                    if s.lo <= s.hi {
                        hull = Some(hull.map_or(s, |h| h.hull(s)));
                    }
                }
                hull
            })
            .collect()
    }

    /// The span of `i + c` stored where the loop's test held `i < n` (or
    /// `i <= n`): `i` at most `n - 1` (or `n`), so the sum fits whenever
    /// `n`'s largest value plus `c` does. An empty span when the test
    /// never holds.
    fn guarded(&mut self, local: usize, v: u32, g: Guard) -> Option<Span> {
        let t = Int::of(self.b.local_ty[local], self.cx.target())?;
        let s = self.guarded_sum(local, v, g)?;
        Some(if s.lo > s.hi || s.within(t.full()) {
            s
        } else {
            self.eval(v)?
        })
    }

    /// The exact interval of the guarded `i + c`, or `None` when `v` is
    /// not that sum.
    fn guarded_sum(&mut self, local: usize, v: u32, g: Guard) -> Option<Span> {
        let c = self.increment(v, local)?;
        let n = self.eval(g.bound)?;
        let i = self.local(local);
        let hi = i.hi.min(n.hi - i128::from(g.strict));
        Some(Span {
            lo: i.lo + c,
            hi: hi + c,
        })
    }

    /// Whether `+`, `-`, `*` or unary `-` instruction `i`'s exact result is
    /// within its type, after [`Self::decide`]: a unit induction's
    /// increment; the sum a loop's test guards (`g`), where the test
    /// dominates it; or one whose operands' ranges keep it in range.
    fn exact(&mut self, i: usize, g: Option<&Guard>) -> bool {
        let b = self.b;
        let Some(t) = Int::of(b.ty[i], self.cx.target()) else {
            return false;
        };
        let at = hd_tir::ir::u32_of(i);
        if self.increments.binary_search(&at).is_ok() {
            return true;
        }
        if let Some(&g) = g
            && self.f.nest.dominates(&self.f.topo, g.test, at)
            && let Some(s) = self.guarded_sum(g.local, at, g)
            && (s.lo > s.hi || s.within(t.full()))
        {
            return true;
        }
        let Some(op) = PrimOp::from_u32(b.data[i][0]) else {
            return false;
        };
        let ops = b.record(b.data[i][1]);
        let mut spans = [None; 2];
        for (k, &o) in ops.iter().take(2).enumerate() {
            spans[k] = self.eval(o);
        }
        let (x, y) = match (ops.len(), spans) {
            (1, [Some(x), _]) => (x, x),
            (2, [Some(x), Some(y)]) => (x, y),
            _ => return false,
        };
        let s = self.sum_range(op, ops, x, y);
        s.is_some_and(|s| s.within(t.full()))
    }

    /// The exact interval of `+`, `-`, `*` or unary `-` on operands in `x`
    /// and `y` (`x` twice for unary `-`), in exact integers: like LLVM's
    /// `ConstantRange::multiply`, the endpoints are widened. A `u64`
    /// product can still exceed signed `i128`; saturation stays outside
    /// every hd integer range, so it never fits a type.
    fn sum_range(&self, op: PrimOp, ops: &[u32], x: Span, y: Span) -> Option<Span> {
        let corners = |f: &dyn Fn(i128, i128) -> i128| {
            let c = [f(x.lo, y.lo), f(x.lo, y.hi), f(x.hi, y.lo), f(x.hi, y.hi)];
            Span {
                lo: c.iter().copied().min().unwrap_or(0),
                hi: c.iter().copied().max().unwrap_or(0),
            }
        };
        Some(match op {
            PrimOp::Add => Span {
                lo: x.lo.saturating_add(y.lo),
                hi: x.hi.saturating_add(y.hi),
            },
            PrimOp::Sub => Span {
                lo: x.lo.saturating_sub(y.hi),
                hi: x.hi.saturating_sub(y.lo),
            },
            PrimOp::Neg => Span {
                lo: x.hi.saturating_neg(),
                hi: x.lo.saturating_neg(),
            },
            // A value times itself is never negative.
            PrimOp::Mul if self.same(ops) => {
                let (a, c) = (x.lo.saturating_mul(x.lo), x.hi.saturating_mul(x.hi));
                let lo = if x.lo <= 0 && x.hi >= 0 { 0 } else { a.min(c) };
                Span { lo, hi: a.max(c) }
            }
            PrimOp::Mul => corners(&i128::saturating_mul),
            _ => return None,
        })
    }

    /// The range of an arithmetic result whose exact interval is `s`: the
    /// interval within the type where an overflow panics, else the whole
    /// type when it may not fit, as wrapping arithmetic may leave it.
    fn arith(&self, t: Int, s: Span) -> Span {
        if self.checked {
            t.clamp(s.lo, s.hi)
        } else {
            t.fit(s.lo, s.hi)
        }
    }

    /// Local `l`'s span where it is read: its decided span, a member's
    /// assumption, or [`Self::whole`].
    fn local(&self, l: usize) -> Span {
        self.assumed[l]
            .or(self.fact[l])
            .unwrap_or_else(|| self.whole(l))
    }

    /// Local `l`'s type's whole range; every value, for a local of no
    /// integer type.
    fn whole(&self, l: usize) -> Span {
        Int::of(self.b.local_ty[l], self.cx.target()).map_or(
            Span {
                lo: i128::MIN,
                hi: i128::MAX,
            },
            Int::full,
        )
    }

    fn member(&self, l: usize) -> bool {
        self.scc != NONE && self.comp[l] == self.scc
    }

    fn valid(&self, e: &Entry) -> bool {
        !self.refused[e.round as usize] && (!e.dep || e.round < self.first || e.round == self.round)
    }

    /// The span of integer value `r`; `None` for a value of no integer
    /// type.
    fn eval(&mut self, r: u32) -> Option<Span> {
        if Ref(r).as_inst().is_none() {
            return self.konst(r).map(|c| Span { lo: c, hi: c });
        }
        let root = r as usize;
        let t = Int::of(self.b.ty.get(root).copied()?, self.cx.target())?;
        let mut stack = vec![(root, false)];
        let mut ops = Vec::new();
        while let Some((i, ready)) = stack.pop() {
            if ready {
                self.open[i] = false;
                if let Some(t) = Int::of(self.b.ty[i], self.cx.target()) {
                    let e = self.compute(i, t);
                    self.memo[i] = Some(e);
                }
                continue;
            }
            if self.open[i] || self.memo[i].is_some_and(|e| self.valid(&e)) {
                continue;
            }
            self.open[i] = true;
            stack.push((i, true));
            self.operands(i, &mut ops);
            for &o in &ops {
                if let Some(x) = Ref(o).as_inst().map(|x| x.0 as usize)
                    && Int::of(self.b.ty[x], self.cx.target()).is_some()
                    && !self.open[x]
                {
                    stack.push((x, false));
                }
            }
        }
        Some(
            self.memo[root]
                .filter(|e| self.valid(e))
                .map_or(t.full(), |e| e.span),
        )
    }

    /// The span of operand `r`, read from its evaluation, and whether it
    /// read a member being decided.
    fn get(&self, r: u32) -> (Option<Span>, bool) {
        if Ref(r).as_inst().is_none() {
            return (self.konst(r).map(|c| Span { lo: c, hi: c }), false);
        }
        let i = r as usize;
        let Some(t) = self.b.ty.get(i).and_then(|&t| Int::of(t, self.cx.target())) else {
            return (None, false);
        };
        match self.memo[i] {
            Some(e) if self.valid(&e) => (Some(e.span), e.dep),
            // An operand still open: a malformed cycle.
            _ => (Some(t.full()), false),
        }
    }

    fn compute(&mut self, i: usize, t: Int) -> Entry {
        scans(1);
        let b = self.b;
        let mut ops = Vec::new();
        let derived = self.operands(i, &mut ops);
        let mut dep = false;
        let mut spans = Vec::with_capacity(ops.len());
        for &o in &ops {
            let (s, d) = self.get(o);
            dep |= d;
            spans.push(s);
        }
        let rise = self.rise_of(i);
        let span = if let Some(l) = b.local_read(i) {
            let l = l.idx();
            dep |= self.member(l);
            if self.comp[l] == NONE {
                t.full()
            } else {
                self.local(l)
            }
        } else if !derived || spans.is_empty() || rise.is_some() {
            // A load: its type's range, or a field's invariant bound.
            let max = (b.tags[i] == Tag::Read)
                .then(|| self.field_max(i))
                .flatten();
            max.map_or(t.full(), |m| t.clamp(0, i128::from(m)))
        } else if b.tags[i] == Tag::Prim {
            self.prim(i, t, &ops, &spans)
        } else {
            // A read of a built struct's field, an identity coercion, a
            // block's value or an `if`'s: the hull of what it yields.
            spans
                .iter()
                .try_fold(None, |h: Option<Span>, s| {
                    let s = (*s)?;
                    Some(Some(h.map_or(s, |h| h.hull(s))))
                })
                .flatten()
                .map_or(t.full(), |s| t.clamp(s.lo, s.hi))
        };
        // An induction is read between its initial value's least and the
        // greater of that value's largest and the bound's: each step adds
        // one to a value below the bound.
        let span = match (rise, spans.as_slice()) {
            (Some(_), &[Some(init), Some(len)]) => {
                let (lo, hi) = (span.lo.max(init.lo), span.hi.min(init.hi.max(len.hi)));
                if lo <= hi { Span { lo, hi } } else { span }
            }
            _ => span,
        };
        Entry {
            span,
            round: self.round,
            dep,
        }
    }

    fn prim(&self, i: usize, t: Int, ops: &[u32], spans: &[Option<Span>]) -> Span {
        let b = self.b;
        let full = t.full();
        let Some(op) = PrimOp::from_u32(b.data[i][0]) else {
            return full;
        };
        let (x, y) = match spans {
            [Some(x)] => (*x, *x),
            [Some(x), Some(y)] => (*x, *y),
            // A conversion from `bool`.
            [None] if op == PrimOp::Conv => (Span { lo: 0, hi: 1 }, Span { lo: 0, hi: 1 }),
            [Some(x), Some(y), ..] if op == PrimOp::Select => (*x, *y),
            _ => return full,
        };
        let corners = |f: &dyn Fn(i128, i128) -> i128| {
            let c = [f(x.lo, y.lo), f(x.lo, y.hi), f(x.hi, y.lo), f(x.hi, y.hi)];
            (
                c.iter().copied().min().unwrap_or(0),
                c.iter().copied().max().unwrap_or(0),
            )
        };
        match op {
            PrimOp::Add | PrimOp::Sub | PrimOp::Neg | PrimOp::Mul => self
                .sum_range(op, ops, x, y)
                .map_or(full, |s| self.arith(t, s)),
            // Below the divisor's magnitude, with the dividend's sign.
            PrimOp::Rem => {
                let m = y.lo.abs().max(y.hi.abs()) - 1;
                if m < 0 {
                    return full;
                }
                let lo = if x.lo >= 0 { 0 } else { x.lo.max(-m) };
                let hi = if x.hi <= 0 { 0 } else { x.hi.min(m) };
                Span { lo, hi }
            }
            PrimOp::Div if y.lo >= 1 || y.hi <= -1 => {
                let (lo, hi) = corners(&|a, c| a / c);
                t.clamp(lo, hi)
            }
            PrimOp::Div if x.nonneg() && y.nonneg() => Span { lo: 0, hi: x.hi },
            PrimOp::BitAnd if x.nonneg() || y.nonneg() => {
                let hi = match (x.nonneg(), y.nonneg()) {
                    (true, true) => x.hi.min(y.hi),
                    (true, false) => x.hi,
                    _ => y.hi,
                };
                Span { lo: 0, hi }
            }
            PrimOp::BitOr | PrimOp::BitXor if x.nonneg() && y.nonneg() => {
                let top = x.hi.max(y.hi);
                let width = 128 - top.leading_zeros();
                t.clamp(0, (1i128 << width) - 1)
            }
            PrimOp::Shr => Span {
                lo: x.lo.min(0),
                hi: x.hi.max(0),
            },
            PrimOp::Conv => {
                if x.within(full) {
                    x
                } else {
                    full
                }
            }
            PrimOp::Select => x.hull(y),
            _ => full,
        }
    }

    /// Whether a product's two operands are one value: the same value, or
    /// two reads of one local next to each other in a block, which no
    /// store can come between.
    fn same(&self, ops: &[u32]) -> bool {
        let [x, y] = *ops else { return false };
        if x == y {
            return Ref(x).as_inst().is_some();
        }
        let (Some(a), Some(c)) = (super::read_local(self.b, x), super::read_local(self.b, y))
        else {
            return false;
        };
        let topo = &self.f.topo;
        let (x, y) = (x as usize, y as usize);
        a == c
            && topo.blk[x] != NONE
            && topo.blk[x] == topo.blk[y]
            && topo.pos[y] == topo.pos[x] + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, TirBuilder};

    const AT: NodeIdx = NodeIdx::NONE;

    /// `x0 = 5`, then for each `k`, `xk = x(k-1) % 7` and `xk = xk % 7`,
    /// a component that reads itself; and the divisions `xn % 3` and
    /// `p % 3` of a parameter `p`. Each division and whether it came out
    /// marked, and the instructions the proof listed.
    fn chain(n: usize) -> (Vec<bool>, u64) {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let p = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, AT);
        let mut prev = b.local(Ty::I32, Symbol::NONE, local_flags::ASSIGNED, AT);
        let five = b.const_value(Ty::I32, 5);
        b.set(prev, five, AT);
        let seven = b.const_value(Ty::I32, 7);
        for _ in 0..n {
            let x = b.local(Ty::I32, Symbol::NONE, local_flags::ASSIGNED, AT);
            let read = b.get(prev, hd_tir::ir::ReadMode::Copy, Ty::I32, AT);
            let rem = b.prim(PrimOp::Rem as u32, &[read, seven], Ty::I32, AT);
            b.set(x, rem, AT);
            let again = b.get(x, hd_tir::ir::ReadMode::Copy, Ty::I32, AT);
            let rem = b.prim(PrimOp::Rem as u32, &[again, seven], Ty::I32, AT);
            b.set(x, rem, AT);
            prev = x;
        }
        let three = b.const_value(Ty::I32, 3);
        let last = b.get(prev, hd_tir::ir::ReadMode::Copy, Ty::I32, AT);
        let proven = b.prim(PrimOp::Rem as u32, &[last, three], Ty::I32, AT);
        let param = b.get(p, hd_tir::ir::ReadMode::Copy, Ty::I32, AT);
        let kept = b.prim(PrimOp::Rem as u32, &[param, three], Ty::I32, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        let mut body = b
            .finish_tolerating(root, &[], &[22])
            .expect("structural TIR");
        let ((), scanned) = super::super::count_scans(|| {
            let f = BodyFacts::new(&body);
            run(&mut body, &f, &super::super::tests::Facts, true, false);
        });
        let marked = [proven, kept]
            .iter()
            .map(|r| PrimOp::nonneg(body.data[r.0 as usize][0]))
            .collect();
        (marked, scanned)
    }

    #[test]
    fn a_chain_of_self_reading_remainders_is_proven_in_linear_work() {
        let (marked, small) = chain(200);
        assert_eq!(marked, [true, false], "a parameter may be negative");
        let (marked, large) = chain(400);
        assert_eq!(marked, [true, false]);
        // Twice the chain, about twice the work: no component is decided
        // twice, and no evaluation walks back through earlier ones.
        assert!(large <= 2 * small + 64, "{small} then {large}");
    }
}
