//! Sink a closed region of private stores to the original full copy.
//! The destination calculation (including growth), all loans, branches
//! and subsequent commits keep their positions. No pointer is speculated
//! across growth. Only already evaluated scalars and disjoint immutable bytes
//! may enter the producer. Its private scratch cannot be visible outside.
//! The source API requires full initialization before another use
//! (module.rt.string.write). The full copy therefore supplies room
//! for every producer write. A partial fill is not a valid source.
//! Disjoint candidate intervals bound all region walks by body size.

use super::{Kind, Memory, Scan, Transfer, analyze, origin};
use crate::ir::{
    Body, Callee, Coercion, NONE, PrimOp, Proj, Ref, Root, Tag, local_flags, local_words, u32_of,
};
use crate::own::{operands, reorder};
use hd_types::{Prim, Ty};
use std::ops::Range;

struct Plan {
    transfer: Transfer,
    rows: Range<usize>,
    parent: u32,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Value {
    #[default]
    Unknown,
    Scalar,
    Immutable,
    InputPointer,
    InputAddress,
    Pointer,
    Address,
}

struct Scratch {
    first: Vec<usize>,
    last: Vec<usize>,
    end: Vec<usize>,
    values: Vec<Value>,
    locals: Vec<Value>,
    into_room: bool,
}
impl Scratch {
    fn new(b: &Body) -> Self {
        let mut first = vec![b.len(); b.local_ty.len()];
        let mut last = vec![0; first.len()];
        let mut end = vec![0; b.len()];
        let mut ops = Vec::new();
        for i in 0..b.len() {
            local_words(b, i, &mut |l| {
                let l = l as usize;
                first[l] = first[l].min(i);
                last[l] = i;
            });
            operands(b, i, &mut ops);
            for op in &ops {
                end[op.value as usize] = i;
            }
        }
        for (l, flags) in b.local_flags.iter().enumerate() {
            if flags & (local_flags::PARAM | local_flags::CAPTURED) != 0 {
                last[l] = b.len();
            }
        }
        Self {
            into_room: false,
            first,
            last,
            end,
            values: vec![Value::Unknown; b.len()],
            locals: vec![Value::Unknown; b.local_ty.len()],
        }
    }

    fn plan(&mut self, b: &Body, s: &Scan, t: Transfer) -> Option<Plan> {
        let topo = &s.topology;
        let mut root = t.allocation;
        while let Some(&owner) = topo.owner.get(topo.blk[root] as usize) {
            if owner == NONE
                || owner as usize >= t.producer_base
                || s.scopes[owner as usize] != u32_of(root)
            {
                break;
            }
            root = owner as usize;
        }
        let parent = topo.blk[root];
        if parent == NONE || root >= t.producer_base || topo.loop_of[root] != topo.loop_of[t.copy] {
            return None;
        }
        let mut outer = t.copy;
        while topo.blk[outer] != parent {
            let owner = *topo.owner.get(topo.blk[outer] as usize)? as usize;
            if owner <= outer
                || b.tags.get(owner) != Some(&Tag::Scope)
                || topo.first[owner] as usize <= root
            {
                return None;
            }
            outer = owner;
        }
        let mut tail = (t.producer_base..t.length)
            .rev()
            .find(|&i| matches!(s.memory[i], Memory::Copy | Memory::Write))?;
        while topo.blk[tail] != parent {
            let owner = *topo.owner.get(topo.blk[tail] as usize)? as usize;
            if owner <= tail || owner >= t.length {
                return None;
            }
            tail = owner;
        }
        let rows = root + 1..tail + 1;
        if topo.pos[root] >= topo.pos[tail]
            || topo.pos[tail] >= topo.pos[outer]
            || !rows.contains(&t.producer_base)
        {
            return None;
        }
        let dst = b.call_args(t.copy)[0];
        self.into_room = s.room.get(dst as usize) == Some(&true);
        if b.value_ty(dst) != Some(Ty::prim(Prim::Usize))
            || b.value_ty(b.call_args(t.allocation)[0]) != Some(Ty::prim(Prim::Usize))
        {
            return None;
        }
        for i in rows.clone() {
            if b.tags[i] == Tag::Loop && topo.loop_of[i] != topo.loop_of[root] {
                return None;
            }
            if self.end[i] >= rows.end
                || topo.sub[i] != topo.sub[root]
                || (topo.first[i] as usize) < rows.start
            {
                return None;
            }
            let block = topo.blk[i];
            if block != parent && !rows.contains(&(block as usize)) {
                return None;
            }
            if b.tags[i] == Tag::Block && !rows.contains(&(topo.owner[i] as usize)) {
                // Folding can leave an empty block in the statement list
                // after its owner disappears. It has no executable edge,
                // result or label. A live arm must still move with its owner.
                let [statements, tail] = b.data[i];
                if topo.owner[i] != NONE
                    || topo.label_of[i] != NONE
                    || tail != NONE
                    || !b.record(statements).is_empty()
                {
                    return None;
                }
            }
            self.values[i] = self.check(b, s, t, i, &rows)?;
        }
        Some(Plan {
            transfer: t,
            rows,
            parent,
        })
    }

    fn input(&self, b: &Body, s: &Scan, v: u32, rows: &Range<usize>) -> Value {
        if rows.contains(&(v as usize)) {
            return self.values[v as usize];
        }
        if let Some(ty) = b.value_ty(v) {
            if Prim::ALL
                .get(ty.0 as usize)
                .is_some_and(|p| *p != Prim::String)
            {
                return Value::Scalar;
            }
            if ty == Ty::STRING
                && (Ref(v).as_inst().is_none()
                    || s.literals.get(v as usize) == Some(&true)
                    || (self.into_room && s.snapshots.get(v as usize) == Some(&true)))
            {
                return Value::Immutable;
            }
        }
        Value::Unknown
    }

    fn check(
        &mut self,
        b: &Body,
        s: &Scan,
        t: Transfer,
        i: usize,
        rows: &Range<usize>,
    ) -> Option<Value> {
        use Value::{Address, Immutable, InputAddress, InputPointer, Pointer, Scalar, Unknown};
        let [a, w] = b.data[i];
        let val = |v| {
            if let Some((k, Kind::Owner)) = origin(&s.facts, v)
                && s.allocations[k] == t.allocation
            {
                Scalar
            } else {
                self.input(b, s, v, rows)
            }
        };
        let local = |l: u32| {
            rows.contains(&self.first[l as usize]) && rows.contains(&self.last[l as usize])
        };
        let result = match b.tags[i] {
            Tag::Block if w == NONE => Unknown,
            // A plain tail is the only exit supplying this value. Meet both
            // arms below, never infer a scalar from one path or a label.
            Tag::Block if s.topology.label_of[i] == NONE && val(w) == Scalar => Scalar,
            Tag::Scope if b.record(w).is_empty() => val(s.scopes[i]),
            Tag::Break if rows.contains(&(*b.label_inst.get(a as usize)? as usize)) => Unknown,
            Tag::If if val(a) == Scalar => match b.record(w) {
                [yes, no] if *no != NONE && val(*yes) == Scalar && val(*no) == Scalar => Scalar,
                _ => Unknown,
            },
            Tag::Loop if terminating(b, s, i) => Unknown,
            Tag::Store => {
                let p = b.view(a);
                let l = p.local()?;
                if !p.whole() || !local(l) {
                    return None;
                }
                let value = val(w);
                let old = self.locals[l as usize];
                if value == Unknown || (old != Unknown && value != old) {
                    return None;
                }
                self.locals[l as usize] = value;
                Unknown
            }
            Tag::Read => {
                let p = b.view(a);
                let base = match p.root {
                    Root::Local(l) if local(l) => self.locals[l as usize],
                    Root::Value(v) | Root::Const(v) => val(v),
                    _ => return None,
                };
                if p.whole() {
                    base
                } else {
                    let mut steps = p.steps(b);
                    if steps.next() != Some(Proj::Field(0)) || steps.next().is_some() {
                        return None;
                    }
                    match base {
                        Pointer => Address,
                        InputPointer => InputAddress,
                        _ => return None,
                    }
                }
            }
            Tag::NewStruct => match b.record(w) {
                [v] if val(*v) == Address => Pointer,
                _ => return None,
            },
            Tag::Coerce if b.same_value_coercion(i) => val(a),
            Tag::Prim => {
                let op = PrimOp::from_u32(a)?;
                let args = b.record(w);
                match (op, args) {
                    (PrimOp::Add | PrimOp::Sub, [p, n])
                        if val(*p) == Address && val(*n) == Scalar =>
                    {
                        Address
                    }
                    (PrimOp::Div | PrimOp::Rem, [x, y])
                        if val(*x) == Scalar && unsigned(b, *x) && constant(b, *y)? != 0 =>
                    {
                        Scalar
                    }
                    (
                        PrimOp::Add
                        | PrimOp::Sub
                        | PrimOp::Mul
                        | PrimOp::Neg
                        | PrimOp::Conv
                        | PrimOp::Eq
                        | PrimOp::Ne
                        | PrimOp::Lt
                        | PrimOp::Le
                        | PrimOp::Gt
                        | PrimOp::Ge,
                        _,
                    ) if args.iter().all(|&v| val(v) == Scalar) => Scalar,
                    _ => return None,
                }
            }
            Tag::Call => match (s.memory[i], b.call_args(i)) {
                (Memory::Base, [_]) if i == t.producer_base => Pointer,
                (Memory::Base, [v]) if val(*v) == Immutable => InputPointer,
                (Memory::Length, [v]) if val(*v) == Immutable => Scalar,
                (Memory::Copy, [d, x, n])
                    if val(*d) == Address && val(*x) == InputAddress && val(*n) == Scalar =>
                {
                    Unknown
                }
                (Memory::Write, [d, rest @ ..])
                    if val(*d) == Address && rest.iter().all(|&v| val(v) == Scalar) =>
                {
                    Unknown
                }
                _ => return None,
            },
            _ => return None,
        };
        Some(result)
    }
}

fn unsigned(b: &Body, v: u32) -> bool {
    b.value_ty(v).is_some_and(|ty| {
        Prim::ALL
            .get(ty.0 as usize)
            .is_some_and(|p| p.is_unsigned())
    })
}
fn constant(b: &Body, v: u32) -> Option<u64> {
    (Ref(v).as_inst().is_none())
        .then(|| b.consts.get((v & !Ref::CONST_BIT) as usize).map(|x| x.1))?
}

// Unsigned division by a constant greater than one strictly decreases
// every positive input. A mandatory zero exit therefore bounds the loop
// by the bit width. No continue or inner exit may skip the update/test.
fn terminating(b: &Body, s: &Scan, i: usize) -> bool {
    let topo = &s.topology;
    let start = topo.first[i] as usize;
    let mut block = b.data[i][0];
    // Descend through unconditional branch wrappers.
    loop {
        let stmts = b.record(b.data[block as usize][0]);
        let Some(&branch) = stmts.iter().find(|&&x| b.tags[x as usize] != Tag::Block) else {
            return false;
        };
        let [test, arms] = b.data[branch as usize];
        if b.tags[branch as usize] != Tag::If {
            break;
        }
        let Some(taken) = constant(b, test) else {
            break;
        };
        let Some(&next) = b.record(arms).get(usize::from(taken == 0)) else {
            return false;
        };
        if next == NONE || next >= block {
            return false;
        }
        block = next;
    }
    let mut update = None;
    let mut exit = false;
    for j in start..i {
        let [a, w] = b.data[j];
        if matches!(b.tags[j], Tag::Loop | Tag::Continue)
            || (b.tags[j] == Tag::Break && b.label_inst[a as usize] != u32_of(i))
        {
            return false;
        }
        if topo.blk[j] != block {
            continue;
        }
        if b.tags[j] == Tag::Store {
            let Some((l, true)) = b.stored_local(j) else {
                return false;
            };
            if let Some((tracked, _)) = update {
                if tracked == l {
                    return false;
                }
                continue;
            }
            if let Some(v) = Ref(w).as_inst().map(|x| x.0 as usize)
                && b.tags[v] == Tag::Prim
                && PrimOp::from_u32(b.data[v][0]) == Some(PrimOp::Div)
                && let &[x, y] = b.record(b.data[v][1])
                && unsigned(b, x)
                && constant(b, y).is_some_and(|n| n > 1)
                && (start..j).contains(&(x as usize))
                && b.local_read(x as usize) == Some(l)
                && topo.blk[x as usize] == block
            {
                update = Some((l, j));
            }
        } else if b.tags[j] == Tag::If {
            let arms = b.record(w);
            if let Some((l, store)) = update
                && (store..j).contains(&(a as usize))
                && b.tags[a as usize] == Tag::Prim
                && PrimOp::from_u32(b.data[a as usize][0]) == Some(PrimOp::Eq)
                && let &[x, y] = b.record(b.data[a as usize][1])
                && constant(b, y) == Some(0)
                && (store..j).contains(&(x as usize))
                && b.local_read(x as usize) == Some(l)
                && topo.blk[x as usize] == block
                && let Some(&yes) = arms.first().filter(|&&v| v != NONE)
                && let &[branch] = b.record(b.data[yes as usize][0])
                && b.tags[branch as usize] == Tag::Break
            {
                exit = true;
            }
        }
    }
    let Some((tracked, at)) = update else {
        return false;
    };
    exit && !(start..i).any(|j| j != at && b.stored_local(j).is_some_and(|(l, _)| l == tracked))
}

/// Move proved private producers to their only full-copy site. Retype
/// the owner flow as its byte extent, which follows the very same scope
/// exits and local assignments. No instruction is copied into another
/// control path. Rebuild statement lists and renumber once per body.
///
/// # Errors
/// An invalid operand in the rebuilt TIR.
pub fn forward(
    b: &mut Body,
    classify: &dyn Fn(&Callee) -> Memory,
    room_pointer: &dyn Fn(&Body, u32) -> bool,
) -> Result<bool, String> {
    let Some(s) = analyze(b, classify, room_pointer) else {
        return Ok(false);
    };
    if s.transfers.is_empty() {
        return Ok(false);
    }
    let mut scratch = Scratch::new(b);
    let mut plans = Vec::new();
    let mut end = 0;
    for &t in &s.transfers {
        if t.allocation < end {
            continue;
        }
        end = t.copy + 1;
        if let Some(plan) = scratch.plan(b, &s, t) {
            plans.push(plan);
        }
    }
    if plans.is_empty() {
        return Ok(false);
    }
    apply(b, &s, &plans)?;
    Ok(true)
}

fn identity(b: &mut Body, i: usize, v: u32) {
    b.tags[i] = Tag::Coerce;
    b.data[i] = [v, b.push_record(&[Coercion::Identity as u32, NONE])];
}

fn apply(b: &mut Body, s: &Scan, plans: &[Plan]) -> Result<(), String> {
    let mut active = vec![false; b.len()];
    let mut moved = vec![false; b.len()];
    let mut at = vec![None; b.len()];
    let mut insert = vec![Vec::new(); plans.len()];
    let mut order = Vec::with_capacity(b.len());
    let size = Ty::prim(Prim::Usize);
    let zero = Ref::konst(u32_of(b.consts.len())).0;
    b.consts.push((size, 0));
    for (k, plan) in plans.iter().enumerate() {
        let t = plan.transfer;
        active[t.allocation] = true;
        let n = b.call_args(t.allocation)[0];
        let dst = b.call_args(t.copy)[0];
        let len = b.call_args(t.length)[0];
        identity(b, t.allocation, n);
        identity(b, t.length, len);
        // The fresh byte pointer has one field. The consumer projection
        // only fed the removed copy and will be swept with its aliases.
        for (base, v) in [(t.producer_base, dst), (t.consumer_base, zero)] {
            b.tags[base] = Tag::NewStruct;
            b.data[base] = [NONE, b.push_record(&[v])];
        }
        for j in plan.rows.clone() {
            moved[j] = true;
            if s.topology.blk[j] == plan.parent {
                insert[k].push(u32_of(j));
            }
        }
        at[t.copy] = Some(k);
    }
    for i in 0..b.len() {
        if let Some((k, Kind::Owner)) = s.facts[i]
            && active[s.allocations[k]]
        {
            b.ty[i] = size;
            if b.tags[i] == Tag::Scope {
                b.ty[b.data[i][0] as usize] = size;
            }
        }
        if b.tags[i] == Tag::Store
            && let Some((k, Kind::Owner)) = origin(&s.facts, b.data[i][1])
            && active[s.allocations[k]]
            && let Some((local, true)) = b.stored_local(i)
        {
            b.local_ty[local.idx()] = size;
        }
        if b.tags[i] == Tag::Block {
            let old = b.record(b.data[i][0]);
            let mut list = Vec::new();
            for &member in old {
                let j = member as usize;
                if let Some(k) = at[j] {
                    list.extend_from_slice(&insert[k]);
                } else if !moved[j] || moved[i] {
                    list.push(member);
                }
            }
            if list != old {
                b.data[i][0] = b.push_record(&list);
            }
        }
        if let Some(k) = at[i] {
            order.extend(plans[k].rows.clone().map(u32_of));
        } else if !moved[i] {
            order.push(u32_of(i));
        }
    }
    reorder(b, &order, &mut Vec::new())
}
