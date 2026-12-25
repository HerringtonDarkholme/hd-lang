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

use super::{BodyFacts, Counter, Induction, init_and_step, scans};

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
        let [_, arms] = b.data[test as usize];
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
            current,
            initial,
            step,
            test,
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
