//! Exact trip certificates from the shared scalar-place induction index.
//!
//! Like LLVM `ScalarEvolution`, prove a strict unit recurrence; do not execute
//! the loop. Local and aggregate-field recurrences use the same alias,
//! initialization, escape and dominance facts as bounds/sign proofs.
//! One body census plus one visit to each queried innermost loop's own
//! rows: O(rows + operands + place words). Nested-loop contents are never
//! rescanned by ancestors. No fixed trip/depth limit or native recursion.

use super::{BodyFacts, scans};
use hd_tir::ir::{Body, NONE, Nest, PrimOp, Ref, Tag, Topology};
use hd_types::{Prim, Ty};

pub struct Index<'a> {
    body: &'a Body,
    facts: BodyFacts,
    /// The build's Wasm target, whose width a `usize` literal has.
    target: hd_base::WasmTarget,
}

/// Iteration ordinals and the actual reads to substitute when copying.
/// The final header visit still executes; its reads have ordinal `trips`.
pub struct Trip {
    pub at: u32,
    pub trips: u32,
    /// Read trips minus the ordinal for a countdown.
    pub descending: bool,
    pub test: u32,
    pub exits_on_true: bool,
    /// A header may route its exit through a constructor and a later
    /// switch. Its final visit necessarily takes this arm of that switch.
    pub terminal: Option<(u32, u32)>,
    /// Each read is before (+0) or after (+1) the mandatory increment.
    pub reads: Vec<(u32, u32)>,
}

impl<'a> Index<'a> {
    pub fn new(body: &'a Body, target: hd_base::WasmTarget) -> Self {
        let facts = BodyFacts::new(body);
        // Eagerly share this once, rather than build it at the first query
        // and accidentally charge a per-loop certificate for a body census.
        facts.counters(body);
        Self {
            body,
            facts,
            target,
        }
    }

    pub fn into_parts(self) -> (Topology, Nest) {
        (self.facts.topo, self.facts.nest)
    }

    // Cost: only direct statements of this innermost loop are
    // scanned. The guard and both constructor transfers are unique.
    // A value-producing scope can route its failure through a Match.
    // Keep the complete match (including loans and both arms) in each
    // copy. Prove only that the final header transfers out of the loop.
    fn matched_exit(&self, l: u32, exit: u32, arm: u32, m: usize) -> Option<Route> {
        let b = self.body;
        let f = &self.facts;
        let top = &f.topo;
        let root = b.data[l as usize][0];
        let [value, arms] = b.data[m];
        let scope = row(value, b.len())?;
        let [join, suites] = b.data[scope];
        if b.tags[scope] != Tag::Scope
            || top.blk[scope] != root
            || top.blk[m] != root
            || !b.record(suites).is_empty()
            || b.data[join as usize][1] != NONE
            || f.sets.breaks[join as usize] != 2
            || !f.nest.dominates(top, value, hd_tir::ir::u32_of(m))
            || b.record(b.data[arm as usize][0]).last() != Some(&exit)
        {
            return None;
        }
        let &[decision, first, second] = b.record(arms) else {
            return None;
        };
        let &[yes, no, switch, end] = b.record(b.data[decision as usize][0]) else {
            return None;
        };
        if b.tags[end as usize] != Tag::Block
            || !b.record(b.data[end as usize][0]).is_empty()
            || b.tags[switch as usize] != Tag::SwitchTag
            || b.data[switch as usize][0] != value
        {
            return None;
        }
        let &[tag, left, right] = b.record(b.data[switch as usize][1]) else {
            return None;
        };
        if (left, right) != (yes, no) {
            return None;
        }
        let items = b.record(b.data[join as usize][0]);
        let &other = items.last()?;
        let case = |transfer: u32| {
            let [label, v] = b.data[transfer as usize];
            if b.tags[transfer as usize] != Tag::Break || b.label_inst[label as usize] != join {
                return None;
            }
            let ctor = row(v, b.len())?;
            (b.tags[ctor] == Tag::NewVariant).then_some(b.data[ctor][0])
        };
        let success = case(other)?;
        let test = items
            .iter()
            .copied()
            .find(|&i| b.tags[i as usize] == Tag::If)?;
        let (block, exits) = match *b.record(b.data[test as usize][1]) {
            [a, NONE] if a != NONE => (a, true),
            [NONE, a] if a != NONE => (a, false),
            _ => return None,
        };
        let &transfer = b.record(b.data[block as usize][0]).last()?;
        let fail = case(transfer)?;
        if (fail == tag) == (success == tag) {
            return None;
        }
        let selected = if fail == tag { left } else { right };
        let &jump = b.record(b.data[selected as usize][0]).last()?;
        if b.tags[jump as usize] != Tag::ToArm
            || [first, second].get(b.data[jump as usize][0] as usize) != Some(&arm)
        {
            return None;
        }
        // No alternate control flow may skip either transfer.
        for path in [arm, block, selected] {
            if b.record(b.data[path as usize][0])
                .iter()
                .rev()
                .skip(1)
                .any(|&i| !matches!(b.tags[i as usize], Tag::LoanClose | Tag::NewVariant))
            {
                return None;
            }
        }
        Some(Route {
            test,
            exits,
            transfer,
            join,
            exit_arm: arm,
            other,
        })
    }

    // Inlining can leave an exit as a constructor stored before a
    // scope transfer, then a switch on the scope's forwarded result.
    // Follow that single edge only. All effects stay in the copied TIR.
    fn continuation(&self, l: u32) -> Option<Route> {
        let b = self.body;
        let f = &self.facts;
        let top = &f.topo;
        let counters = f.counters(b);
        let root = b.data[l as usize][0];
        let mut breaks = f.nest.own(l).iter().copied().filter(|&i| {
            scans(1);
            b.tags[i as usize] == Tag::Break && b.label_inst[b.data[i as usize][0] as usize] == l
        });
        let exit = breaks.next()?;
        if breaks.next().is_some() {
            return None;
        }
        let exit_arm = top.blk[exit as usize];
        let switch = top.owner[exit_arm as usize] as usize;
        if b.tags.get(switch) == Some(&Tag::Match) {
            return self.matched_exit(l, exit, exit_arm, switch);
        }
        if b.tags.get(switch) != Some(&Tag::SwitchTag)
            || top.blk[switch] != root
            || b.record(b.data[exit_arm as usize][0]) != [exit]
        {
            return None;
        }
        let [value, arms] = b.data[switch];
        let read = counters.source(value);
        let local = b.local_read(row(read, b.len())?)?.idx();
        if f.sets.referenced[local]
            || b.local_flags[local] & hd_tir::ir::local_flags::CAPTURED != 0
            || (!f.sets.empties[local].is_empty() && f.sets.empties[local] != [read])
        {
            return None;
        }
        let &[(store, ctor), (other, _)] = &f.sets.stores[local][..] else {
            return None;
        };
        let ctor = row(ctor, b.len())?;
        if b.tags[ctor] != Tag::NewVariant || top.loop_of[ctor] != l {
            return None;
        }
        let block = top.blk[store as usize];
        let test = top.owner[block as usize];
        if b.tags.get(test as usize) != Some(&Tag::If)
            || counters.scope_block[top.blk[test as usize] as usize] != root
            || b.data[top.blk[test as usize] as usize][1] != NONE
        {
            return None;
        }
        let &[new, set, transfer] = b.record(b.data[block as usize][0]) else {
            return None;
        };
        if new as usize != ctor || set != store || b.tags[transfer as usize] != Tag::Break {
            return None;
        }
        let join = b.label_inst[b.data[transfer as usize][0] as usize];
        if !f.nest.dominates(top, join, read)
            || f.nest.child_above(join, other).is_none()
            || !f.nest.dominates(top, test, other)
        {
            return None;
        }
        let exits = match b.record(b.data[test as usize][1]) {
            [yes, NONE] if *yes == block => true,
            [NONE, no] if *no == block => false,
            _ => return None,
        };
        let (&default, pairs) = b.record(arms).split_last()?;
        let selected = pairs
            .as_chunks::<2>()
            .0
            .iter()
            .find(|pair| pair[0] == b.data[ctor][0])
            .map_or(default, |pair| pair[1]);
        (selected == exit_arm).then_some(Route {
            test,
            exits,
            transfer,
            join,
            exit_arm,
            other,
        })
    }

    pub fn exact(&self, l: u32) -> Option<Trip> {
        let b = self.body;
        if b.tags.get(l as usize) != Some(&Tag::Loop) {
            return None;
        }
        let own = self.facts.nest.own(l);
        // Own lists partition the body. Reject a containing loop before
        // examining its descendants, so a deep nest remains linear.
        if own.iter().any(|&i| {
            scans(1);
            b.tags[i as usize] == Tag::Loop
        }) {
            return None;
        }
        let (guard, route) = match super::loop_guard(b, l) {
            Some(g @ (_, _, target)) if target == l => (g, None),
            _ => {
                let route = self.continuation(l)?;
                ((route.test, route.exits, route.join), Some(route))
            }
        };
        let (test, exits, _) = guard;
        if b.ty[test as usize] != Ty::VOID
            || self.facts.awaits[self.facts.topo.sub[l as usize] as usize]
        {
            return None;
        }
        let at = row(b.data[test as usize][0], b.len())?;
        if b.tags[at] != Tag::Prim {
            return None;
        }
        let &[a, z] = b.record(b.data[at][1]) else {
            return None;
        };
        // Bounds proofs may use a comparison implied by a conjunction.
        // An exact count cannot: require that the entire exiting test is
        // the comparison itself. A usize countdown taking the nonzero
        // edge can subtract one without wrapping.
        let (current, bound, descending) = match (PrimOp::from_u32(b.data[at][0])?, !exits) {
            (PrimOp::Lt, true) | (PrimOp::Ge, false) => (a, z, false),
            (PrimOp::Gt, true) | (PrimOp::Le, false) => (z, a, false),
            (PrimOp::Eq, false) | (PrimOp::Ne, true) if literal(b, z, self.target) == Some(0) => {
                (a, z, true)
            }
            (PrimOp::Eq, false) | (PrimOp::Ne, true) if literal(b, a, self.target) == Some(0) => {
                (z, a, true)
            }
            _ => return None,
        };
        if b.value_ty(current) != Some(Ty::prim(Prim::Usize)) {
            return None;
        }
        let step = if descending { PrimOp::Sub } else { PrimOp::Add };
        let ind = self.facts.recurrence(b, l, guard, [current, bound], step)?;
        if !descending && literal(b, ind.initial, self.target) != Some(0) {
            return None;
        }
        if let Some(route) = &route
            && !self
                .facts
                .nest
                .dominates(&self.facts.topo, ind.step, route.other)
        {
            return None;
        }
        let counters = self.facts.counters(b);
        let trips = u32::try_from(literal(
            b,
            if descending { ind.initial } else { ind.len },
            self.target,
        )?)
        .ok()?;
        let arms = b.record(b.data[ind.test as usize][1]);
        let exit = arms.get(usize::from(ind.outcome)).copied().unwrap_or(NONE);
        if b.data[b.data[l as usize][0] as usize][1] != NONE {
            return None;
        }
        let mut reads = Vec::new();
        for &i in own {
            scans(1);
            let tag = b.tags[i as usize];
            if matches!(tag, Tag::Loop | Tag::Continue) || tag.is_await() {
                return None;
            }
            if tag == Tag::Break {
                let &target = b.label_inst.get(b.data[i as usize][0] as usize)?;
                // Like Return, an enclosing exit cannot reach the
                // next copy. Regions preserves its original target.
                if target != l && !self.facts.nest.in_loop(target, l) {
                    continue;
                }
                if target == l {
                    let block = self.facts.topo.blk[i as usize];
                    if block != route.as_ref().map_or(exit, |r| r.exit_arm) {
                        // The other arm of a constant decision cannot
                        // exit. Preserve the decision and all effects.
                        let owner = self.facts.topo.owner[block as usize];
                        if owner == NONE || super::selected_arm(b, owner as usize)? == block {
                            return None;
                        }
                    }
                } else if let Some(route) = &route {
                    // Only the certified failure may jump past the
                    // increment. A transfer after it cannot bypass
                    // a future iteration's increment.
                    if i != route.transfer
                        && self.facts.nest.child_above(target, ind.step).is_some()
                        && !self.facts.nest.dominates(&self.facts.topo, ind.step, i)
                        && !self.facts.nest.dominates(&self.facts.topo, route.join, i)
                    {
                        return None;
                    }
                } else if !self
                    .facts
                    .nest
                    .dominates(&self.facts.topo, target, ind.step)
                    && !self.facts.nest.dominates(&self.facts.topo, ind.step, i)
                {
                    // An internal exit must rejoin before the update or
                    // be dominated by it. Neither can skip the step.
                    return None;
                }
            } else if tag == Tag::Read && counters.place(b, i) == Some(ind.current) {
                let after = self.facts.nest.dominates(&self.facts.topo, ind.step, i);
                // An early return can read the counter inside an arm
                // before the update. The read need not dominate the
                // update when its enclosing statement precedes it.
                let topo = &self.facts.topo;
                if !after && !self.facts.nest.dominates(topo, i, ind.step) {
                    let block = topo.blk[ind.step as usize];
                    let parent = self.facts.nest.child_above(block, i)?;
                    if topo.pos[parent as usize] >= topo.pos[ind.step as usize] {
                        return None;
                    }
                }
                reads.push((i, u32::from(after)));
            }
        }
        Some(Trip {
            at: l,
            trips,
            descending,
            test: ind.test,
            exits_on_true: !ind.outcome,
            terminal: route.and_then(|r| {
                let switch = self.facts.topo.owner[r.exit_arm as usize];
                (b.tags[switch as usize] == Tag::SwitchTag).then_some((switch, r.exit_arm))
            }),
            reads,
        })
    }
}

struct Route {
    test: u32,
    exits: bool,
    transfer: u32,
    join: u32,
    exit_arm: u32,
    other: u32,
}

fn row(value: u32, len: usize) -> Option<usize> {
    Ref(value)
        .as_inst()
        .map(|r| r.0 as usize)
        .filter(|&i| i < len)
}
fn literal(b: &Body, value: u32, target: hd_base::WasmTarget) -> Option<u64> {
    if value == NONE || value & Ref::CONST_BIT == 0 {
        return None;
    }
    let &(ty, bits) = b.consts.get((value & !Ref::CONST_BIT) as usize)?;
    (ty == Ty::prim(Prim::Usize)).then_some(bits & target.usize_max())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Callee, NONE, ReadMode, TirBuilder};
    use hd_types::Ty;
    fn body(op: PrimOp, exits: bool, count: u64, captured: bool) -> (Body, u32, u32, u32) {
        fixture(op, exits, count, captured, 0, false, None)
    }
    fn fixture(
        op: PrimOp,
        exits: bool,
        count: u64,
        captured: bool,
        depth: usize,
        conditional: bool,
        outer: Option<bool>,
    ) -> (Body, u32, u32, u32) {
        let at = NodeIdx::NONE;
        let ty = Ty::prim(hd_types::Prim::Usize);
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let local = b.local(
            ty,
            Symbol::NONE,
            if captured {
                hd_tir::ir::local_flags::CAPTURED
            } else {
                0
            },
            at,
        );
        let zero = b.const_value(ty, 0);
        let one = b.const_value(ty, 1);
        let mut bound = b.const_value(ty, count);
        for _ in 0..depth {
            bound = b.coerce(hd_tir::ir::Coercion::Identity, NONE, bound, ty, at);
        }
        let observed = b.local(ty, Symbol::NONE, 0, at);
        let down = matches!(op, PrimOp::Eq | PrimOp::Ne);
        b.set(local, if down { bound } else { zero }, at);
        if captured {
            b.body_mut().cap_local.push(local);
            b.body_mut().cap_mode.push(hd_tir::ir::CaptureMode::Shared);
        }
        let lp = b.open_loop();
        let block = b.open_block();
        let outer_block = outer.map(|_| b.open_block());
        let before = b.get(local, ReadMode::Copy, ty, at);
        b.set(observed, before, at);
        let cond = b.prim(
            op as u32,
            &[before, if down { zero } else { bound }],
            Ty::BOOL,
            at,
        );
        let exit = b.open_block();
        b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, at);
        let exit = b.close_block(exit, None, Ty::NEVER, at);
        let arms = if exits {
            [exit, Ref(NONE)]
        } else {
            [Ref(NONE), exit]
        };
        let arms = b.refs_record(&arms);
        b.emit(Tag::If, cond.0, arms, Ty::VOID, at);
        let branch = conditional.then(|| b.open_block());
        let plus = b.prim(
            if down { PrimOp::Sub } else { PrimOp::Add } as u32,
            &[before, one],
            ty,
            at,
        );
        b.set(local, plus, at);
        if let Some(branch) = branch {
            let child = b.close_block(branch, None, Ty::VOID, at);
            let arms = b.refs_record(&[child, Ref(NONE)]);
            b.emit(Tag::If, cond.0, arms, Ty::VOID, at);
        }
        let after = b.get(local, ReadMode::Copy, ty, at);
        if let (Some(bit), Some(inner)) = (outer, outer_block) {
            let live = b.close_block(inner, None, Ty::VOID, at);
            let dead = b.open_block();
            b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, at);
            let dead = b.close_block(dead, None, Ty::VOID, at);
            let arms = b.refs_record(&[live, dead]);
            let cond = b.const_value(Ty::BOOL, u64::from(bit));
            b.emit(Tag::If, cond.0, arms, Ty::VOID, at);
        }
        let block = b.close_block(block, None, Ty::VOID, at);
        let lp = b.close_loop(lp, block, Ty::VOID, at);
        let root = b.close_block(root, None, Ty::VOID, at);
        (
            b.finish_tolerating(root, &[], &[]).expect("valid test TIR"),
            lp.0,
            before.0,
            after.0,
        )
    }

    #[test]
    fn indexed_trip_queries_do_not_rebuild_body_facts() {
        let (b, l, _, _) = body(PrimOp::Lt, false, 9, false);
        let index = Index::new(&b, hd_base::WasmTarget::Wasm32);
        let mut measurements = Vec::new();
        for width in [100, 1000] {
            let ((), work) = super::super::count_scans(|| {
                for _ in 0..width {
                    assert_eq!(index.exact(l).unwrap().trips, 9);
                }
            });
            assert!(work > 0);
            measurements.push(work);
        }
        assert_eq!(measurements[1], 10 * measurements[0]);
    }

    #[test]
    fn exact_trip_preserves_polarity_and_before_after_values() {
        for (op, exits) in [
            (PrimOp::Lt, false),
            (PrimOp::Ge, true),
            (PrimOp::Eq, true),
            (PrimOp::Ne, false),
        ] {
            for count in [0, 1, 19, u64::from(u32::MAX)] {
                let (b, l, before, after) = body(op, exits, count, false);
                let trip = Index::new(&b, hd_base::WasmTarget::Wasm32)
                    .exact(l)
                    .expect("exact induction");
                assert_eq!(u64::from(trip.trips), count);
                assert_eq!(trip.descending, matches!(op, PrimOp::Eq | PrimOp::Ne));
                assert!(trip.reads.contains(&(before, 0)));
                assert!(trip.reads.contains(&(after, 1)));
            }
        }
        for (op, exits, captured) in [
            (PrimOp::Le, false, false),
            (PrimOp::Lt, true, false),
            (PrimOp::Lt, false, true),
        ] {
            let (b, l, _, _) = body(op, exits, 3, captured);
            assert!(
                Index::new(&b, hd_base::WasmTarget::Wasm32)
                    .exact(l)
                    .is_none()
            );
        }
    }

    #[test]
    fn countdown_rejects_reversed_subtraction_and_a_nonzero_exit() {
        for wrong_step in [true, false] {
            let (mut b, l, _, _) = body(PrimOp::Eq, true, 3, false);
            let target = if wrong_step { PrimOp::Sub } else { PrimOp::Eq };
            let i = (0..b.len())
                .find(|&i| b.tags[i] == Tag::Prim && PrimOp::from_u32(b.data[i][0]) == Some(target))
                .expect("fixture operator");
            let mut pair = b.record(b.data[i][1]).to_vec();
            if wrong_step {
                pair.reverse();
            } else {
                pair[1] = pair[0];
            }
            b.data[i][1] = b.push_record(&pair);
            assert!(
                Index::new(&b, hd_base::WasmTarget::Wasm32)
                    .exact(l)
                    .is_none()
            );
        }
    }

    #[test]
    fn alias_chains_are_linear_and_do_not_limit_the_count() {
        for depth in [100, 1000] {
            let (b, l, ..) = fixture(PrimOp::Lt, false, 4, false, depth, false, None);
            let (index, work) =
                super::super::count_scans(|| Index::new(&b, hd_base::WasmTarget::Wasm32));
            assert!(work <= 24 * b.len() as u64, "{work}");
            assert_eq!(index.exact(l).unwrap().trips, 4);
        }
    }
    #[test]
    fn literal_outer_condition_controls_which_exit_counts() {
        for bit in [true, false] {
            let (b, l, ..) = fixture(PrimOp::Ge, true, 1, false, 0, false, Some(bit));
            assert_eq!(
                Index::new(&b, hd_base::WasmTarget::Wasm32)
                    .exact(l)
                    .map(|t| t.trips),
                bit.then_some(1)
            );
        }
    }
    #[test]
    fn conditional_step_is_not_a_counted_loop() {
        let (b, l, ..) = fixture(PrimOp::Lt, false, 4, false, 0, true, None);
        assert!(
            Index::new(&b, hd_base::WasmTarget::Wasm32)
                .exact(l)
                .is_none()
        );
    }
    fn fields(
        width: usize,
        depth: usize,
        escape: bool,
        snapshot: bool,
        dynamic: bool,
    ) -> (Body, Vec<(u32, u32, u32)>, u32) {
        use hd_tir::ir::{Place, PlaceRoot, Proj, local_flags, ref_word};
        use hd_types::InternPool;
        let pool = InternPool::new();
        let ty = Ty::prim(hd_types::Prim::Usize);
        let tuple = pool.product(pool.list(&vec![ty; width]), None);
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(2), BodyKind::Fn);
        let root = b.open_block();
        let zero = b.const_value(ty, 0);
        let one = b.const_value(ty, 1);
        let mut bound = if dynamic {
            let parameter = b.local(ty, Symbol::NONE, local_flags::PARAM, at);
            b.get(parameter, ReadMode::Copy, ty, at)
        } else {
            b.const_value(ty, 19)
        };
        let bound_source = bound.0;
        for _ in 0..depth {
            bound = b.coerce(hd_tir::ir::Coercion::Identity, NONE, bound, ty, at);
        }
        let values = b.refs_record(&vec![zero; width]);
        let made = b.emit(Tag::NewTuple, NONE, values, tuple, at);
        let local = b.local(tuple, Symbol::NONE, local_flags::ASSIGNED, at);
        b.set(local, made, at);
        let mut loops = Vec::new();
        for member in 0..width {
            let place = b.place(&Place {
                root: PlaceRoot::Local(local),
                proj: vec![Proj::Field(hd_tir::ir::u32_of(member))],
            });
            if escape {
                b.emit(
                    Tag::Ref,
                    place,
                    ref_word::LOCAL | ref_word::MUT,
                    pool.reference(ty, true, false),
                    at,
                );
            }
            let saved = snapshot.then(|| b.emit(Tag::Read, place, ReadMode::Copy as u32, ty, at));
            let lp = b.open_loop();
            let block = b.open_block();
            let before = b.emit(Tag::Read, place, ReadMode::Copy as u32, ty, at);
            let condition = b.prim(PrimOp::Ge as u32, &[before, bound], Ty::BOOL, at);
            let exit = b.open_block();
            b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, at);
            let exit = b.close_block(exit, None, Ty::NEVER, at);
            let arms = b.refs_record(&[exit, Ref(NONE)]);
            b.emit(Tag::If, condition.0, arms, Ty::VOID, at);
            let next = b.prim(PrimOp::Add as u32, &[saved.unwrap_or(before), one], ty, at);
            b.emit(Tag::Store, place, next.0, Ty::VOID, at);
            let after = b.emit(Tag::Read, place, ReadMode::Copy as u32, ty, at);
            let block = b.close_block(block, None, Ty::VOID, at);
            let lp = b.close_loop(lp, block, Ty::VOID, at);
            loops.push((lp.0, before.0, after.0));
        }
        let root = b.close_block(root, None, Ty::VOID, at);
        (
            b.finish_tolerating(root, &[], &[]).unwrap(),
            loops,
            bound_source,
        )
    }

    #[test]
    fn scalar_fields_share_the_place_proof_and_preserve_read_phase() {
        let (b, loops, _) = fields(3, 12, false, false, false);
        let index = Index::new(&b, hd_base::WasmTarget::Wasm32);
        for (lp, before, after) in loops {
            let trip = index.exact(lp).expect("field induction");
            assert_eq!(trip.trips, 19);
            assert!(trip.reads.contains(&(before, 0)));
            assert!(trip.reads.contains(&(after, 1)));
        }
        for (escape, snapshot) in [(true, false), (false, true)] {
            let (b, loops, _) = fields(1, 0, escape, snapshot, false);
            assert!(
                Index::new(&b, hd_base::WasmTarget::Wasm32)
                    .exact(loops[0].0)
                    .is_none()
            );
        }
    }

    #[test]
    fn folded_handle_length_reaches_literal_through_shared_aliases() {
        let (b, loops, _) = fields(1, 100, false, false, false);
        assert_eq!(
            Index::new(&b, hd_base::WasmTarget::Wasm32)
                .exact(loops[0].0)
                .unwrap()
                .trips,
            19
        );
        let (b, loops, _) = fields(1, 100, false, false, true);
        assert!(
            Index::new(&b, hd_base::WasmTarget::Wasm32)
                .exact(loops[0].0)
                .is_none()
        );
    }

    #[test]
    fn shared_field_width_and_alias_depth_have_linear_counted_work() {
        let mut previous = None;
        for n in [100, 1000] {
            let (b, loops, _) = fields(n, n, false, false, false);
            let ((), work) = super::super::count_scans(|| {
                let index = Index::new(&b, hd_base::WasmTarget::Wasm32);
                for &(lp, _, _) in &loops {
                    assert_eq!(index.exact(lp).unwrap().trips, 19);
                }
            });
            assert!(
                work > 0 && work <= 64 * b.len() as u64,
                "{n}: {work} / {}",
                b.len()
            );
            if let Some(old) = previous {
                assert!(work <= old * 11, "{old} -> {work}");
            }
            previous = Some(work);
        }
    }
    #[derive(Clone, Copy)]
    enum RouteChange {
        Good,
        Countdown,
        WrongTag,
        ExtraStore,
        Escape,
        ConditionalStep,
        Snapshot,
    }

    fn routed_fixture(depth: usize, change: RouteChange) -> (Body, u32) {
        use hd_tir::ir::{Coercion, Providers, local_flags, ref_word};
        let at = NodeIdx::NONE;
        let ty = Ty::prim(hd_types::Prim::Usize);
        // An opaque test enum is sufficient for the structural route proof.
        let enum_ty = Ty::BOOL; // Opaque to this proof, as known_variant tests::ENUM.
        let mut b = TirBuilder::new(DefId::from_raw(90), BodyKind::Fn);
        let root = b.open_block();
        let counter = b.local(ty, Symbol::NONE, local_flags::ASSIGNED, at);
        let result = b.local(enum_ty, Symbol::NONE, local_flags::ASSIGNED, at);
        let zero = b.const_value(ty, 0);
        let one = b.const_value(ty, 1);
        let down = matches!(change, RouteChange::Countdown);
        b.set(counter, if down { one } else { zero }, at);
        let saved =
            matches!(change, RouteChange::Snapshot).then(|| b.get(counter, ReadMode::Copy, ty, at));
        let lp = b.open_loop();
        let loop_body = b.open_block();
        let effect = |b: &mut TirBuilder, id| {
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(id),
                    targs: hd_types::TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                at,
            );
        };
        let label = hd_tir::ir::u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let scope = b.open_scope();
        let inner = b.open_block();
        let current = b.get(counter, ReadMode::Copy, ty, at);
        let cond = if down {
            b.prim(PrimOp::Eq as u32, &[zero, current], Ty::BOOL, at)
        } else {
            b.prim(PrimOp::Ge as u32, &[current, one], Ty::BOOL, at)
        };
        let fail = b.open_block();
        let empty = b.refs_record(&[]);
        let none = b.emit(Tag::NewVariant, 0, empty, enum_ty, at);
        b.set(result, none, at);
        b.emit(Tag::Break, label, NONE, Ty::NEVER, at);
        let fail = b.close_block(fail, None, Ty::NEVER, at);
        let arms = b.refs_record(&[fail, Ref(NONE)]);
        b.emit(Tag::If, cond.0, arms, Ty::VOID, at);
        let update = matches!(change, RouteChange::ConditionalStep).then(|| b.open_block());
        let op = if down { PrimOp::Sub } else { PrimOp::Add };
        let next = b.prim(op as u32, &[saved.unwrap_or(current), one], ty, at);
        b.set(counter, next, at);
        if let Some(update) = update {
            let update = b.close_block(update, None, Ty::VOID, at);
            let arms = b.refs_record(&[update, Ref(NONE)]);
            b.emit(Tag::If, cond.0, arms, Ty::VOID, at);
        }
        let empty = b.refs_record(&[]);
        let some = b.emit(Tag::NewVariant, 1, empty, enum_ty, at);
        b.set(result, some, at);
        let inner = b.close_block(inner, None, Ty::VOID, at);
        b.body_mut().label_inst[label as usize] = inner.0;
        b.close_scope(scope, inner, Ty::VOID, at);
        // This effect must remain after the scope, including on the final visit.
        effect(&mut b, 9001);
        if matches!(change, RouteChange::ExtraStore) {
            let empty = b.refs_record(&[]);
            let overwrite = b.emit(Tag::NewVariant, 1, empty, enum_ty, at);
            b.set(result, overwrite, at);
        }
        if matches!(change, RouteChange::Escape) {
            b.emit(
                Tag::Ref,
                hd_tir::ir::place::BARE_LOCAL | result.raw(),
                ref_word::LOCAL | ref_word::MUT,
                hd_types::InternPool::new().reference(enum_ty, true, false),
                at,
            );
        }
        let mut value = b.get(result, ReadMode::Move, enum_ty, at);
        for _ in 0..depth {
            value = b.coerce(Coercion::Identity, NONE, value, enum_ty, at);
        }
        let exit = b.open_block();
        b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, at);
        let exit = b.close_block(exit, None, Ty::NEVER, at);
        let key = u32::from(matches!(change, RouteChange::WrongTag));
        let arms = b.body_mut().push_record(&[key, exit.0, NONE]);
        b.emit(Tag::SwitchTag, value.0, arms, Ty::VOID, at);
        effect(&mut b, 9002);
        let block = b.close_block(loop_body, None, Ty::VOID, at);
        let lp = b.close_loop(lp, block, Ty::VOID, at);
        let root = b.close_block(root, None, Ty::VOID, at);
        (
            b.finish_tolerating(root, &[], &[22])
                .expect("structural route fixture"),
            lp.0,
        )
    }

    #[test]
    fn routed_constructor_exit_proves_trip_and_retains_continuation_effects() {
        for direction in [RouteChange::Good, RouteChange::Countdown] {
            let (mut b, lp) = routed_fixture(4, direction);
            assert_eq!(
                Index::new(&b, hd_base::WasmTarget::Wasm32)
                    .exact(lp)
                    .expect("routed exit")
                    .trips,
                1
            );
            assert!(crate::unroll::run(&mut b, hd_base::WasmTarget::Wasm32).expect("copy route"));
            assert!(!b.tags.contains(&Tag::Loop));
            let effects = (0..b.len())
                .filter(|&i| {
                    b.tags[i] == Tag::Call
                        && matches!(b.callee(i),
        Some(Callee::Item { def, .. }) if def == DefId::from_raw(9001))
                })
                .count();
            assert_eq!(
                effects, 2,
                "continuation effect retained in ordinary and final copy"
            );
            let after = (0..b.len()).filter(|&i| b.tags[i] == Tag::Call &&
            matches!(b.callee(i), Some(Callee::Item {def,..}) if def == DefId::from_raw(9002))).count();
            assert_eq!(after, 1, "the final exit skips the rest of the body");
        }
    }

    #[test]
    fn routed_exit_rejects_wrong_tag_mutation_escape_and_nonrecurrences() {
        for change in [
            RouteChange::WrongTag,
            RouteChange::ExtraStore,
            RouteChange::Escape,
            RouteChange::ConditionalStep,
            RouteChange::Snapshot,
        ] {
            let (b, lp) = routed_fixture(3, change);
            assert!(
                Index::new(&b, hd_base::WasmTarget::Wasm32)
                    .exact(lp)
                    .is_none()
            );
        }
    }

    #[test]
    fn routed_forwarded_value_work_is_linear_in_depth() {
        let mut previous = None;
        for depth in [100, 1000] {
            let (b, lp) = routed_fixture(depth, RouteChange::Good);
            let ((), work) = super::super::count_scans(|| {
                let index = Index::new(&b, hd_base::WasmTarget::Wasm32);
                assert_eq!(index.exact(lp).expect("deep route").trips, 1);
            });
            assert!(work > 0 && work <= 128 * b.len() as u64, "{depth}: {work}");
            if let Some(old) = previous {
                assert!(work <= old * 11, "{old} -> {work}");
            }
            previous = Some(work);
        }
    }
}
