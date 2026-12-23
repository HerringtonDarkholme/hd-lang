//! Unit inductions over scalar places for sign and bound proofs (#3003).
//!
//! LLVM `IndVarSimplify` follows `ScalarEvolution`'s recurrence and checks uses of
//! the actual induction value. Here storage stays in TIR: one shared immutable
//! aggregate census and local stores name a scalar place, and a fixed set of queries
//! identifies its initializer and unit step. The strict continuing edge
//! proves that the increment cannot wrap. No loop is executed.
//!
//! Cost: one shared field census and one SSA alias pass, O(rows + place words +
//! operands). A place/loop certificate checks fixed indexed facts with existing
//! dominance queries; read queries return a word, never copy a vector of reads.
//! No fixed point, depth/fuel cap, or input-controlled native recursion.

use hd_tir::ir::FieldStores;
use hd_tir::ir::{Body, NONE, PrimOp, Ref, Tag};
use hd_types::{Prim, Ty};

use super::{BodyFacts, Counter, Induction, induction_guard, init_and_step, scans};

/// Exactly one scalar member of local storage, never a slot or a dereference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Field {
    pub local: u32,
    pub member: u32,
}

type Definition = (u32, u32);

impl BodyFacts {
    pub(super) fn counters(&self, b: &Body) -> &Counters {
        self.counters.get_or_init(|| Counters::new(b, self))
    }

    /// The sole increment executes only on the strict continuing edge.
    /// The old value is below a same-width integer, so adding one cannot wrap.
    pub(super) fn induction_of(&self, b: &Body, l: u32) -> Option<Induction> {
        if self.awaits[self.topo.sub[l as usize] as usize] {
            return None;
        }
        let (test, pair, exits, target) = induction_guard(b, l, &self.conditions)?;
        self.recurrence(b, l, (test, exits, target), pair, PrimOp::Add)
    }

    pub(super) fn recurrence(
        &self,
        b: &Body,
        l: u32,
        (test, exits, target): (u32, bool, u32),
        [cur, end]: [u32; 2],
        operation: PrimOp,
    ) -> Option<Induction> {
        let read = row(cur, b.len())?;
        let ty = b.ty[read];
        if !integer(ty)
            || b.value_ty(end) != Some(ty)
            || self.topo.loop_of[read] != l
            || !self.nest.dominates(&self.topo, cur, test)
        {
            return None;
        }
        let counters = self.counters(b);
        let current = counters.place(b, cur)?;
        let [(initialize, initial), (step, value)] = counters.definitions(b, self, l, current)?;
        let initial = counters.source(initial);
        let increment = counters.source(value);
        let add = row(increment, b.len())?;
        if self.nest.in_loop(initialize, l)
            || !self.nest.dominates(&self.topo, initialize, l)
            || self.topo.loop_of[step as usize] != l
            || b.value_ty(initial) != Some(ty)
            || b.tags[add] != Tag::Prim
            || b.ty[add] != ty
            || PrimOp::from_u32(b.data[add][0]) != Some(operation)
        {
            return None;
        }
        let &[a, c] = b.record(b.data[add][1]) else {
            return None;
        };
        scans(2);
        let [a, c] = [counters.source(a), counters.source(c)];
        let before = if is_one(b, c, ty) {
            a
        } else if operation == PrimOp::Add && is_one(b, a, ty) {
            c
        } else {
            return None;
        };
        if counters.place(b, before) != Some(current)
            || self.topo.loop_of[before as usize] != l
            || !self.nest.dominates(&self.topo, before, increment)
            || !self.nest.dominates(&self.topo, increment, step)
        {
            return None;
        }
        // A failed comparison may break to an enclosing scope. Its exit
        // must bypass the update, even when that scope rejoins the loop.
        if target != l
            && (b.tags.get(target as usize) != Some(&Tag::Block)
                || self.nest.child_above(target, test).is_none()
                || self.nest.child_above(target, step).is_none())
        {
            return None;
        }
        let [cond, arms] = b.data[test as usize];
        let arm = b
            .record(arms)
            .get(usize::from(exits))
            .copied()
            .unwrap_or(NONE);
        let block = self.topo.blk[step as usize];
        let parent = *counters.scope_block.get(block as usize)?;
        if parent != b.data[l as usize][0] && (arm == NONE || parent != arm) {
            return None;
        }
        if !self.nest.dominates(&self.topo, test, step)
            && (arm == NONE || self.nest.child_above(arm, step).is_none())
        {
            return None;
        }
        Some(Induction {
            exit_block: (target != l).then_some(target),
            current,
            initial,
            step,
            increment,
            test,
            cond,
            outcome: !exits,
            len: counters.source(end),
        })
    }
}

/// Owned immutable indices, suitable for caching in `BodyFacts`. Rebuild after
/// modifying the body. The shared aggregate census is not reimplemented here.
pub(super) struct Counters {
    storage: FieldStores,
    sources: Vec<u32>,
    pub(super) scope_block: Vec<u32>,
}

impl Counters {
    pub fn new(body: &Body, facts: &BodyFacts) -> Self {
        let storage = FieldStores::with_nest(body, &facts.topo, &facts.nest, &mut || scans(1));
        let mut sources = Vec::with_capacity(body.len());
        for i in 0..body.len() {
            scans(1);
            let value = alias(body, facts, &storage, &sources, i).unwrap_or(hd_tir::ir::u32_of(i));
            sources.push(value);
        }
        // Collapse scope-only block parents once. This is an iterative memo
        // over a parent forest, not a scope walk for each field certificate.
        let mut scope_block = vec![NONE; body.len()];
        let mut done = vec![false; body.len()];
        for start in 0..body.len() {
            if body.tags[start] != Tag::Block || done[start] {
                continue;
            }
            let mut stack = Vec::new();
            let mut at = start;
            let result = loop {
                scans(1);
                if done[at] {
                    break scope_block[at];
                }
                done[at] = true;
                stack.push(at);
                let owner = facts.topo.owner[at] as usize;
                if owner >= body.len()
                    || (body.tags[owner] != Tag::Scope
                        && super::selected_arm(body, owner) != Some(hd_tir::ir::u32_of(at)))
                {
                    break hd_tir::ir::u32_of(at);
                }
                let parent = facts.topo.blk[owner];
                if parent == NONE {
                    break NONE;
                }
                at = parent as usize;
            };
            for block in stack {
                scope_block[block] = result;
            }
        }
        Self {
            storage,
            sources,
            scope_block,
        }
    }

    /// Analysis source, preserving a mutable field's actual snapshot read.
    pub fn source(&self, value: u32) -> u32 {
        self.sources.get(value as usize).copied().unwrap_or(value)
    }

    /// Storage identity belongs to the read itself. A later copy can
    /// refer back to that read through the source table.
    pub fn place(&self, body: &Body, value: u32) -> Option<Counter> {
        let i = row(value, body.len())?;
        if let Some(local) = body.local_read(i) {
            return self
                .storage
                .whole_unchanged(local.idx())
                .then_some(Counter::Local(local.idx()));
        }
        self.storage
            .field(i)
            .map(|(local, member)| Counter::Field(Field { local, member }))
    }

    /// Only storage lookup differs. Both forms return the defining
    /// statement and scalar operand for initialization and for update.
    fn definitions(
        &self,
        b: &Body,
        f: &BodyFacts,
        l: u32,
        place: Counter,
    ) -> Option<[Definition; 2]> {
        scans(1);
        match place {
            Counter::Local(k) => init_and_step(&f.sets.stores[k], |x| f.nest.in_loop(x, l)),
            Counter::Field(Field { local, member }) => {
                let (init, value) = self.storage.initializer(local as usize)?;
                let start = aggregate_field(b, &self.sources, value, member)?;
                Some([(init, start), self.storage.single_update(local, member)?])
            }
        }
    }
}

fn source(table: &[u32], value: u32) -> u32 {
    table.get(value as usize).copied().unwrap_or(value)
}

fn aggregate_field(body: &Body, table: &[u32], value: u32, field: u32) -> Option<u32> {
    let made = row(source(table, value), body.len())?;
    if !matches!(body.tags[made], Tag::NewStruct | Tag::NewTuple) {
        return None;
    }
    Some(source(
        table,
        *body.record(body.data[made][1]).get(field as usize)?,
    ))
}

fn alias(
    body: &Body,
    facts: &BodyFacts,
    storage: &FieldStores,
    table: &[u32],
    i: usize,
) -> Option<u32> {
    match body.tags[i] {
        Tag::Coerce if body.same_value_coercion(i) => Some(source(table, body.data[i][0])),
        Tag::Scope => Some(source(table, scope_value(body, facts, i)?)),
        Tag::Read => {
            if let Some(local) = body.local_read(i) {
                if !storage.whole_unchanged(local.idx()) {
                    return None;
                }
                let (_, initial) = storage.initializer(local.idx())?;
                // Analysis provenance, not permission to replace a
                // nondominating slot read with an SSA instruction.
                return Some(source(table, initial));
            }
            if let Some(value) = storage.reaching(i) {
                return Some(source(table, value));
            }
            let (base, hd_tir::ir::Step::Field(member)) = body.read_step(i)? else {
                return None;
            };
            aggregate_field(body, table, base, member)
        }
        _ => None,
    }
}

fn scope_value(body: &Body, facts: &BodyFacts, row: usize) -> Option<u32> {
    let block = body.data[row][0] as usize;
    if let Some(value) = body.wrapper_value(row) {
        return (facts.sets.breaks.get(block) == Some(&1)).then_some(value);
    }
    (body.record(body.data[row][1]).is_empty()
        && facts.sets.breaks.get(block) == Some(&0)
        && body.tags.get(block) == Some(&Tag::Block)
        && body.data[block][1] != NONE)
        .then_some(body.data[block][1])
}

fn row(value: u32, len: usize) -> Option<usize> {
    Ref(value)
        .as_inst()
        .map(|r| r.0 as usize)
        .filter(|&r| r < len)
}
fn is_one(body: &Body, value: u32, ty: Ty) -> bool {
    value & Ref::CONST_BIT != 0
        && body.consts.get((value & !Ref::CONST_BIT) as usize) == Some(&(ty, 1))
}
fn integer(ty: Ty) -> bool {
    matches!(
        Prim::ALL.get(ty.0 as usize),
        Some(
            Prim::I8
                | Prim::I16
                | Prim::I32
                | Prim::I64
                | Prim::U8
                | Prim::U16
                | Prim::U32
                | Prim::U64
                | Prim::Usize
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{
        BodyKind, Place, PlaceRoot, Proj, ReadMode, TirBuilder, local_flags, ref_word,
    };
    use hd_types::InternPool;

    #[derive(Clone, Copy, Debug)]
    enum StorageKind {
        Local,
        Field,
    }

    const KINDS: [StorageKind; 2] = [StorageKind::Local, StorageKind::Field];

    #[derive(Clone, Copy)]
    enum Change {
        None,
        ExitScope,
        RejoinBeforeStep,
        SiblingBorrow,
        FieldBorrow,
        WholeBorrow,
        Snapshot,
        Conditional,
        Inclusive,
        Negative,
        Nested,
    }

    struct Fixture {
        body: Body,
        loops: Vec<(u32, u32, u32)>,
        step: Vec<u32>,
        snapshot: Vec<u32>,
        item: Vec<u32>,
        remainder: Vec<u32>,
    }

    fn fixture(kind: StorageKind, width: usize, depth: usize, change: Change) -> Fixture {
        let at = NodeIdx::NONE;
        let ty = Ty::I32;
        let pool = InternPool::new();
        let range_ty = pool.product(pool.list(&[ty, ty]), None);
        let cursor_ty = pool.product(pool.list(&vec![ty; width + 1]), None);
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let parameter = b.local(ty, Symbol::NONE, local_flags::PARAM, at);
        let n = b.get(parameter, ReadMode::Copy, ty, at);
        let start = if matches!(change, Change::Negative) {
            u64::MAX
        } else {
            0
        };
        let zero = b.const_value(ty, start);
        let one = b.const_value(ty, 1);
        // The mutable record's initial field comes from a separate tuple;
        // its sibling upper bound remains a dynamic parameter.
        let parts = b.refs_record(&[zero, n]);
        let range_value = b.emit(Tag::NewTuple, NONE, parts, range_ty, at);
        let range = b.local(range_ty, Symbol::NONE, local_flags::ASSIGNED, at);
        b.set(range, range_value, at);
        let range_read = b.get(range, ReadMode::Copy, range_ty, at);
        let initial = b.field(range_read, 0, ReadMode::Copy, ty, at);
        let mut parts = vec![initial; width];
        parts.push(n);
        let words = b.refs_record(&parts);
        let made = b.emit(Tag::NewTuple, NONE, words, cursor_ty, at);
        let cursor = b.local(
            cursor_ty,
            Symbol::NONE,
            local_flags::ASSIGNED | local_flags::MUTATED,
            at,
        );
        b.set(cursor, made, at);
        let local_counters: Vec<_> = (0..width)
            .map(|_| {
                let local = b.local(
                    ty,
                    Symbol::NONE,
                    local_flags::ASSIGNED | local_flags::MUTATED,
                    at,
                );
                b.set(local, initial, at);
                local
            })
            .collect();
        if matches!(
            change,
            Change::FieldBorrow | Change::SiblingBorrow | Change::WholeBorrow
        ) {
            let proj = match change {
                Change::FieldBorrow => vec![Proj::Field(0)],
                Change::SiblingBorrow => vec![Proj::Field(hd_tir::ir::u32_of(width))],
                _ => vec![],
            };
            let place = match kind {
                StorageKind::Field => Place {
                    root: PlaceRoot::Local(cursor),
                    proj,
                },
                StorageKind::Local => Place::local(if matches!(change, Change::SiblingBorrow) {
                    parameter
                } else {
                    local_counters[0]
                }),
            };
            let word = b.place(&place);
            b.emit(
                Tag::Ref,
                word,
                ref_word::LOCAL | ref_word::MUT,
                pool.reference(
                    if matches!(kind, StorageKind::Field) && matches!(change, Change::WholeBorrow) {
                        cursor_ty
                    } else {
                        ty
                    },
                    true,
                    false,
                ),
                at,
            );
        }
        let mut loops = Vec::new();
        let mut step_rows = Vec::new();
        let mut snapshots = Vec::new();
        let mut items = Vec::new();
        let mut remainders = Vec::new();
        for field in 0..width {
            let word = b.place(&match kind {
                StorageKind::Field => Place {
                    root: PlaceRoot::Local(cursor),
                    proj: vec![Proj::Field(hd_tir::ir::u32_of(field))],
                },
                StorageKind::Local => Place::local(local_counters[field]),
            });
            let preheader = matches!(change, Change::Snapshot)
                .then(|| b.emit(Tag::Read, word, ReadMode::Copy as u32, ty, at));
            let looping = b.open_loop();
            let block = b.open_block();
            let mut wrapper =
                matches!(change, Change::ExitScope | Change::RejoinBeforeStep).then(|| {
                    let label = hd_tir::ir::u32_of(b.body_mut().label_inst.len());
                    b.body_mut().label_inst.push(NONE);
                    (label, b.open_scope(), b.open_block())
                });
            let current = b.emit(Tag::Read, word, ReadMode::Copy as u32, ty, at);
            let op = if matches!(change, Change::Inclusive) {
                PrimOp::Gt
            } else {
                PrimOp::Ge
            };
            let condition = b.prim(op as u32, &[current, n], Ty::BOOL, at);
            let exit = b.open_block();
            let transfer = wrapper.as_ref().map_or(looping.0.raw(), |w| w.0);
            b.emit(Tag::Break, transfer, NONE, Ty::NEVER, at);
            let exit = b.close_block(exit, None, Ty::NEVER, at);
            let arms = b.refs_record(&[exit, Ref(NONE)]);
            b.emit(Tag::If, condition.0, arms, Ty::VOID, at);
            if matches!(change, Change::RejoinBeforeStep)
                && let Some((label, scope, inner)) = wrapper.take()
            {
                let inner = b.close_block(inner, None, Ty::VOID, at);
                b.body_mut().label_inst[label as usize] = inner.0;
                b.close_scope(scope, inner, Ty::VOID, at);
            }
            let nested = matches!(change, Change::Nested).then(|| (b.open_loop(), b.open_block()));
            let scopes: Vec<_> = (0..depth)
                .map(|_| (b.open_scope(), b.open_block()))
                .collect();
            let conditional = matches!(change, Change::Conditional).then(|| b.open_block());
            let before =
                preheader.unwrap_or_else(|| b.emit(Tag::Read, word, ReadMode::Copy as u32, ty, at));
            snapshots.push(before.0);
            let saved = b.local(
                ty,
                Symbol::NONE,
                local_flags::SHORT | local_flags::ASSIGNED,
                at,
            );
            b.set(saved, before, at);
            let from_slot = b.get(saved, ReadMode::Copy, ty, at);
            // A scalar scope value supplies the increment through the same
            // ordinary wrapper used by an inlined scalar conversion.
            let scalar_scope = b.open_scope();
            let scalar = b.open_block();
            let scalar = b.close_block(scalar, Some(one), ty, at);
            let step_one = b.close_scope(scalar_scope, scalar, ty, at);
            let add = b.prim(PrimOp::Add as u32, &[from_slot, step_one], ty, at);
            let step = b.emit(Tag::Store, word, add.0, Ty::VOID, at);
            step_rows.push(step.0);
            let item = b.local(ty, Symbol::NONE, local_flags::ASSIGNED, at);
            let saved_value = b.get(saved, ReadMode::Copy, ty, at);
            b.set(item, saved_value, at);
            let read_item = b.get(item, ReadMode::Copy, ty, at);
            items.push(read_item.0);
            let divisor = b.const_value(ty, 17);
            let rem = b.prim(PrimOp::Rem as u32, &[read_item, divisor], ty, at);
            remainders.push(rem.0);
            if let Some(conditional) = conditional {
                let child = b.close_block(conditional, None, Ty::VOID, at);
                let arms = b.refs_record(&[child, Ref(NONE)]);
                b.emit(Tag::If, condition.0, arms, Ty::VOID, at);
            }
            let mut tail = None;
            for (scope, block) in scopes.into_iter().rev() {
                let block = b.close_block(block, tail, Ty::VOID, at);
                tail = Some(b.close_scope(scope, block, Ty::VOID, at));
            }
            if let Some((nested, inner)) = nested {
                let inner = b.close_block(inner, tail, Ty::VOID, at);
                b.close_loop(nested, inner, Ty::VOID, at);
            }
            if let Some((label, scope, inner)) = wrapper {
                let inner = b.close_block(inner, tail, Ty::VOID, at);
                b.body_mut().label_inst[label as usize] = inner.0;
                tail = Some(b.close_scope(scope, inner, Ty::VOID, at));
            }
            let block = b.close_block(block, tail, Ty::VOID, at);
            let looping = b.close_loop(looping, block, Ty::VOID, at);
            loops.push((looping.0, current.0, n.0));
        }
        let root = b.close_block(root, None, Ty::VOID, at);
        let body = b
            .finish_tolerating(root, &[], &[])
            .expect("ruled out: fixture closes all scopes and defines all operands");
        Fixture {
            body,
            loops,
            step: step_rows,
            snapshot: snapshots,
            item: items,
            remainder: remainders,
        }
    }

    #[test]
    fn signed_induction_preserves_pre_step_alias_and_dynamic_bound() -> Result<(), String> {
        for kind in KINDS {
            let input = fixture(kind, 1, 2, Change::None);
            let facts = BodyFacts::new(&input.body);
            let counters = facts.counters(&input.body);
            let (loop_id, current, bound) = input.loops[0];
            let induction = facts
                .induction_of(&input.body, loop_id)
                .ok_or("expected unit induction")?;
            let add = counters.source(input.body.data[induction.step as usize][1]);
            assert!(is_one(
                &input.body,
                counters.source(input.body.record(input.body.data[add as usize][1])[1]),
                Ty::I32
            ));
            assert_eq!(
                input.body.consts[(induction.initial & !Ref::CONST_BIT) as usize],
                (Ty::I32, 0)
            );
            assert_eq!(induction.step, input.step[0]);
            assert_eq!(induction.len, counters.source(bound));
            assert_eq!(counters.source(input.item[0]), input.snapshot[0]);
            assert_ne!(
                counters.place(&input.body, input.item[0]),
                Some(induction.current),
                "a snapshot slot is different storage from the induction"
            );
            assert_eq!(
                counters.place(&input.body, counters.source(input.item[0])),
                Some(induction.current)
            );
            assert_eq!(
                counters.place(&input.body, current),
                Some(induction.current)
            );
            assert!(matches!(
                (kind, induction.current),
                (StorageKind::Local, Counter::Local(_)) | (StorageKind::Field, Counter::Field(_))
            ));
            assert_eq!(
                PrimOp::from_u32(input.body.data[input.remainder[0] as usize][0]),
                Some(PrimOp::Rem)
            );
            let mut body = input.body.clone();
            let facts = BodyFacts::new(&body);
            super::super::signs::run(&mut body, &facts, &super::super::tests::Facts, true, false);
            assert!(
                PrimOp::nonneg(body.data[input.remainder[0] as usize][0]),
                "{kind:?}: signed remainder uses the proven nonnegative snapshot"
            );
        }
        Ok(())
    }

    #[test]
    fn a_prefix_exit_protects_the_saved_index_only_up_to_the_join() -> Result<(), String> {
        for kind in KINDS {
            let input = fixture(kind, 1, 4, Change::ExitScope);
            let body = &input.body;
            let facts = BodyFacts::new(body);
            let lists = facts.lists(body, &super::super::tests::Facts, &|_| false);
            let (loop_id, before, _) = input.loops[0];
            let ind = facts
                .induction_of(body, loop_id)
                .ok_or("missing induction")?;
            let exit = ind.exit_block.ok_or("missing scope exit")?;
            let join = exit + 1;
            assert_eq!(body.tags[join as usize], Tag::Scope);
            assert!(!lists.guarded_by(&ind, before));
            assert!(lists.guarded_by(&ind, input.remainder[0]));
            assert!(lists.induction_index(&ind, input.item[0]));
            assert!(!lists.guarded_by(&ind, join));
            assert!(!lists.guarded_by(&ind, loop_id));
        }
        Ok(())
    }

    #[test]
    fn scope_exit_must_bypass_the_update() {
        for kind in KINDS {
            for (change, safe) in [(Change::ExitScope, true), (Change::RejoinBeforeStep, false)] {
                let mut input = fixture(kind, 1, 3, change);
                let facts = BodyFacts::new(&input.body);
                super::super::signs::run(
                    &mut input.body,
                    &facts,
                    &super::super::tests::Facts,
                    true,
                    false,
                );
                assert_eq!(
                    PrimOp::nonneg(input.body.data[input.remainder[0] as usize][0]),
                    safe,
                    "{kind:?}"
                );
            }
        }
    }

    #[test]
    fn negative_start_and_permitted_maximum_keep_signed_remainders() {
        for kind in KINDS {
            for change in [
                Change::Negative,
                Change::Inclusive,
                Change::Snapshot,
                Change::FieldBorrow,
            ] {
                let mut input = fixture(kind, 1, 1, change);
                let facts = BodyFacts::new(&input.body);
                super::super::signs::run(
                    &mut input.body,
                    &facts,
                    &super::super::tests::Facts,
                    true,
                    false,
                );
                assert!(
                    !PrimOp::nonneg(input.body.data[input.remainder[0] as usize][0]),
                    "{kind:?}"
                );
            }
        }
    }

    #[test]
    fn overlapping_borrows_and_noncurrent_steps_are_refused() {
        for kind in KINDS {
            for change in [
                Change::FieldBorrow,
                Change::WholeBorrow,
                Change::Snapshot,
                Change::Conditional,
                Change::Nested,
            ] {
                let input = fixture(kind, 1, 1, change);
                let facts = BodyFacts::new(&input.body);
                let (loop_id, _, _) = input.loops[0];
                assert!(
                    facts.induction_of(&input.body, loop_id).is_none(),
                    "{kind:?}"
                );
            }
        }
    }

    #[test]
    fn sibling_borrow_does_not_become_a_scalar_alias() {
        for kind in KINDS {
            let input = fixture(kind, 1, 1, Change::SiblingBorrow);
            let facts = BodyFacts::new(&input.body);
            let (loop_id, _, _) = input.loops[0];
            // A member's aggregate initializer is conservatively invalidated;
            // an unrelated local borrow does not touch the scalar counter.
            assert_eq!(
                facts.induction_of(&input.body, loop_id).is_some(),
                matches!(kind, StorageKind::Local)
            );
        }
    }

    #[test]
    fn many_counters_and_repeated_queries_do_not_rescan_siblings_or_copy_reads() {
        for kind in KINDS {
            let mut previous = None;
            for width in [100, 1000] {
                let input = fixture(kind, width, 20, Change::None);
                let facts = BodyFacts::new(&input.body);
                let (_, build) = super::super::count_scans(|| facts.counters(&input.body));
                assert!(
                    build <= 12 * input.body.len() as u64,
                    "{kind:?}: {build} / {}",
                    input.body.len()
                );
                let ((), queries) = super::super::count_scans(|| {
                    for &(loop_id, _, _) in &input.loops {
                        for _ in 0..10 {
                            assert!(
                                facts.induction_of(&input.body, loop_id).is_some(),
                                "{kind:?}"
                            );
                        }
                    }
                });
                assert!(queries <= 80 * width as u64, "{kind:?}: {queries}");
                if let Some(old) = previous {
                    assert!(
                        build + queries <= old * 11,
                        "{kind:?}: {build} + {queries} / {old}"
                    );
                }
                previous = Some(build + queries);
            }
        }
    }
}
