//! In release, a lower bound on a local list's length from how it was
//! built, for the loop table's test rows (#2730): a list built by
//! `[for _ in 0..n => e]`, by `n` pushes in a counted loop onto `[]` or
//! `List::with_capacity(c)`, or by a literal holds at least `n` (or the
//! literal's count) elements, so a test `j < n` bounds `j` below its
//! length as `j < xs.len()` does. LLVM's `ConstraintElimination` learns
//! the same from a known allocation size, and Go's `prove.go` from
//! `makeslice`'s length operand; an hd list has no length operand, so
//! the count is read off the loop that pushes the elements.
//!
//! Only a store, a move or drop of the whole list, or a change through a
//! reference shortens a local list; element stores and `IsUnique` keep
//! its length, and a push lengthens it. A reference that only calls of
//! std methods that keep the length receive (`List.fill`, `sort`, ...:
//! [`super::Cx::keeps_length`]) changes no length either, as Go's
//! `prove` and LLVM's `ConstraintElimination` keep a fact across a call
//! whose effect they know ([`Lists::length_local`]). So for list local
//! `xs` that no other reference reaches and no shared cell holds, with
//! one store of all of it
//! (others store elements), at `s`, and loop `l` that `s` dominates and
//! that keeps the length (its `Body::stable_lists` row): at any point of
//! `l` the length is at least the stored value's, plus the pushes the
//! statements of `s`'s block between `s` and the one that holds `l` make,
//! when none of those statements and not that one moves or drops `xs`
//! ([`Lists::min_len`]). A statement that is a push to `xs` counts one,
//! a `ListFill` of `xs` its count, and a counted loop that pushes to
//! `xs` once a round its round count ([`Lists::rounds`]); pushes elsewhere
//! only lengthen the list, so they are left out. The stored value's bound
//! is a literal's items, a move out of another such list local where it is
//! moved (a comprehension is `[]`, a range loop of one push or one fill,
//! and a move), or else zero.
//!
//! A bound is a constant plus at most one value: a local nothing stores
//! (a parameter), or an instruction computed before the loop, compared
//! by identity ([`Value`]).
//!
//! Cost: one pass over the body for its pushes, and one over its
//! operands for the uses of its whole-list references, each on first
//! use; then once
//! per list local and statement holding a loop, its stores, empties and
//! pushes, and per counted loop among them one walk of the loop for its
//! exits.

use std::cell::RefCell;

use hd_base::HashMap;
use hd_tir::ir::{IntrinsicOp, NONE, PlaceRoot, Proj, ReadMode, Ref, Role, Tag};

use super::{ListRoot, Lists, read_local, scans, stable_rows};

/// A loop-invariant `usize` value a test and a length share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Value {
    /// Every read of a local nothing stores.
    Local(u32),
    /// One instruction's value.
    Inst(u32),
}

/// At least `plus`, plus `value` when there is one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Lower {
    pub(super) value: Option<Value>,
    pub(super) plus: u64,
}

impl Lower {
    /// The bound of both counts together; a second value is dropped,
    /// which leaves a smaller bound.
    fn add(self, o: Lower) -> Lower {
        Lower {
            value: self.value.or(o.value),
            plus: self.plus.saturating_add(o.plus),
        }
    }
}

/// The pushes and the uses by local, each built on first use,
/// and each list local's bound up to a statement of its store's block.
#[derive(Default)]
pub(super) struct Lengths {
    pushes: std::sync::OnceLock<(Vec<u32>, Vec<u32>)>,
    uses: std::sync::OnceLock<(Vec<u32>, Vec<u32>)>,
    /// Per local, whether a reference to all of it may change its
    /// length ([`Lists::length_local`]).
    loans: std::sync::OnceLock<Vec<bool>>,
    known: RefCell<HashMap<(u32, u32), Option<Lower>>>,
}

impl Lists<'_> {
    /// A lower bound on the length of list `root` anywhere in loop `l`
    /// ([`self`]).
    pub(super) fn min_len(&self, root: &ListRoot, l: u32) -> Option<Lower> {
        if !root.path.is_empty() || !stable_rows(self.b, l).any(|(r, _)| r == *root) {
            return None;
        }
        let (s, _) = self.list_store(root.local as usize)?;
        if !self.dominates(s, l) {
            return None;
        }
        let holder = self.nest.child_above(self.topo.blk[s as usize], l)?;
        let key = (root.local, holder);
        if let Some(&known) = self.sets.lengths.known.borrow().get(&key) {
            return known;
        }
        let known = self.grown(root.local as usize, holder, NONE);
        self.sets.lengths.known.borrow_mut().insert(key, known);
        known
    }

    /// The value test bound `r` stands for on every round of loop `l`: a
    /// read of a local nothing stores, or a value computed before it.
    pub(super) fn loop_value(&self, l: u32, r: u32) -> Option<Value> {
        let v = self.source(r);
        if let Some(x) = read_local(self.b, v) {
            return (self.sets.stores[x].is_empty() && self.plain_index_local(x))
                .then(|| Value::Local(hd_tir::ir::u32_of(x)));
        }
        (Ref(v).as_inst().is_some() && self.computed_before(v, l)).then_some(Value::Inst(v))
    }

    /// The one store of all of list local `x`, with its value, when no
    /// reference reaches `x`, no cell holds it, and every other store
    /// writes an element.
    fn list_store(&self, x: usize) -> Option<(u32, u32)> {
        let b = self.b;
        if !self.length_local(x) {
            return None;
        }
        let mut whole = None;
        for &(s, value) in &self.sets.stores[x] {
            if value != NONE {
                if whole.replace((s, value)).is_some() {
                    return None;
                }
            } else if !b
                .decode_place(b.data[s as usize][0])
                .is_some_and(|p| matches!(p.proj.first(), Some(Proj::Elem(_))))
            {
                return None;
            }
        }
        whole
    }

    /// Whether only its own stores, moves, drops and pushes change list
    /// local `x`'s length: no closure captures it, no cell or static
    /// data holds it (a frame slot is reached only through a reference to
    /// it), and each reference to all of it is used only as an argument a
    /// call keeps the length of ([`super::Cx::keeps_length`]) and by its
    /// loan's end. A reference ends with its loan (`ref.excl`), so such a
    /// call is the only code that reaches the list through it. One pass
    /// over the body's operands, on first use.
    fn length_local(&self, x: usize) -> bool {
        let b = self.b;
        if b.cap_local.iter().any(|c| c.idx() == x)
            || b.storage
                .iter()
                .any(|&(_, l, kind)| l.idx() == x && kind != hd_tir::ir::Storage::Slot)
        {
            return false;
        }
        let changed = self.sets.lengths.loans.get_or_init(|| {
            let mut changed = vec![false; b.local_ty.len()];
            // Each whole-local reference, by its value: the local.
            let mut refs: HashMap<u32, usize> = HashMap::default();
            for i in 0..b.len() {
                if b.tags[i] == Tag::Ref
                    && let Some(p) = b.decode_place(b.data[i][0])
                    && let PlaceRoot::Local(l) = p.root
                    && p.proj.is_empty()
                {
                    refs.insert(hd_tir::ir::u32_of(i), l.idx());
                }
            }
            scans(b.len());
            if refs.is_empty() {
                return changed;
            }
            let mut ops = Vec::new();
            for i in 0..b.len() {
                hd_tir::own::operands(b, i, &mut ops);
                for op in &ops {
                    let Some(&l) = refs.get(&op.value) else {
                        continue;
                    };
                    let kept = match (b.tags[i], op.role) {
                        (Tag::LoanEnd, _) => true,
                        (Tag::Call, Role::Arg(k)) => b
                            .callee(i)
                            .is_some_and(|c| self.cx.keeps_length(&c, k as usize)),
                        _ => false,
                    };
                    changed[l] |= !kept;
                }
            }
            scans(b.len());
            changed
        });
        !changed[x]
    }

    /// The bound of list local `x` once statement `until` of its store's
    /// block starts, `skip` aside (the move that ends a built list): its
    /// stored value's, plus the counted pushes between, when nothing
    /// between empties it and `until` does not either.
    fn grown(&self, x: usize, until: u32, skip: u32) -> Option<Lower> {
        let (b, topo) = (self.b, self.topo);
        let (s, value) = self.list_store(x)?;
        let blk = topo.blk[s as usize];
        let (from, to) = (topo.pos[s as usize], topo.pos[until as usize]);
        if topo.blk[until as usize] != blk || from >= to {
            return None;
        }
        let between = |i: u32| {
            self.nest
                .child_above(blk, i)
                .map(|h| topo.pos[h as usize])
                .filter(|&p| p > from && p <= to)
        };
        if self.sets.empties[x]
            .iter()
            .any(|&e| e != skip && between(e).is_some())
        {
            return None;
        }
        let mut total = self.built(value);
        for &p in self.pushes_of(x) {
            let Some(holder) = self.nest.child_above(blk, p) else {
                continue;
            };
            if between(p).is_none_or(|at| at == to) {
                continue;
            }
            if holder == p {
                total = total.add(self.stored_count(p)?);
            } else if b.tags[holder as usize] == Tag::Loop
                && topo.loop_of[p as usize] == holder
                && let Some(n) = self.rounds(holder, p)
            {
                total = total.add(n);
            }
        }
        Some(total)
    }

    /// The pushes onto list local `x`'s own list, in index order. The
    /// first call lists every body's push once.
    pub(super) fn pushes_of(&self, x: usize) -> &[u32] {
        let b = self.b;
        let (starts, pushes) = self.sets.lengths.pushes.get_or_init(|| {
            let mut edges = Vec::new();
            for p in 0..b.len() {
                if let Some(root) = self.pushed_list(hd_tir::ir::u32_of(p))
                    && root.path.is_empty()
                {
                    edges.push((root.local, hd_tir::ir::u32_of(p)));
                }
            }
            scans(b.len());
            hd_tir::ir::csr(b.local_ty.len(), edges.iter().copied())
        });
        &pushes[starts[x] as usize..starts[x + 1] as usize]
    }

    /// The list `ListPush` or `ListFill` `p` stores onto.
    pub(super) fn pushed_list(&self, p: u32) -> Option<ListRoot> {
        let b = self.b;
        (b.tags[p as usize] == Tag::Intrinsic
            && matches!(
                IntrinsicOp::from_u32(b.data[p as usize][0]),
                Some(IntrinsicOp::ListPush | IntrinsicOp::ListFill)
            ))
        .then(|| b.record(b.data[p as usize][1]).first().copied())
        .flatten()
        .and_then(|list| self.list_root(list))
    }

    /// How many elements statement `p`, a push or a fill, stores: one, or
    /// a fill's count, a constant or a value computed before its use.
    /// `None` for a fill whose count is neither, which leaves no bound
    /// rather than too large a one.
    fn stored_count(&self, p: u32) -> Option<Lower> {
        let b = self.b;
        if IntrinsicOp::from_u32(b.data[p as usize][0]) != Some(IntrinsicOp::ListFill) {
            return Some(Lower {
                value: None,
                plus: 1,
            });
        }
        let &count = b.record(b.data[p as usize][1]).get(2)?;
        if let Some(n) = self.const_usize(count) {
            return Some(Lower {
                value: None,
                plus: n,
            });
        }
        let v = self.source(count);
        let value = match read_local(b, v) {
            Some(x) => (self.sets.stores[x].is_empty() && self.plain_index_local(x))
                .then(|| Value::Local(hd_tir::ir::u32_of(x)))?,
            None => Value::Inst(Ref(v).as_inst()?.0),
        };
        Some(Lower {
            value: Some(value),
            plus: 0,
        })
    }

    /// The instructions that name local `x`, in preorder: each `Read`,
    /// `Store`, `Ref`, `Drop` or `IsUnique` of a place rooted at it,
    /// each intrinsic on a list rooted at it, each call of std's
    /// `list_room` and each `LoanEnd` of a `Ref` of it. The first call
    /// lists every body's once.
    pub(super) fn uses_of(&self, x: usize) -> &[u32] {
        let b = self.b;
        let (starts, uses) = self.sets.lengths.uses.get_or_init(|| {
            let root_of = |i: usize| match b.tags[i] {
                Tag::Read | Tag::Store | Tag::Ref | Tag::Drop | Tag::IsUnique => {
                    match b.decode_place(b.data[i][0])?.root {
                        hd_tir::ir::PlaceRoot::Local(l) => Some(l.raw()),
                        _ => None,
                    }
                }
                _ => None,
            };
            let mut edges = Vec::new();
            for &i in self.nest.preorder() {
                let x = i as usize;
                let named = match b.tags[x] {
                    Tag::Intrinsic => b
                        .record(b.data[x][1])
                        .first()
                        .and_then(|&list| self.list_root(list))
                        .map(|r| r.local),
                    Tag::LoanEnd => b.decode_place(b.data[x][0]).and_then(|p| match p.root {
                        hd_tir::ir::PlaceRoot::Value(r) => r
                            .as_inst()
                            .filter(|r| b.tags[r.0 as usize] == Tag::Ref)
                            .and_then(|r| root_of(r.0 as usize)),
                        _ => None,
                    }),
                    Tag::Call if self.intrinsic(i).as_deref() == Some("list_room") => b
                        .call_args(x)
                        .first()
                        .and_then(|&r| Ref(r).as_inst())
                        .map(|r| hd_tir::own::promote::reference_source(b, r.0 as usize))
                        .filter(|&r| b.tags[r] == Tag::Ref)
                        .and_then(root_of),
                    _ => root_of(x),
                };
                if let Some(l) = named {
                    edges.push((l, i));
                }
            }
            scans(b.len());
            hd_tir::ir::csr(b.local_ty.len(), edges.iter().copied())
        });
        &uses[starts[x] as usize..starts[x + 1] as usize]
    }

    /// The bound of list value `v` where it is stored: a literal's items
    /// that are no spread, or a list local's where `v` moves it out,
    /// else zero. A list local is followed only through a move, never
    /// through its store as [`Lists::source`] follows a scalar's, since
    /// a push changes it without a store.
    fn built(&self, v: u32) -> Lower {
        let b = self.b;
        let Some(i) = Ref(v).as_inst().map(|i| i.0 as usize) else {
            return Lower::default();
        };
        match b.tags[i] {
            Tag::NewList => {
                let items = b.record(b.data[i][1]).len();
                let spreads = match b.data[i][0] {
                    NONE => 0,
                    w => b.record(w).len(),
                };
                Lower {
                    value: None,
                    plus: u64::try_from(items.saturating_sub(spreads)).unwrap_or(0),
                }
            }
            Tag::Read if b.data[i][1] == ReadMode::Move as u32 => {
                let at = hd_tir::ir::u32_of(i);
                b.local_read(i)
                    .and_then(|acc| self.grown(acc.idx(), at, at))
                    .unwrap_or_default()
            }
            _ => Lower::default(),
        }
    }

    /// The rounds of counted loop `l`, which runs `p` once a round: an
    /// exact induction from 0 by 1 below a bound ([`Lists::induction_of`],
    /// a parameter too),
    /// stepped by the loop itself, whose test is the loop's only way
    /// out, `p` a statement of the loop's body after the test or of the
    /// arm the test goes on in.
    fn rounds(&self, l: u32, p: u32) -> Option<Lower> {
        let b = self.b;
        let (test, first) = self.loop_guard(l)?;
        if first {
            return None;
        }
        let ind = self.induction_of(l, test, true)?;
        // A step in an inner loop may run more than once a round.
        if !self.plain_index_local(ind.current) || self.topo.loop_of[ind.step as usize] != l {
            return None;
        }
        let body = b.data[l as usize][0];
        let go_on = b.record(b.data[test as usize][1]).first().copied();
        let blk = self.topo.blk[p as usize];
        if !(blk == body && self.dominates(test, p) || Some(blk) == go_on) {
            return None;
        }
        // The test's break is the one branch that leaves the loop or goes
        // round again early.
        let members = self.nest.loop_body(l);
        scans(members.len());
        let exits = members
            .iter()
            .filter(|&&i| matches!(b.tags[i as usize], Tag::Break | Tag::Continue))
            .filter(|&&i| !self.in_loop(b.label_inst[b.data[i as usize][0] as usize], l))
            .count();
        if exits != 1 {
            return None;
        }
        Some(match self.const_usize(ind.len) {
            Some(n) => Lower {
                value: None,
                plus: n,
            },
            None => Lower {
                value: Some(self.loop_value(l, ind.len)?),
                plus: 0,
            },
        })
    }
}
